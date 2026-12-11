//! Transport-agnostic multi-transport multiplexer (`MultiTransportAdapter`) implementing
//! [`TransportAdapter`].
//!
//! Lets one authoritative host (e.g. [`crate::DedicatedServerHost`]) serve a primary low-latency
//! transport (such as encrypted Native QUIC TLS 1.3) alongside an optional explicitly degraded
//! fallback transport (such as WebSocket fallback behind a TLS reverse proxy) through ONE shared
//! simulation loop, with deterministic disjoint [`PeerId`] routing and honest degraded telemetry.
#![forbid(unsafe_code)]

use crate::traits::{
    Lane, NetError, PeerId, TransportAdapter, TransportEvent, TransportSecurity, TransportStats,
};
use std::collections::BTreeMap;

/// Which underlying transport owns a routed peer inside [`MultiTransportAdapter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TransportSlot {
    /// Primary real-time transport (e.g. Native QUIC TLS 1.3 or WebTransport).
    Primary,
    /// Explicitly degraded fallback transport (e.g. WebSocket over TCP).
    Fallback,
}

/// Composes a `primary` [`TransportAdapter`] and an optional `fallback` [`TransportAdapter`]
/// behind ONE [`TransportAdapter`] interface with deterministic, collision-free [`PeerId`] mapping.
pub struct MultiTransportAdapter<P, F> {
    primary: P,
    fallback: Option<F>,
    next_exposed_peer: u64,
    raw_to_exposed: BTreeMap<(TransportSlot, PeerId), PeerId>,
    exposed_to_raw: BTreeMap<PeerId, (TransportSlot, PeerId)>,
    scratch: Vec<TransportEvent>,
}

impl<P, F> MultiTransportAdapter<P, F> {
    /// Creates a new multiplexer with a required `primary` transport and an optional `fallback`.
    #[must_use]
    pub fn new(primary: P, fallback: Option<F>) -> Self {
        Self {
            primary,
            fallback,
            next_exposed_peer: 1,
            raw_to_exposed: BTreeMap::new(),
            exposed_to_raw: BTreeMap::new(),
            scratch: Vec::new(),
        }
    }

    /// Borrows the primary transport adapter.
    #[must_use]
    pub fn primary(&self) -> &P {
        &self.primary
    }

    /// Mutably borrows the primary transport adapter.
    pub fn primary_mut(&mut self) -> &mut P {
        &mut self.primary
    }

    /// Borrows the optional fallback transport adapter.
    #[must_use]
    pub fn fallback(&self) -> Option<&F> {
        self.fallback.as_ref()
    }

    /// Mutably borrows the optional fallback transport adapter.
    pub fn fallback_mut(&mut self) -> Option<&mut F> {
        self.fallback.as_mut()
    }

    /// Returns which transport slot owns an exposed [`PeerId`], if currently mapped.
    #[must_use]
    pub fn peer_slot(&self, peer: PeerId) -> Option<TransportSlot> {
        self.exposed_to_raw.get(&peer).map(|(slot, _)| *slot)
    }

    /// Number of currently mapped peers connected over the primary transport.
    #[must_use]
    pub fn primary_peer_count(&self) -> u32 {
        u32::try_from(
            self.exposed_to_raw
                .values()
                .filter(|(slot, _)| *slot == TransportSlot::Primary)
                .count(),
        )
        .unwrap_or(u32::MAX)
    }

    /// Number of currently mapped peers connected over the degraded fallback transport.
    #[must_use]
    pub fn fallback_peer_count(&self) -> u32 {
        u32::try_from(
            self.exposed_to_raw
                .values()
                .filter(|(slot, _)| *slot == TransportSlot::Fallback)
                .count(),
        )
        .unwrap_or(u32::MAX)
    }

    fn map_or_alloc_peer(&mut self, slot: TransportSlot, raw: PeerId) -> PeerId {
        if let Some(&exposed) = self.raw_to_exposed.get(&(slot, raw)) {
            return exposed;
        }
        let exposed = PeerId(self.next_exposed_peer);
        self.next_exposed_peer = self.next_exposed_peer.saturating_add(1);
        self.raw_to_exposed.insert((slot, raw), exposed);
        self.exposed_to_raw.insert(exposed, (slot, raw));
        exposed
    }

    fn forward_events(&mut self, slot: TransportSlot, out: &mut Vec<TransportEvent>) {
        let mut drained = Vec::new();
        std::mem::swap(&mut self.scratch, &mut drained);
        for ev in drained {
            match ev {
                TransportEvent::Connected { peer, remote_label } => {
                    let exposed = self.map_or_alloc_peer(slot, peer);
                    let tag = match slot {
                        TransportSlot::Primary => "primary",
                        TransportSlot::Fallback => "fallback",
                    };
                    out.push(TransportEvent::Connected {
                        peer: exposed,
                        remote_label: format!("{tag}:{remote_label}"),
                    });
                }
                TransportEvent::Message {
                    peer,
                    lane,
                    payload,
                } => {
                    let exposed = self.map_or_alloc_peer(slot, peer);
                    out.push(TransportEvent::Message {
                        peer: exposed,
                        lane,
                        payload,
                    });
                }
                TransportEvent::Disconnected { peer, reason } => {
                    if let Some(exposed) = self.raw_to_exposed.remove(&(slot, peer)) {
                        self.exposed_to_raw.remove(&exposed);
                        out.push(TransportEvent::Disconnected {
                            peer: exposed,
                            reason,
                        });
                    }
                }
            }
        }
        self.scratch = Vec::new();
    }
}

impl<P: TransportAdapter, F: TransportAdapter> TransportAdapter for MultiTransportAdapter<P, F> {
    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        self.scratch.clear();
        self.primary.poll(now_ms, &mut self.scratch);
        self.forward_events(TransportSlot::Primary, out);

        if let Some(fallback) = self.fallback.as_mut() {
            self.scratch.clear();
            fallback.poll(now_ms, &mut self.scratch);
            self.forward_events(TransportSlot::Fallback, out);
        }
    }

    fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
        let Some(&(slot, raw)) = self.exposed_to_raw.get(&peer) else {
            return Err(NetError::Disconnected { peer });
        };
        match slot {
            TransportSlot::Primary => self.primary.send(raw, lane, payload),
            TransportSlot::Fallback => match self.fallback.as_mut() {
                Some(fb) => fb.send(raw, lane, payload),
                None => Err(NetError::Disconnected { peer }),
            },
        }
    }

    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        if let Some((slot, raw)) = self.exposed_to_raw.remove(&peer) {
            self.raw_to_exposed.remove(&(slot, raw));
            match slot {
                TransportSlot::Primary => self.primary.disconnect(raw, reason),
                TransportSlot::Fallback => {
                    if let Some(fb) = self.fallback.as_mut() {
                        fb.disconnect(raw, reason);
                    }
                }
            }
        }
    }

    fn security(&self) -> TransportSecurity {
        let primary_sec = self.primary.security();
        if self.fallback.is_none() {
            return primary_sec;
        }
        match primary_sec {
            TransportSecurity::EncryptedAuthenticated {
                protocol,
                cipher_note,
            } => TransportSecurity::EncryptedAuthenticated {
                protocol: format!("{protocol}+ws-fallback"),
                cipher_note,
            },
            other => other,
        }
    }

    /// The posture of the transport that owns `peer`, so a plaintext fallback peer is never
    /// reported with the primary's encryption.
    fn peer_security(&self, peer: PeerId) -> TransportSecurity {
        match self.exposed_to_raw.get(&peer) {
            Some(&(TransportSlot::Primary, raw)) => self.primary.peer_security(raw),
            Some(&(TransportSlot::Fallback, raw)) => match self.fallback.as_ref() {
                Some(fb) => fb.peer_security(raw),
                None => self.security(),
            },
            None => TransportSecurity::Unencrypted {
                reason: format!("peer {} is not connected", peer.0),
            },
        }
    }

    fn stats(&self) -> TransportStats {
        let mut s = self.primary.stats();
        if let Some(fb) = self.fallback.as_ref() {
            let f = fb.stats();
            s.packets_sent = s.packets_sent.saturating_add(f.packets_sent);
            s.packets_received = s.packets_received.saturating_add(f.packets_received);
            s.bytes_sent = s.bytes_sent.saturating_add(f.bytes_sent);
            s.bytes_received = s.bytes_received.saturating_add(f.bytes_received);
            s.packets_dropped_stale = s
                .packets_dropped_stale
                .saturating_add(f.packets_dropped_stale);
            // Report degraded honestly whenever the primary is degraded OR any peer is currently
            // active on the degraded fallback lane.
            if self.fallback_peer_count() > 0 && f.degraded {
                s.degraded = true;
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim_transport::{NetProfile, SimulatedLink};

    /// A plaintext fallback peer reports plaintext, though the primary is encrypted.
    #[test]
    fn peer_security_reports_the_owning_transport() {
        let mut link_primary = SimulatedLink::pair(NetProfile::Lan, 0xA103);
        let link_fallback = SimulatedLink::pair(NetProfile::Lan, 0xB204);
        let mut fallback_client = link_fallback.client;
        let fallback_server = link_fallback
            .server
            .with_security(TransportSecurity::Unencrypted {
                reason: "loopback ws fallback".into(),
            });
        link_primary
            .client
            .send(PeerId(1), Lane::ControlReliable, b"primary")
            .unwrap();
        fallback_client
            .send(PeerId(1), Lane::ControlReliable, b"fallback")
            .unwrap();
        let mut multi = MultiTransportAdapter::new(link_primary.server, Some(fallback_server));
        link_primary.client.pump_into(multi.primary_mut(), 1_000);
        fallback_client.pump_into(multi.fallback_mut().unwrap(), 1_000);
        let mut events = Vec::new();
        multi.poll(1_000, &mut events);
        let peer_for = |text: &[u8]| {
            events
                .iter()
                .find_map(|e| match e {
                    TransportEvent::Message { peer, payload, .. } if payload == text => Some(*peer),
                    _ => None,
                })
                .unwrap()
        };
        let (primary, fallback) = (peer_for(b"primary"), peer_for(b"fallback"));
        assert!(multi.peer_security(primary).is_encrypted_or_in_process());
        assert!(!multi.peer_security(fallback).is_encrypted_or_in_process());
        assert!(
            !multi
                .peer_security(PeerId(999))
                .is_encrypted_or_in_process()
        );
    }

    #[test]
    fn multi_transport_routes_disjoint_peers_across_primary_and_fallback() {
        // Both underlying SimulatedLinks use PeerId(1) internally — MultiTransportAdapter must map
        // them cleanly onto distinct exposed PeerIds without collisions on native and WASI.
        let mut link_primary = SimulatedLink::pair(NetProfile::Lan, 0xA101);
        let mut link_fallback = SimulatedLink::pair(NetProfile::DegradedWebSocket, 0xB202);

        link_primary
            .client
            .send(PeerId(1), Lane::ControlReliable, b"quic-hello")
            .unwrap();
        link_fallback
            .client
            .send(PeerId(1), Lane::ControlReliable, b"ws-hello")
            .unwrap();

        let mut multi = MultiTransportAdapter::new(link_primary.server, Some(link_fallback.server));
        link_primary.client.pump_into(multi.primary_mut(), 1_000);
        link_fallback
            .client
            .pump_into(multi.fallback_mut().unwrap(), 1_000);
        let mut events = Vec::new();
        multi.poll(1_000, &mut events);

        let mut primary_peer = None;
        let mut fallback_peer = None;
        for ev in &events {
            if let TransportEvent::Message { peer, payload, .. } = ev {
                if payload == b"quic-hello" {
                    primary_peer = Some(*peer);
                } else if payload == b"ws-hello" {
                    fallback_peer = Some(*peer);
                }
            }
        }
        let p_id = primary_peer.expect("primary message delivered");
        let f_id = fallback_peer.expect("fallback message delivered");
        assert_ne!(
            p_id, f_id,
            "overlapping raw PeerId(1) must map to disjoint exposed IDs"
        );
        assert_eq!(multi.peer_slot(p_id), Some(TransportSlot::Primary));
        assert_eq!(multi.peer_slot(f_id), Some(TransportSlot::Fallback));
        assert_eq!(multi.primary_peer_count(), 1);
        assert_eq!(multi.fallback_peer_count(), 1);
        assert!(
            multi.stats().degraded,
            "active fallback peer must surface degraded telemetry"
        );

        // Reply back across both transports and verify each client receives only its own reply.
        multi
            .send(p_id, Lane::ControlReliable, b"reply-primary")
            .unwrap();
        multi
            .send(f_id, Lane::ControlReliable, b"reply-fallback")
            .unwrap();
        multi
            .primary_mut()
            .pump_into(&mut link_primary.client, 2_000);
        multi
            .fallback_mut()
            .unwrap()
            .pump_into(&mut link_fallback.client, 2_000);

        let mut p_out = Vec::new();
        link_primary.client.poll(2_000, &mut p_out);
        assert!(p_out.iter().any(
            |e| matches!(e, TransportEvent::Message { payload, .. } if payload == b"reply-primary")
        ));

        let mut f_out = Vec::new();
        link_fallback.client.poll(2_000, &mut f_out);
        assert!(f_out.iter().any(
            |e| matches!(e, TransportEvent::Message { payload, .. } if payload == b"reply-fallback")
        ));

        // Disconnecting fallback peer clears degraded flag cleanly.
        multi.disconnect(f_id, "done");
        assert_eq!(multi.fallback_peer_count(), 0);
        assert!(!multi.stats().degraded);
    }
}
