//! Deterministic seeded adverse-network simulator & in-process transport built exclusively on the
//! public [`TransportAdapter`] trait (no private shortcuts).
#![forbid(unsafe_code)]

use crate::traits::{
    Lane, MAX_DATAGRAM_BYTES, MAX_RELIABLE_MESSAGE_BYTES, NetError, PeerId, TransportAdapter,
    TransportEvent, TransportSecurity, TransportStats,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Named adverse-network profiles spanning LAN, broadband, jittery Wi-Fi, bad mobile, satellite,
/// and degraded TCP/WebSocket head-of-line blocking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetProfile {
    InProcess,
    Lan,
    GoodBroadband,
    WifiJitter,
    BadMobile,
    Satellite,
    DegradedWebSocket,
}

/// Deterministic link parameters for [`SimulatedLink`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkCondition {
    pub one_way_latency_ms: u64,
    pub jitter_ms: u64,
    /// Unreliable packet loss percentage (`0..=100`).
    pub loss_pct: u8,
    /// Unreliable duplicate percentage (`0..=100`).
    pub duplicate_pct: u8,
    /// Unreliable reorder percentage (`0..=100`).
    pub reorder_pct: u8,
    /// When `true`, models TCP/WebSocket head-of-line stalling on loss and drops stale unreliable
    /// packets before enqueue once `max_unreliable_queue` fills.
    pub head_of_line_blocking: bool,
    pub max_unreliable_queue: usize,
    pub max_reliable_queue: usize,
}

impl NetProfile {
    #[must_use]
    pub const fn condition(self) -> LinkCondition {
        match self {
            Self::InProcess => LinkCondition {
                one_way_latency_ms: 0,
                jitter_ms: 0,
                loss_pct: 0,
                duplicate_pct: 0,
                reorder_pct: 0,
                head_of_line_blocking: false,
                max_unreliable_queue: 256,
                max_reliable_queue: 256,
            },
            Self::Lan => LinkCondition {
                one_way_latency_ms: 2,
                jitter_ms: 1,
                loss_pct: 0,
                duplicate_pct: 0,
                reorder_pct: 0,
                head_of_line_blocking: false,
                max_unreliable_queue: 256,
                max_reliable_queue: 256,
            },
            Self::GoodBroadband => LinkCondition {
                one_way_latency_ms: 22,
                jitter_ms: 4,
                loss_pct: 1,
                duplicate_pct: 0,
                reorder_pct: 1,
                head_of_line_blocking: false,
                max_unreliable_queue: 128,
                max_reliable_queue: 256,
            },
            Self::WifiJitter => LinkCondition {
                one_way_latency_ms: 45,
                jitter_ms: 25,
                loss_pct: 4,
                duplicate_pct: 2,
                reorder_pct: 6,
                head_of_line_blocking: false,
                max_unreliable_queue: 128,
                max_reliable_queue: 256,
            },
            Self::BadMobile => LinkCondition {
                one_way_latency_ms: 95,
                jitter_ms: 55,
                loss_pct: 10,
                duplicate_pct: 3,
                reorder_pct: 10,
                head_of_line_blocking: false,
                max_unreliable_queue: 64,
                max_reliable_queue: 256,
            },
            Self::Satellite => LinkCondition {
                one_way_latency_ms: 300,
                jitter_ms: 40,
                loss_pct: 3,
                duplicate_pct: 1,
                reorder_pct: 2,
                head_of_line_blocking: false,
                max_unreliable_queue: 64,
                max_reliable_queue: 256,
            },
            Self::DegradedWebSocket => LinkCondition {
                one_way_latency_ms: 45,
                jitter_ms: 20,
                loss_pct: 5,
                duplicate_pct: 0,
                reorder_pct: 0,
                head_of_line_blocking: true,
                max_unreliable_queue: 8,
                max_reliable_queue: 128,
            },
        }
    }
}

/// Deterministic SplitMix64 PRNG (identical across 64-bit native and 32-bit Wasm).
#[derive(Clone, Debug)]
struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn pct(&mut self) -> u8 {
        (self.next_u64() % 100) as u8
    }
}

#[derive(Clone, Debug)]
struct InFlight {
    deliver_ms: u64,
    order: u64,
    lane: Lane,
    payload: Vec<u8>,
}

/// One directional endpoint of a seeded simulated network link implementing [`TransportAdapter`].
#[derive(Clone, Debug)]
pub struct SimulatedEndpoint {
    peer_id: PeerId,
    remote_label: String,
    security: TransportSecurity,
    condition: LinkCondition,
    rng: SplitMix64,
    now_ms: u64,
    connected: bool,
    connected_emitted: bool,
    disconnected_emitted: bool,
    disconnect_reason: Option<String>,
    next_order: u64,
    hol_floor_ms: u64,
    outbound_flight: Vec<InFlight>,
    inbox: VecDeque<TransportEvent>,
    stats: TransportStats,
}

impl SimulatedEndpoint {
    #[must_use]
    pub fn new(
        peer_id: PeerId,
        remote_label: impl Into<String>,
        profile: NetProfile,
        seed: u64,
    ) -> Self {
        let condition = profile.condition();
        let security = match profile {
            NetProfile::InProcess => TransportSecurity::InProcess,
            NetProfile::DegradedWebSocket => TransportSecurity::DegradedEncrypted {
                protocol: "wss/tls1.3".into(),
                reason: "TCP head-of-line blocking; stale unreliable packets shed before send"
                    .into(),
            },
            _ => TransportSecurity::EncryptedAuthenticated {
                protocol: "quic/tls1.3-sim".into(),
                cipher_note: "AEAD 16-byte tag modeled in conformance simulator".into(),
            },
        };
        Self {
            peer_id,
            remote_label: remote_label.into(),
            security,
            condition,
            rng: SplitMix64(seed),
            now_ms: 0,
            connected: true,
            connected_emitted: false,
            disconnected_emitted: false,
            disconnect_reason: None,
            next_order: 0,
            hol_floor_ms: 0,
            outbound_flight: Vec::new(),
            inbox: VecDeque::new(),
            stats: TransportStats {
                degraded: condition.head_of_line_blocking,
                ..TransportStats::default()
            },
        }
    }

    /// Overrides the declared security posture (for conformance tests verifying plaintext refusal).
    pub fn with_security(mut self, security: TransportSecurity) -> Self {
        self.stats.degraded = security.is_degraded();
        self.security = security;
        self
    }

    /// Delivers ready in-flight packets from `self` into `remote`'s inbox at clock `now_ms`.
    pub fn pump_into(&mut self, remote: &mut Self, now_ms: u64) {
        self.now_ms = now_ms;
        remote.now_ms = now_ms;
        if !self.connected_emitted {
            self.connected_emitted = true;
            self.inbox.push_back(TransportEvent::Connected {
                peer: self.peer_id,
                remote_label: self.remote_label.clone(),
            });
        }
        if !remote.connected_emitted {
            remote.connected_emitted = true;
            remote.inbox.push_back(TransportEvent::Connected {
                peer: remote.peer_id,
                remote_label: remote.remote_label.clone(),
            });
        }

        self.outbound_flight
            .sort_by_key(|f| (f.deliver_ms, f.order));
        let mut remaining = Vec::with_capacity(self.outbound_flight.len());
        for pkt in self.outbound_flight.drain(..) {
            if pkt.deliver_ms <= now_ms {
                if remote.connected {
                    remote.stats.packets_received = remote.stats.packets_received.saturating_add(1);
                    remote.stats.bytes_received = remote
                        .stats
                        .bytes_received
                        .saturating_add(pkt.payload.len() as u64);
                    remote.inbox.push_back(TransportEvent::Message {
                        peer: remote.peer_id,
                        lane: pkt.lane,
                        payload: pkt.payload,
                    });
                }
            } else {
                remaining.push(pkt);
            }
        }
        self.outbound_flight = remaining;

        if !self.connected && !self.disconnected_emitted {
            self.disconnected_emitted = true;
            let reason = self
                .disconnect_reason
                .clone()
                .unwrap_or_else(|| "disconnected".into());
            remote.connected = false;
            remote.disconnected_emitted = true;
            remote.inbox.push_back(TransportEvent::Disconnected {
                peer: remote.peer_id,
                reason,
            });
        }
    }
}

impl TransportAdapter for SimulatedEndpoint {
    fn poll(&mut self, now_ms: u64, out: &mut Vec<TransportEvent>) {
        self.now_ms = now_ms;
        if !self.connected_emitted {
            self.connected_emitted = true;
            out.push(TransportEvent::Connected {
                peer: self.peer_id,
                remote_label: self.remote_label.clone(),
            });
        }
        while let Some(ev) = self.inbox.pop_front() {
            out.push(ev);
        }
    }

    fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
        if !self.connected || peer != self.peer_id {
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

        let unreliable_queued = self
            .outbound_flight
            .iter()
            .filter(|f| !f.lane.is_reliable())
            .count();
        let reliable_queued = self
            .outbound_flight
            .iter()
            .filter(|f| f.lane.is_reliable())
            .count();
        if lane.is_reliable() && reliable_queued >= self.condition.max_reliable_queue {
            return Err(NetError::QueueFull {
                lane,
                capacity: self.condition.max_reliable_queue,
            });
        }
        if !lane.is_reliable() && unreliable_queued >= self.condition.max_unreliable_queue {
            if self.condition.head_of_line_blocking {
                // Degraded WebSocket policy: drop oldest stale state snapshot before enqueue!
                if let Some(pos) = self
                    .outbound_flight
                    .iter()
                    .position(|f| !f.lane.is_reliable())
                {
                    self.outbound_flight.remove(pos);
                    self.stats.packets_dropped_stale =
                        self.stats.packets_dropped_stale.saturating_add(1);
                }
            } else {
                return Err(NetError::QueueFull {
                    lane,
                    capacity: self.condition.max_unreliable_queue,
                });
            }
        }

        self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
        self.stats.bytes_sent = self.stats.bytes_sent.saturating_add(payload.len() as u64);

        let jitter = if self.condition.jitter_ms > 0 {
            self.rng.next_u64() % (self.condition.jitter_ms + 1)
        } else {
            0
        };
        let mut deliver_ms = self
            .now_ms
            .saturating_add(self.condition.one_way_latency_ms)
            .saturating_add(jitter);

        if lane.is_reliable() {
            // Reliable lanes retransmit after loss (adding 1 RTT stall).
            if self.condition.loss_pct > 0 && self.rng.pct() < self.condition.loss_pct {
                deliver_ms = deliver_ms
                    .saturating_add(self.condition.one_way_latency_ms.saturating_mul(2).max(10));
            }
            if deliver_ms < self.hol_floor_ms {
                deliver_ms = self.hol_floor_ms;
            }
            self.hol_floor_ms = deliver_ms;
        } else {
            if self.condition.head_of_line_blocking {
                // TCP head-of-line stalls all subsequent packets behind any reliable retransmit.
                if deliver_ms < self.hol_floor_ms {
                    deliver_ms = self.hol_floor_ms;
                }
            } else if self.condition.loss_pct > 0 && self.rng.pct() < self.condition.loss_pct {
                self.stats.packets_dropped_simulated =
                    self.stats.packets_dropped_simulated.saturating_add(1);
                return Ok(());
            }
            if !self.condition.head_of_line_blocking
                && self.condition.reorder_pct > 0
                && self.rng.pct() < self.condition.reorder_pct
            {
                deliver_ms = deliver_ms.saturating_add(self.condition.jitter_ms.max(8));
                self.stats.packets_reordered_simulated =
                    self.stats.packets_reordered_simulated.saturating_add(1);
            }
        }

        self.next_order = self.next_order.saturating_add(1);
        let order = self.next_order;
        self.outbound_flight.push(InFlight {
            deliver_ms,
            order,
            lane,
            payload: payload.to_vec(),
        });

        if !lane.is_reliable()
            && !self.condition.head_of_line_blocking
            && self.condition.duplicate_pct > 0
            && self.rng.pct() < self.condition.duplicate_pct
        {
            self.next_order = self.next_order.saturating_add(1);
            self.stats.packets_duplicated_simulated =
                self.stats.packets_duplicated_simulated.saturating_add(1);
            self.outbound_flight.push(InFlight {
                deliver_ms: deliver_ms.saturating_add(3),
                order: self.next_order,
                lane,
                payload: payload.to_vec(),
            });
        }
        Ok(())
    }

    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        if peer == self.peer_id {
            self.connected = false;
            self.disconnect_reason = Some(reason.to_owned());
        }
    }

    fn security(&self) -> TransportSecurity {
        self.security.clone()
    }

    fn stats(&self) -> TransportStats {
        self.stats.clone()
    }
}

/// Bidirectional deterministic adverse-network pair connecting one client endpoint to one server endpoint.
pub struct SimulatedLink {
    pub client: SimulatedEndpoint,
    pub server: SimulatedEndpoint,
}

impl SimulatedLink {
    #[must_use]
    pub fn pair(profile: NetProfile, seed: u64) -> Self {
        Self {
            client: SimulatedEndpoint::new(PeerId(1), "sim://server", profile, seed ^ 0xA5A5),
            server: SimulatedEndpoint::new(PeerId(1), "sim://client", profile, seed ^ 0x5A5A),
        }
    }

    pub fn pump(&mut self, now_ms: u64) {
        self.client.pump_into(&mut self.server, now_ms);
        self.server.pump_into(&mut self.client, now_ms);
    }
}
