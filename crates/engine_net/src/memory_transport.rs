//! An in-memory connection for a listen server: the host's own player reaches the host's
//! [`crate::DedicatedServerHost`] through the same session handshake, inputs and snapshots as a
//! remote player, without a socket.
//!
//! [`memory_pair`] returns two ends that each own their half, so the host and the player are
//! pumped independently, each on its own tick (unlike [`crate::SimulatedLink`], whose ends are
//! advanced together). The host serves [`MemoryServerEnd`] beside its real transport through
//! [`crate::MultiTransportAdapter`]; the player's
//! [`crate::NetReplicationPlugin::remote_client`] owns [`MemoryClientEnd`].
#![forbid(unsafe_code)]

use crate::traits::{
    Lane, MAX_DATAGRAM_BYTES, MAX_RELIABLE_MESSAGE_BYTES, NetError, PeerId, TransportAdapter,
    TransportEvent, TransportSecurity, TransportStats,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Messages each direction holds before a reliable send is refused with `QueueFull` and an
/// unreliable one is shed. An end that is polled every tick never comes close.
pub const MAX_MEMORY_QUEUE: usize = 4096;

/// The one peer each end sees: the host sees its player, the player sees the host.
const PEER: PeerId = PeerId(1);

#[derive(Default)]
struct Direction {
    messages: VecDeque<(Lane, Vec<u8>)>,
}

#[derive(Default)]
struct Shared {
    to_server: Direction,
    to_client: Direction,
    /// Why the connection ended, once either end disconnected.
    closed: Option<String>,
    server_saw_close: bool,
    client_saw_close: bool,
}

fn lock(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One end's own state: whether it has reported `Connected`, and its counters.
struct End {
    shared: Arc<Mutex<Shared>>,
    label: String,
    announced: bool,
    stats: TransportStats,
}

impl End {
    fn new(shared: Arc<Mutex<Shared>>, label: String) -> Self {
        Self {
            shared,
            label,
            announced: false,
            stats: TransportStats::default(),
        }
    }

    fn poll(&mut self, to_server: bool, out: &mut Vec<TransportEvent>) {
        let mut shared = lock(&self.shared);
        if !self.announced {
            self.announced = true;
            out.push(TransportEvent::Connected {
                peer: PEER,
                remote_label: self.label.clone(),
            });
        }
        let inbox = if to_server {
            &mut shared.to_server
        } else {
            &mut shared.to_client
        };
        for (lane, payload) in inbox.messages.drain(..) {
            self.stats.packets_received = self.stats.packets_received.saturating_add(1);
            self.stats.bytes_received = self
                .stats
                .bytes_received
                .saturating_add(u64::try_from(payload.len()).unwrap_or(u64::MAX));
            out.push(TransportEvent::Message {
                peer: PEER,
                lane,
                payload,
            });
        }
        let reason = shared.closed.clone();
        let seen = if to_server {
            &mut shared.server_saw_close
        } else {
            &mut shared.client_saw_close
        };
        if let Some(reason) = reason
            && !*seen
        {
            *seen = true;
            out.push(TransportEvent::Disconnected { peer: PEER, reason });
        }
    }

    fn send(
        &mut self,
        to_server: bool,
        peer: PeerId,
        lane: Lane,
        payload: &[u8],
    ) -> Result<(), NetError> {
        if peer != PEER {
            return Err(NetError::Disconnected { peer });
        }
        let cap = if lane.is_reliable() {
            MAX_RELIABLE_MESSAGE_BYTES
        } else {
            MAX_DATAGRAM_BYTES
        };
        if payload.len() > cap {
            return Err(NetError::PayloadTooLarge {
                lane,
                size: payload.len(),
                cap,
            });
        }
        let mut shared = lock(&self.shared);
        if shared.closed.is_some() {
            return Err(NetError::Disconnected { peer });
        }
        let outbox = if to_server {
            &mut shared.to_server
        } else {
            &mut shared.to_client
        };
        if outbox.messages.len() >= MAX_MEMORY_QUEUE {
            if lane.is_reliable() {
                return Err(NetError::QueueFull {
                    lane,
                    capacity: MAX_MEMORY_QUEUE,
                });
            }
            // As a datagram would be lost: the other end is not reading.
            self.stats.packets_dropped_stale = self.stats.packets_dropped_stale.saturating_add(1);
            return Ok(());
        }
        outbox.messages.push_back((lane, payload.to_vec()));
        self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
        self.stats.bytes_sent = self
            .stats
            .bytes_sent
            .saturating_add(u64::try_from(payload.len()).unwrap_or(u64::MAX));
        Ok(())
    }

    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        if peer != PEER {
            return;
        }
        let mut shared = lock(&self.shared);
        if shared.closed.is_none() {
            shared.closed = Some(reason.to_owned());
            shared.to_server.messages.clear();
            shared.to_client.messages.clear();
        }
    }
}

/// The host's end of a [`memory_pair`]: a server transport with one peer, the local player.
pub struct MemoryServerEnd(End);

/// The local player's end of a [`memory_pair`]: a client transport whose one peer is the host.
pub struct MemoryClientEnd(End);

/// A connected in-memory pair. Both ends report `Connected` on their first poll, carry each
/// lane's messages in order and whole, and report `Disconnected` once when either end
/// disconnects or is dropped. `label` names the connection in the host's logs.
#[must_use]
pub fn memory_pair(label: &str) -> (MemoryServerEnd, MemoryClientEnd) {
    let shared = Arc::new(Mutex::new(Shared::default()));
    (
        MemoryServerEnd(End::new(Arc::clone(&shared), format!("memory://{label}"))),
        MemoryClientEnd(End::new(shared, "memory://host".to_owned())),
    )
}

impl TransportAdapter for MemoryServerEnd {
    fn poll(&mut self, _now_ms: u64, out: &mut Vec<TransportEvent>) {
        self.0.poll(true, out);
    }
    fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
        self.0.send(false, peer, lane, payload)
    }
    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        self.0.disconnect(peer, reason);
    }
    fn security(&self) -> TransportSecurity {
        TransportSecurity::InProcess
    }
    fn stats(&self) -> TransportStats {
        self.0.stats.clone()
    }
}

impl TransportAdapter for MemoryClientEnd {
    fn poll(&mut self, _now_ms: u64, out: &mut Vec<TransportEvent>) {
        self.0.poll(false, out);
    }
    fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
        self.0.send(true, peer, lane, payload)
    }
    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        self.0.disconnect(peer, reason);
    }
    fn security(&self) -> TransportSecurity {
        TransportSecurity::InProcess
    }
    fn stats(&self) -> TransportStats {
        self.0.stats.clone()
    }
}

impl Drop for MemoryServerEnd {
    fn drop(&mut self) {
        self.0.disconnect(PEER, "the host closed");
    }
}

impl Drop for MemoryClientEnd {
    fn drop(&mut self) {
        self.0.disconnect(PEER, "the local player left");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_end_is_pumped_on_its_own_and_carries_lanes_in_order() {
        let (mut host, mut player) = memory_pair("local");
        let mut events = Vec::new();
        // Each end announces itself on its own first poll.
        player.poll(0, &mut events);
        assert!(matches!(
            &events[..],
            [TransportEvent::Connected { peer: PEER, .. }]
        ));
        events.clear();
        for i in 0..3u8 {
            player.send(PEER, Lane::ControlReliable, &[i]).unwrap();
        }
        player.send(PEER, Lane::InputUnreliable, &[9]).unwrap();
        host.poll(0, &mut events);
        let got: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                TransportEvent::Message { lane, payload, .. } => Some((*lane, payload.clone())),
                _ => None,
            })
            .collect();
        assert!(matches!(events[0], TransportEvent::Connected { .. }));
        assert_eq!(
            got,
            [
                (Lane::ControlReliable, vec![0]),
                (Lane::ControlReliable, vec![1]),
                (Lane::ControlReliable, vec![2]),
                (Lane::InputUnreliable, vec![9]),
            ]
        );
        // The player has not been polled since, so the host's reply waits for it.
        host.send(PEER, Lane::StateUnreliable, b"state").unwrap();
        events.clear();
        player.poll(0, &mut events);
        assert!(matches!(
            &events[..],
            [TransportEvent::Message {
                lane: Lane::StateUnreliable,
                ..
            }]
        ));
        assert_eq!(host.stats().packets_received, 4);
        assert_eq!(player.stats().packets_sent, 4);
        assert!(host.security().is_encrypted_or_in_process());
    }

    #[test]
    fn caps_and_disconnects_hold_on_both_ends() {
        let (mut host, mut player) = memory_pair("local");
        assert!(matches!(
            player.send(PEER, Lane::StateUnreliable, &[0; MAX_DATAGRAM_BYTES + 1]),
            Err(NetError::PayloadTooLarge { .. })
        ));
        assert!(player.send(PeerId(2), Lane::ControlReliable, &[1]).is_err());
        // A player that stops reading: datagrams are shed, reliable messages are refused.
        for _ in 0..MAX_MEMORY_QUEUE {
            host.send(PEER, Lane::GameplayReliable, &[1]).unwrap();
        }
        host.send(PEER, Lane::StateUnreliable, &[2]).unwrap();
        assert_eq!(host.stats().packets_dropped_stale, 1);
        assert!(matches!(
            host.send(PEER, Lane::GameplayReliable, &[3]),
            Err(NetError::QueueFull { .. })
        ));

        drop(player);
        let mut events = Vec::new();
        host.poll(0, &mut events);
        host.poll(0, &mut events);
        let closes: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                TransportEvent::Disconnected { reason, .. } => Some(reason.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(closes, ["the local player left"]);
        assert!(matches!(
            host.send(PEER, Lane::ControlReliable, &[1]),
            Err(NetError::Disconnected { .. })
        ));
    }
}
