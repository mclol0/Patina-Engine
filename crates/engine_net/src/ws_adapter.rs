//! Adapts Patina's cross-platform [`WsClient`] and [`LoopbackTransport`] to the versioned public
//! [`TransportAdapter`] trait with lane framing, strict payload caps, and honest degraded-TCP
//! stale-snapshot shedding.
#![forbid(unsafe_code)]

use crate::traits::{
    Lane, MAX_DATAGRAM_BYTES, MAX_RELIABLE_MESSAGE_BYTES, NetError, PeerId, TransportAdapter,
    TransportEvent, TransportSecurity, TransportStats,
};
use crate::{NetEvent, Transport, WsClient, WsConfig, WsError};

/// Framed WebSocket fallback adapter implementing [`TransportAdapter`].
///
/// Prepends a 1-byte [`Lane`] tag to each binary frame, marks `stats.degraded = true`, declares
/// [`TransportSecurity::DegradedEncrypted`] for `wss://` (or [`TransportSecurity::Unencrypted`]
/// for explicit local `ws://` test endpoints), and drops stale unreliable frames when the outbound
/// queue nears capacity so reliable control traffic stays responsive.
pub struct WsFallbackAdapter {
    peer: PeerId,
    url: String,
    client: WsClient,
    max_queue: usize,
    unreliable_soft_cap: usize,
    stats: TransportStats,
}

impl WsFallbackAdapter {
    #[must_use]
    pub fn connect(peer: PeerId, config: WsConfig) -> Self {
        let max_queue = config.max_send_queue.max(4);
        let unreliable_soft_cap = (max_queue / 2).max(2);
        let url = config.url.clone();
        let mut client = WsClient::new();
        client.connect(config);
        Self {
            peer,
            url,
            client,
            max_queue,
            unreliable_soft_cap,
            stats: TransportStats {
                degraded: true,
                ..TransportStats::default()
            },
        }
    }

    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.client.is_connected()
    }
}

impl TransportAdapter for WsFallbackAdapter {
    fn poll(&mut self, _now_ms: u64, out: &mut Vec<TransportEvent>) {
        for ev in self.client.drain_events() {
            match ev {
                NetEvent::Connected { url } => out.push(TransportEvent::Connected {
                    peer: self.peer,
                    remote_label: url,
                }),
                NetEvent::Binary(bytes) => {
                    if let Some((&lane_byte, body)) = bytes.split_first()
                        && let Some(lane) = Lane::from_wire(lane_byte)
                    {
                        self.stats.packets_received = self.stats.packets_received.saturating_add(1);
                        self.stats.bytes_received =
                            self.stats.bytes_received.saturating_add(body.len() as u64);
                        out.push(TransportEvent::Message {
                            peer: self.peer,
                            lane,
                            payload: body.to_vec(),
                        });
                    }
                }
                NetEvent::Disconnected { reason } => out.push(TransportEvent::Disconnected {
                    peer: self.peer,
                    reason,
                }),
                NetEvent::Reconnecting { .. } | NetEvent::Error(_) => {}
            }
        }
    }

    fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
        if peer != self.peer {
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
        // Degraded TCP/WebSocket policy: shed stale unreliable snapshots before enqueueing when
        // the outbound queue builds up, keeping head-of-line delay bounded.
        if !lane.is_reliable() && self.client.queued_outbound_len() >= self.unreliable_soft_cap {
            self.stats.packets_dropped_stale = self.stats.packets_dropped_stale.saturating_add(1);
            return Ok(());
        }
        let mut framed = Vec::with_capacity(1 + payload.len());
        framed.push(lane.to_wire());
        framed.extend_from_slice(payload);
        match self.client.send(framed) {
            Ok(()) => {
                self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
                self.stats.bytes_sent = self.stats.bytes_sent.saturating_add(payload.len() as u64);
                Ok(())
            }
            Err(WsError::SendQueueFull { .. }) => Err(NetError::QueueFull {
                lane,
                capacity: self.max_queue,
            }),
            Err(WsError::Disconnected) => Err(NetError::Disconnected { peer }),
        }
    }

    fn disconnect(&mut self, peer: PeerId, _reason: &str) {
        if peer == self.peer {
            self.client.disconnect();
        }
    }

    fn security(&self) -> TransportSecurity {
        if self.url.starts_with("wss://") {
            TransportSecurity::DegradedEncrypted {
                protocol: "wss/tls".into(),
                reason: "WebSocket over TCP suffers head-of-line blocking on loss".into(),
            }
        } else {
            TransportSecurity::Unencrypted {
                reason: "Plaintext ws:// is allowed only for local loopback tests".into(),
            }
        }
    }

    fn stats(&self) -> TransportStats {
        self.stats.clone()
    }
}
