//! Deterministic token-bucket rate limiters and sliding 64-bit sequence replay windows.
//!
//! Uses an explicit caller-supplied millisecond clock (`u64`) and strict table caps so rate
//! limiting is bit-exact across native/WASI and cannot itself become a memory-exhaustion vector.
#![forbid(unsafe_code)]

use crate::traits::{Lane, NetError, PeerId};
use std::collections::BTreeMap;

/// Hard cap on simultaneously tracked peer rate-limit states (sheds excess peers deterministically).
pub const MAX_TRACKED_PEERS: usize = 4096;

/// Deterministic integer token bucket driven by an injected `now_ms: u64` clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenBucket {
    capacity: u64,
    refill_per_sec: u64,
    tokens: u64,
    last_ms: u64,
}

impl TokenBucket {
    #[must_use]
    pub const fn new(capacity: u64, refill_per_sec: u64, start_ms: u64) -> Self {
        Self {
            capacity,
            refill_per_sec,
            tokens: capacity,
            last_ms: start_ms,
        }
    }

    /// Refills tokens up to `capacity` and consumes `cost`, returning `false` when exhausted.
    pub fn try_take(&mut self, now_ms: u64, cost: u64) -> bool {
        if now_ms > self.last_ms {
            let elapsed_ms = now_ms - self.last_ms;
            let gained =
                u128::from(elapsed_ms).saturating_mul(u128::from(self.refill_per_sec)) / 1000u128;
            let gained_u64 = u64::try_from(gained).unwrap_or(u64::MAX);
            if gained_u64 > 0 {
                self.tokens = self.tokens.saturating_add(gained_u64).min(self.capacity);
                // Advance clock only by the whole milliseconds consumed by `gained_u64`.
                self.last_ms = now_ms;
            }
        }
        if self.tokens >= cost {
            self.tokens -= cost;
            true
        } else {
            false
        }
    }

    #[must_use]
    pub const fn available(&self) -> u64 {
        self.tokens
    }
}

/// Per-peer networking budget policy enforced on every inbound packet and event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerRatePolicy {
    pub packets_per_sec: u64,
    pub packet_burst: u64,
    pub bytes_per_sec: u64,
    pub byte_burst: u64,
    pub reliable_events_per_sec: u64,
    pub reliable_event_burst: u64,
}

impl Default for PeerRatePolicy {
    fn default() -> Self {
        Self {
            packets_per_sec: 120,
            packet_burst: 60,
            bytes_per_sec: 128 * 1024,
            byte_burst: 32 * 1024,
            reliable_events_per_sec: 16,
            reliable_event_burst: 8,
        }
    }
}

#[derive(Clone, Debug)]
struct PeerBuckets {
    packets: TokenBucket,
    bytes: TokenBucket,
    reliable: TokenBucket,
    last_seen_ms: u64,
}

/// Bounded per-peer rate limiter table protecting server CPU and memory under packet floods.
#[derive(Clone, Debug)]
pub struct PeerRateLimiter {
    policy: PeerRatePolicy,
    max_peers: usize,
    peers: BTreeMap<PeerId, PeerBuckets>,
}

impl PeerRateLimiter {
    #[must_use]
    pub fn new(policy: PeerRatePolicy, max_peers: usize) -> Self {
        Self {
            policy,
            max_peers: max_peers.clamp(1, MAX_TRACKED_PEERS),
            peers: BTreeMap::new(),
        }
    }

    pub fn remove_peer(&mut self, peer: PeerId) {
        self.peers.remove(&peer);
    }

    #[must_use]
    pub fn tracked_peers(&self) -> usize {
        self.peers.len()
    }

    /// Checks packet, byte, and (for reliable lanes) reliable-event buckets for `peer`.
    pub fn check_inbound(
        &mut self,
        peer: PeerId,
        lane: Lane,
        byte_len: usize,
        now_ms: u64,
    ) -> Result<(), NetError> {
        if !self.peers.contains_key(&peer) && self.peers.len() >= self.max_peers {
            // Evict the stalest peer deterministically (tie-break by smallest PeerId) to stay bounded.
            if let Some((&evict_id, _)) = self
                .peers
                .iter()
                .min_by_key(|(id, b)| (b.last_seen_ms, id.0))
            {
                self.peers.remove(&evict_id);
            }
        }
        let policy = self.policy;
        let buckets = self.peers.entry(peer).or_insert_with(|| PeerBuckets {
            packets: TokenBucket::new(policy.packet_burst, policy.packets_per_sec, now_ms),
            bytes: TokenBucket::new(policy.byte_burst, policy.bytes_per_sec, now_ms),
            reliable: TokenBucket::new(
                policy.reliable_event_burst,
                policy.reliable_events_per_sec,
                now_ms,
            ),
            last_seen_ms: now_ms,
        });
        buckets.last_seen_ms = now_ms;
        if !buckets.packets.try_take(now_ms, 1) {
            return Err(NetError::RateLimited {
                peer,
                reason: "packet rate exceeded",
            });
        }
        if !buckets.bytes.try_take(now_ms, byte_len as u64) {
            return Err(NetError::RateLimited {
                peer,
                reason: "byte rate exceeded",
            });
        }
        if lane == Lane::GameplayReliable && !buckets.reliable.try_take(now_ms, 1) {
            return Err(NetError::RateLimited {
                peer,
                reason: "reliable gameplay event rate exceeded",
            });
        }
        Ok(())
    }
}

/// 64-packet sliding sequence replay window (wrap-safe `u32` sequence numbers).
///
/// Rejects duplicate packets and packets older than 64 steps behind the highest seen sequence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplayWindow {
    initialized: bool,
    highest: u32,
    bitmap: u64,
}

impl ReplayWindow {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            initialized: false,
            highest: 0,
            bitmap: 0,
        }
    }

    /// Returns `true` if `seq` is fresh and records it; returns `false` if duplicate or too old.
    pub fn accept(&mut self, seq: u32) -> bool {
        if !self.initialized {
            self.initialized = true;
            self.highest = seq;
            self.bitmap = 1;
            return true;
        }
        let diff = seq.wrapping_sub(self.highest) as i32;
        if diff == 0 {
            return false;
        }
        if diff > 0 {
            let shift = diff as u32;
            if shift >= 64 {
                self.bitmap = 1;
            } else {
                self.bitmap = (self.bitmap << shift) | 1;
            }
            self.highest = seq;
            true
        } else {
            let age = (-diff) as u32;
            if age >= 64 {
                return false;
            }
            let mask = 1u64 << age;
            if (self.bitmap & mask) != 0 {
                return false;
            }
            self.bitmap |= mask;
            true
        }
    }

    #[must_use]
    pub const fn highest(&self) -> Option<u32> {
        if self.initialized {
            Some(self.highest)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_window_accepts_reordered_and_drops_duplicates_and_stale() {
        let mut w = ReplayWindow::new();
        assert!(w.accept(10));
        assert!(!w.accept(10)); // duplicate
        assert!(w.accept(12)); // ahead
        assert!(w.accept(11)); // reordered inside window
        assert!(!w.accept(11)); // duplicate reordered
        assert!(w.accept(100)); // jump forward clears old window
        assert!(!w.accept(36)); // age == 64 -> too old
        assert!(w.accept(37)); // age == 63 -> still inside window
        assert!(!w.accept(37));
    }

    #[test]
    fn rate_limiter_sheds_flood_and_caps_tracked_peer_memory() {
        let mut limiter = PeerRateLimiter::new(
            PeerRatePolicy {
                packets_per_sec: 10,
                packet_burst: 3,
                bytes_per_sec: 10_000,
                byte_burst: 10_000,
                reliable_events_per_sec: 2,
                reliable_event_burst: 2,
            },
            4,
        );
        let p = PeerId(1);
        assert!(
            limiter
                .check_inbound(p, Lane::InputUnreliable, 32, 0)
                .is_ok()
        );
        assert!(
            limiter
                .check_inbound(p, Lane::InputUnreliable, 32, 0)
                .is_ok()
        );
        assert!(
            limiter
                .check_inbound(p, Lane::InputUnreliable, 32, 0)
                .is_ok()
        );
        assert!(matches!(
            limiter.check_inbound(p, Lane::InputUnreliable, 32, 0),
            Err(NetError::RateLimited { .. })
        ));
        // After 200ms at 10 pkt/s, 2 tokens refill.
        assert!(
            limiter
                .check_inbound(p, Lane::InputUnreliable, 32, 200)
                .is_ok()
        );

        // Table cap never grows past max_peers = 4 under Sybil peer floods.
        for id in 2..20u64 {
            let _ = limiter.check_inbound(PeerId(id), Lane::InputUnreliable, 16, 300 + id);
            assert!(limiter.tracked_peers() <= 4);
        }
    }
}
