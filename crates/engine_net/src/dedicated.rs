//! Transport-agnostic headless dedicated authoritative server host and open Prometheus / JSON
//! metrics export (`#![forbid(unsafe_code)]`, pointer-width clean).
//!
//! Composes Patina's `ReplicationServer`, `PeerRateLimiter`, `IntegrityHook`, and
//! `NetReplayJournal` behind any [`TransportAdapter`] (native QUIC TLS 1.3, WebSocket fallback,
//! in-process simulator, or third-party transport) and exports scrapeable read-only metrics with
//! zero Patina-run telemetry or phone-home.
#![forbid(unsafe_code)]

use crate::limits::{PeerRateLimiter, PeerRatePolicy};
use crate::modes::{ShardLoadState, state_checksum};
use crate::presets::NetPresetConfig;
use crate::replay_evidence::{
    IntegrityHook, IntegritySessionEvent, IntegrityVerdict, NetReplayJournal, ReplayJoin,
    ReplayJournalHeader, ReplayLeave, ReplayPeerBinding, ReplayReviewIntegrityHook,
    TickNetTelemetry, verify_and_bisect_replay,
};
use crate::replication::{
    InterestScope, MoveInput2d, ReplicatedId, ReplicatedState2d, ReplicationServer, SnapshotDelta,
};
use crate::sim_transport::NetProfile;
use crate::traits::{Lane, NetError, PeerId, PlayerId, TransportAdapter, TransportEvent};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

const MAX_TICK_SAMPLES: usize = 256;

/// Read-only per-peer operational stats row (no secrets, tickets, or raw payload dumps).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerMetricsRow {
    pub peer_id: u64,
    pub player_id: u64,
    pub entity_id: u32,
    pub packets_in: u64,
    pub bytes_in: u64,
    pub packets_out: u64,
    pub bytes_out: u64,
    pub anomalies: u32,
}

/// Scrapeable read-only server operational metrics snapshot (JSON + OpenMetrics/Prometheus text).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerMetricsSnapshot {
    pub server_name: String,
    pub transport_protocol: String,
    pub degraded: bool,
    pub active_peers: u32,
    pub max_peers: u32,
    pub ticks_completed: u64,
    pub tick_p50_us: u64,
    pub tick_p95_us: u64,
    pub tick_p99_us: u64,
    pub total_packets_in: u64,
    pub total_packets_out: u64,
    pub total_bytes_in: u64,
    pub total_bytes_out: u64,
    pub rate_limited_packets: u64,
    pub anomalies_recorded: u64,
    pub shedding_state: ShardLoadState,
    pub per_peer: Vec<PeerMetricsRow>,
}

impl ServerMetricsSnapshot {
    /// Renders metrics in standard Prometheus / OpenMetrics text exposition format (no phone-home).
    #[must_use]
    pub fn to_prometheus_text(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::with_capacity(1024);
        let _ = writeln!(
            out,
            "# HELP patina_net_active_peers Currently connected authoritative server peers"
        );
        let _ = writeln!(out, "# TYPE patina_net_active_peers gauge");
        let _ = writeln!(out, "patina_net_active_peers {}", self.active_peers);
        let _ = writeln!(
            out,
            "# HELP patina_net_ticks_total Authoritative simulation ticks completed"
        );
        let _ = writeln!(out, "# TYPE patina_net_ticks_total counter");
        let _ = writeln!(out, "patina_net_ticks_total {}", self.ticks_completed);
        let _ = writeln!(
            out,
            "# HELP patina_net_tick_us Server authoritative tick duration percentiles in microseconds"
        );
        let _ = writeln!(out, "# TYPE patina_net_tick_us gauge");
        let _ = writeln!(
            out,
            "patina_net_tick_us{{quantile=\"0.50\"}} {}",
            self.tick_p50_us
        );
        let _ = writeln!(
            out,
            "patina_net_tick_us{{quantile=\"0.95\"}} {}",
            self.tick_p95_us
        );
        let _ = writeln!(
            out,
            "patina_net_tick_us{{quantile=\"0.99\"}} {}",
            self.tick_p99_us
        );
        let _ = writeln!(
            out,
            "# HELP patina_net_bytes_in_total Total validated inbound bytes"
        );
        let _ = writeln!(out, "# TYPE patina_net_bytes_in_total counter");
        let _ = writeln!(out, "patina_net_bytes_in_total {}", self.total_bytes_in);
        let _ = writeln!(
            out,
            "# HELP patina_net_bytes_out_total Total replicated outbound bytes"
        );
        let _ = writeln!(out, "# TYPE patina_net_bytes_out_total counter");
        let _ = writeln!(out, "patina_net_bytes_out_total {}", self.total_bytes_out);
        let _ = writeln!(
            out,
            "# HELP patina_net_rate_limited_packets_total Packets shed by per-peer token buckets"
        );
        let _ = writeln!(out, "# TYPE patina_net_rate_limited_packets_total counter");
        let _ = writeln!(
            out,
            "patina_net_rate_limited_packets_total {}",
            self.rate_limited_packets
        );
        let _ = writeln!(
            out,
            "# HELP patina_net_anomalies_total Server validation anomalies recorded"
        );
        let _ = writeln!(out, "# TYPE patina_net_anomalies_total counter");
        let _ = writeln!(
            out,
            "patina_net_anomalies_total {}",
            self.anomalies_recorded
        );
        out
    }
}

#[derive(Clone, Debug)]
struct ConnectedPeerSlot {
    player: PlayerId,
    entity: ReplicatedId,
    packets_in: u64,
    bytes_in: u64,
    packets_out: u64,
    bytes_out: u64,
    anomalies: u32,
}

/// Reusable headless authoritative server host driving any [`TransportAdapter`].
pub struct DedicatedServerHost {
    pub name: String,
    pub preset: NetPresetConfig,
    pub replication: ReplicationServer,
    pub limiter: PeerRateLimiter,
    pub integrity: ReplayReviewIntegrityHook,
    pub journal: NetReplayJournal,
    pub tick: u64,
    pub rate_limited_packets: u64,
    peers: BTreeMap<PeerId, ConnectedPeerSlot>,
    next_player_id: u64,
    tick_us_ring: VecDeque<u64>,
    inbound_scratch: Vec<TransportEvent>,
    /// Events polled while admitting peers before tick 1, handled by the next `step`.
    deferred_events: Vec<TransportEvent>,
    /// Roster changes since the last recorded frame, written with it.
    pending_joins: Vec<ReplayJoin>,
    pending_leaves: Vec<ReplayLeave>,
}

impl DedicatedServerHost {
    #[must_use]
    pub fn new(name: impl Into<String>, preset: NetPresetConfig) -> Self {
        let max_peers = usize::try_from(preset.max_players.max(1)).unwrap_or(16);
        let replication =
            ReplicationServer::new(preset.view_radius, preset.max_visible_entities as usize);
        let limiter = PeerRateLimiter::new(PeerRatePolicy::default(), max_peers.max(16));
        let journal = NetReplayJournal::new(
            ReplayJournalHeader {
                protocol_version: 1,
                schema_hash: 0xDED1_CA7E,
                content_hash: 0x0001_0001,
                seed: 0x2026_1211,
                impairment_profile: NetProfile::Lan,
                max_frames: 2048,
            },
            Vec::new(),
            Vec::new(),
        );
        Self {
            name: name.into(),
            preset,
            replication,
            limiter,
            integrity: ReplayReviewIntegrityHook::new(3, 8),
            journal,
            tick: 0,
            rate_limited_packets: 0,
            peers: BTreeMap::new(),
            next_player_id: 1,
            tick_us_ring: VecDeque::with_capacity(MAX_TICK_SAMPLES),
            inbound_scratch: Vec::new(),
            deferred_events: Vec::new(),
            pending_joins: Vec::new(),
            pending_leaves: Vec::new(),
        }
    }

    /// Registers a connected peer, spawning its owned replicated avatar and recording it in the
    /// replay journal: in the starting roster before the first frame, as a join afterwards.
    pub fn register_connected_peer(
        &mut self,
        peer: PeerId,
    ) -> Result<(PlayerId, ReplicatedId), NetError> {
        if let Some(slot) = self.peers.get(&peer) {
            return Ok((slot.player, slot.entity));
        }
        // Avatar IDs share the player counter; refuse rather than reuse an ID after u32::MAX.
        let eid = u32::try_from(self.next_player_id)
            .map(ReplicatedId)
            .map_err(|_| NetError::Rejected {
                code: "entity_id_exhausted",
                detail: format!(
                    "player {} has no free replicated avatar ID",
                    self.next_player_id
                ),
            })?;
        let pid = PlayerId(self.next_player_id);
        self.next_player_id = self.next_player_id.saturating_add(1);
        let start_x = ((pid.0.saturating_sub(1)) as f32) * 24.0;
        let avatar = ReplicatedState2d::from_pixels(
            eid,
            [start_x, 0.0],
            [0.0, 0.0],
            100,
            0,
            Some(pid),
            InterestScope::SpatialPublic,
        );
        self.replication.add_peer(peer, pid, 1, [start_x, 0.0]);
        self.replication.upsert_entity(avatar);
        let binding = ReplayPeerBinding::new(peer, pid, 1, eid);
        if self.journal.frames.is_empty() {
            self.journal.peers.push(binding);
            self.journal.initial_entities.push(avatar);
        } else {
            self.pending_joins.push(ReplayJoin { binding, avatar });
        }
        let _ = self
            .integrity
            .on_event(&IntegritySessionEvent::SessionStarted { player: pid, peer });
        self.peers.insert(
            peer,
            ConnectedPeerSlot {
                player: pid,
                entity: eid,
                packets_in: 0,
                bytes_in: 0,
                packets_out: 0,
                bytes_out: 0,
                anomalies: 0,
            },
        );
        Ok((pid, eid))
    }

    fn admit(&mut self, transport: &mut dyn TransportAdapter, peer: PeerId) {
        let cap = usize::try_from(self.preset.max_players.max(1)).unwrap_or(16);
        if self.peers.len() >= cap {
            transport.disconnect(peer, "server_full");
        } else if let Err(NetError::Rejected { code, .. }) = self.register_connected_peer(peer) {
            transport.disconnect(peer, code);
        }
    }

    /// Remove every trace of a peer. Idempotent: a refused peer's later `Disconnected` is a no-op.
    fn cleanup_peer(&mut self, peer: PeerId) {
        if let Some(slot) = self.peers.remove(&peer) {
            self.replication.despawn_entity(slot.entity);
            self.pending_leaves.push(ReplayLeave {
                peer,
                entity: slot.entity,
            });
            let _ = self
                .integrity
                .on_event(&IntegritySessionEvent::SessionEnded {
                    player: slot.player,
                    peer,
                });
        }
        self.replication.remove_peer(peer);
        self.limiter.remove_peer(peer);
    }

    /// Number of admitted peers.
    #[must_use]
    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }

    /// Polls `transport` for initial peer connections prior to tick 1 without advancing the
    /// simulation or recording empty pre-match frames into `self.journal`.
    pub fn accept_pending_connections(
        &mut self,
        transport: &mut dyn TransportAdapter,
        now_ms: u64,
    ) {
        self.inbound_scratch.clear();
        transport.poll(now_ms, &mut self.inbound_scratch);
        let events = std::mem::take(&mut self.inbound_scratch);
        for ev in events {
            if let TransportEvent::Connected { peer, .. } = ev {
                self.admit(transport, peer);
            } else {
                // Keep early input and disconnects for the first tick instead of dropping them.
                self.deferred_events.push(ev);
            }
        }
    }

    /// Advances one authoritative server tick over `transport` at millisecond clock `now_ms`.
    pub fn step(&mut self, transport: &mut dyn TransportAdapter, now_ms: u64) {
        let t0 = web_time::Instant::now();
        self.tick = self.tick.saturating_add(1);
        self.replication.tick = self.tick;

        self.inbound_scratch.clear();
        transport.poll(now_ms, &mut self.inbound_scratch);
        let mut events = std::mem::take(&mut self.deferred_events);
        events.append(&mut self.inbound_scratch);

        let mut tick_inputs = Vec::new();
        let mut tick_bytes_in = 0u32;
        let mut tick_bytes_out = 0u32;
        let anomalies_before = self.replication.anomalies.len();

        for ev in events {
            match ev {
                TransportEvent::Connected { peer, .. } => self.admit(transport, peer),
                TransportEvent::Disconnected { peer, .. } => self.cleanup_peer(peer),
                TransportEvent::Message {
                    peer,
                    lane,
                    payload,
                } => {
                    if self
                        .limiter
                        .check_inbound(peer, lane, payload.len(), now_ms)
                        .is_err()
                    {
                        self.rate_limited_packets = self.rate_limited_packets.saturating_add(1);
                        continue;
                    }
                    let plen = u64::try_from(payload.len()).unwrap_or(0);
                    tick_bytes_in =
                        tick_bytes_in.saturating_add(u32::try_from(payload.len()).unwrap_or(0));
                    if let Some(slot) = self.peers.get_mut(&peer) {
                        slot.packets_in = slot.packets_in.saturating_add(1);
                        slot.bytes_in = slot.bytes_in.saturating_add(plen);
                        if lane == Lane::InputUnreliable
                            && let Ok(inp) = MoveInput2d::decode(&payload)
                        {
                            let ent = slot.entity;
                            let _ = self.replication.apply_client_input(peer, ent, inp);
                            tick_inputs.push((peer, ent, inp));
                        }
                    }
                }
            }
        }

        // Feed any new anomalies through the game-owned IntegrityHook.
        let mut refuse_peers = Vec::new();
        for anomaly in self.replication.anomalies.iter().skip(anomalies_before) {
            if let Some((&peer, slot)) = self
                .peers
                .iter_mut()
                .find(|(_, s)| s.player == anomaly.player)
            {
                slot.anomalies = slot.anomalies.saturating_add(1);
                if let IntegrityVerdict::RefuseSession { reason, .. } =
                    self.integrity
                        .on_event(&IntegritySessionEvent::ServerAnomaly {
                            anomaly: anomaly.clone(),
                        })
                {
                    refuse_peers.push((peer, reason));
                }
            }
        }
        for (peer, reason) in refuse_peers {
            transport.disconnect(peer, &reason);
            self.cleanup_peer(peer);
        }

        // Broadcast interest-filtered bitpacked snapshots to every connected peer.
        let peer_ids: Vec<PeerId> = self.peers.keys().copied().collect();
        for peer in peer_ids {
            if let Ok(delta) = self.replication.build_snapshot_for_peer(peer)
                && let Ok(wire) = delta.encode()
                && transport.send(peer, Lane::StateUnreliable, &wire).is_ok()
            {
                let wlen = u64::try_from(wire.len()).unwrap_or(0);
                tick_bytes_out =
                    tick_bytes_out.saturating_add(u32::try_from(wire.len()).unwrap_or(0));
                if let Some(slot) = self.peers.get_mut(&peer) {
                    slot.packets_out = slot.packets_out.saturating_add(1);
                    slot.bytes_out = slot.bytes_out.saturating_add(wlen);
                }
            }
        }

        // Record authoritative tick digest + telemetry into the replay journal.
        let states: Vec<ReplicatedState2d> = self
            .replication
            .entity_ids()
            .filter_map(|id| self.replication.entity(id).copied())
            .collect();
        let csum = state_checksum(self.tick, &states);
        let new_anoms = u32::try_from(
            self.replication
                .anomalies
                .len()
                .saturating_sub(anomalies_before),
        )
        .unwrap_or(u32::MAX);
        let joins = std::mem::take(&mut self.pending_joins);
        let leaves = std::mem::take(&mut self.pending_leaves);
        self.journal.record_frame_with_roster(
            self.tick,
            joins,
            tick_inputs,
            leaves,
            csum,
            TickNetTelemetry {
                bytes_in: tick_bytes_in,
                bytes_out: tick_bytes_out,
                reconciliations: 0,
                anomalies: new_anoms,
                median_rtt_ms: 0,
            },
        );

        let us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
        if self.tick_us_ring.len() >= MAX_TICK_SAMPLES {
            self.tick_us_ring.pop_front();
        }
        self.tick_us_ring.push_back(us);
    }

    /// Builds a read-only operational metrics snapshot for Prometheus/JSON scraping & MCP.
    #[must_use]
    pub fn metrics_snapshot(&self, transport: &dyn TransportAdapter) -> ServerMetricsSnapshot {
        let mut sorted: Vec<u64> = self.tick_us_ring.iter().copied().collect();
        sorted.sort_unstable();
        let pct = |num: usize, den: usize| -> u64 {
            if sorted.is_empty() {
                0
            } else {
                sorted[((sorted.len() - 1) * num) / den]
            }
        };
        let sec = transport.security();
        let transport_protocol = match &sec {
            crate::traits::TransportSecurity::InProcess => "In-Process".into(),
            crate::traits::TransportSecurity::EncryptedAuthenticated { protocol, .. } => {
                protocol.clone()
            }
            crate::traits::TransportSecurity::DegradedEncrypted { protocol, .. } => {
                protocol.clone()
            }
            crate::traits::TransportSecurity::Unencrypted { reason } => {
                format!("Unencrypted ({reason})")
            }
        };
        let mut total_packets_in = 0u64;
        let mut total_packets_out = 0u64;
        let mut total_bytes_in = 0u64;
        let mut total_bytes_out = 0u64;
        let mut per_peer = Vec::with_capacity(self.peers.len());
        for (&peer, slot) in &self.peers {
            total_packets_in = total_packets_in.saturating_add(slot.packets_in);
            total_packets_out = total_packets_out.saturating_add(slot.packets_out);
            total_bytes_in = total_bytes_in.saturating_add(slot.bytes_in);
            total_bytes_out = total_bytes_out.saturating_add(slot.bytes_out);
            per_peer.push(PeerMetricsRow {
                peer_id: peer.0,
                player_id: slot.player.0,
                entity_id: slot.entity.0,
                packets_in: slot.packets_in,
                bytes_in: slot.bytes_in,
                packets_out: slot.packets_out,
                bytes_out: slot.bytes_out,
                anomalies: slot.anomalies,
            });
        }
        let active_peers = u32::try_from(self.peers.len()).unwrap_or(u32::MAX);
        let max_peers = self.preset.max_players.max(1);
        let shedding_state = if active_peers >= max_peers {
            ShardLoadState::RefusingJoins
        } else if active_peers.saturating_mul(10) >= max_peers.saturating_mul(8) {
            ShardLoadState::ReducedSnapshotRate
        } else {
            ShardLoadState::Normal
        };
        ServerMetricsSnapshot {
            server_name: self.name.clone(),
            transport_protocol,
            degraded: sec.is_degraded() || transport.stats().degraded,
            active_peers,
            max_peers,
            ticks_completed: self.tick,
            tick_p50_us: pct(50, 100),
            tick_p95_us: pct(95, 100),
            tick_p99_us: pct(99, 100),
            total_packets_in,
            total_packets_out,
            total_bytes_in,
            total_bytes_out,
            rate_limited_packets: self.rate_limited_packets,
            anomalies_recorded: u64::try_from(self.replication.anomalies.len()).unwrap_or(u64::MAX),
            shedding_state,
            per_peer,
        }
    }
}

/// Summary report from [`run_dedicated_server_smoke`] for Studio, MCP, and CI verification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DedicatedServerReport {
    pub metrics: ServerMetricsSnapshot,
    pub prometheus_text: String,
    pub replay_verified: bool,
    pub client_snapshots_received: u32,
    pub passed: bool,
}

/// Boots a live [`DedicatedServerHost`] (over encrypted native QUIC TLS 1.3 when `quic` is
/// enabled, or LAN simulator on Wasm), drives 12 authoritative ticks with connected client traffic,
/// exports JSON + Prometheus metrics, and verifies the recorded replay journal.
pub fn run_dedicated_server_smoke(
    preset: &NetPresetConfig,
) -> Result<DedicatedServerReport, NetError> {
    #[cfg(all(feature = "quic", not(target_family = "wasm")))]
    {
        run_dedicated_quic_smoke(preset)
    }
    #[cfg(not(all(feature = "quic", not(target_family = "wasm"))))]
    {
        run_dedicated_sim_smoke(preset)
    }
}

#[cfg(all(feature = "quic", not(target_family = "wasm")))]
fn run_dedicated_quic_smoke(preset: &NetPresetConfig) -> Result<DedicatedServerReport, NetError> {
    use crate::quic_adapter::{
        QuicClientAdapter, QuicClientConfig, QuicServerAdapter, QuicServerConfig,
        loopback_test_credentials,
    };
    use crate::traits::MAX_DATAGRAM_BYTES;
    use std::time::Duration;

    let (cert_der, key_der, pin) = loopback_test_credentials();
    let mut transport = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: preset.max_players.max(4),
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })?;
    let mut client = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: transport.local_addr().to_string(),
        server_name: "localhost".into(),
        pinned_cert_sha256: pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })?;

    let mut host = DedicatedServerHost::new("patina-dedicated-local", preset.clone());
    // Wait briefly for QUIC Connected event before tick 1 so initial_entities matches tick 1.
    for _ in 0..80 {
        host.accept_pending_connections(&mut transport, 0);
        if !host.peers.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    let mut client_snaps = 0u32;
    let mut client_evs = Vec::new();
    for step_idx in 1..=12u64 {
        let inp = MoveInput2d {
            tick: step_idx,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        let _ = client.send(PeerId(1), Lane::InputUnreliable, &inp.encode()?);
        std::thread::sleep(Duration::from_millis(2));
        host.step(&mut transport, step_idx * 16);
        client.poll(step_idx * 16, &mut client_evs);
        for ev in client_evs.drain(..) {
            if let TransportEvent::Message {
                lane: Lane::StateUnreliable,
                payload,
                ..
            } = ev
                && SnapshotDelta::decode(&payload).is_ok()
            {
                client_snaps = client_snaps.saturating_add(1);
            }
        }
    }

    let metrics = host.metrics_snapshot(&transport);
    let prometheus_text = metrics.to_prometheus_text();
    let replay_res = verify_and_bisect_replay(&host.journal);
    let passed = metrics.active_peers >= 1
        && client_snaps >= 1
        && replay_res.verified
        && prometheus_text.contains("patina_net_tick_us{quantile=\"0.99\"}");
    Ok(DedicatedServerReport {
        metrics,
        prometheus_text,
        replay_verified: replay_res.verified,
        client_snapshots_received: client_snaps,
        passed,
    })
}

#[cfg(not(all(feature = "quic", not(target_family = "wasm"))))]
fn run_dedicated_sim_smoke(preset: &NetPresetConfig) -> Result<DedicatedServerReport, NetError> {
    use crate::sim_transport::SimulatedLink;

    let mut link = SimulatedLink::pair(NetProfile::Lan, 0xDED1);
    let mut host = DedicatedServerHost::new("patina-dedicated-sim", preset.clone());
    // Pump initial connect event.
    host.step(&mut link.server, 0);

    let mut client_snaps = 0u32;
    let mut client_evs = Vec::new();
    for step_idx in 1..=12u64 {
        let now = step_idx * 16;
        let inp = MoveInput2d {
            tick: step_idx,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        let _ = link
            .client
            .send(PeerId(1), Lane::InputUnreliable, &inp.encode()?);
        link.pump(now);
        host.step(&mut link.server, now);
        link.pump(now + 8);
        link.client.poll(now + 8, &mut client_evs);
        for ev in client_evs.drain(..) {
            if let TransportEvent::Message {
                lane: Lane::StateUnreliable,
                payload,
                ..
            } = ev
                && SnapshotDelta::decode(&payload).is_ok()
            {
                client_snaps = client_snaps.saturating_add(1);
            }
        }
    }

    let metrics = host.metrics_snapshot(&link.server);
    let prometheus_text = metrics.to_prometheus_text();
    let replay_res = verify_and_bisect_replay(&host.journal);
    let passed = metrics.active_peers >= 1
        && client_snaps >= 1
        && replay_res.verified
        && prometheus_text.contains("patina_net_tick_us{quantile=\"0.99\"}");
    Ok(DedicatedServerReport {
        metrics,
        prometheus_text,
        replay_verified: replay_res.verified,
        client_snapshots_received: client_snaps,
        passed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Net;

    #[test]
    fn dedicated_server_exports_prometheus_metrics_and_verifies_replay() {
        let rep = run_dedicated_server_smoke(&Net::coop().dedicated()).expect("dedicated smoke");
        eprintln!(
            "Dedicated server: transport={}, peers={}, ticks={}, p50/p95/p99={}/{}/{}us, snaps={}, replay_ok={}",
            rep.metrics.transport_protocol,
            rep.metrics.active_peers,
            rep.metrics.ticks_completed,
            rep.metrics.tick_p50_us,
            rep.metrics.tick_p95_us,
            rep.metrics.tick_p99_us,
            rep.client_snapshots_received,
            rep.replay_verified
        );
        assert!(rep.passed, "dedicated smoke failed: {rep:?}");
        assert!(rep.prometheus_text.contains("patina_net_active_peers 1"));
    }

    /// Hands out scripted events and records what the host sends and disconnects.
    #[derive(Default)]
    struct Scripted {
        inbound: Vec<TransportEvent>,
        sent: Vec<(PeerId, Lane, Vec<u8>)>,
        disconnected: Vec<(PeerId, String)>,
    }
    impl TransportAdapter for Scripted {
        fn poll(&mut self, _now_ms: u64, out: &mut Vec<TransportEvent>) {
            out.append(&mut self.inbound);
        }
        fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
            self.sent.push((peer, lane, payload.to_vec()));
            Ok(())
        }
        fn disconnect(&mut self, peer: PeerId, reason: &str) {
            self.disconnected.push((peer, reason.to_owned()));
        }
        fn security(&self) -> crate::traits::TransportSecurity {
            crate::traits::TransportSecurity::InProcess
        }
        fn stats(&self) -> crate::traits::TransportStats {
            crate::traits::TransportStats::default()
        }
    }

    fn connected(peer: u64) -> TransportEvent {
        TransportEvent::Connected {
            peer: PeerId(peer),
            remote_label: "test".into(),
        }
    }

    fn input(peer: u64, tick: u64, axis_x: i8) -> TransportEvent {
        TransportEvent::Message {
            peer: PeerId(peer),
            lane: Lane::InputUnreliable,
            payload: MoveInput2d {
                tick,
                axis_x,
                axis_y: 0,
                actions: 0,
            }
            .encode()
            .unwrap(),
        }
    }

    fn last_snapshot_for(t: &Scripted, peer: u64) -> SnapshotDelta {
        let (_, _, wire) = t
            .sent
            .iter()
            .rev()
            .find(|(p, lane, _)| *p == PeerId(peer) && *lane == Lane::StateUnreliable)
            .expect("snapshot sent");
        SnapshotDelta::decode(wire).unwrap()
    }

    #[test]
    fn refused_and_disconnected_peers_despawn_avatars_and_free_replication_state() {
        let mut host = DedicatedServerHost::new("cleanup", Net::coop().dedicated());
        let mut t = Scripted {
            inbound: vec![connected(1), connected(2)],
            ..Default::default()
        };
        host.step(&mut t, 0);
        let hostile = host.peers[&PeerId(2)].entity;
        assert_eq!(host.replication.peer_count(), 2);
        assert!(
            last_snapshot_for(&t, 1)
                .upserts
                .iter()
                .any(|e| e.id == hostile)
        );

        // i8::MIN axes are anomalies; the review hook refuses the session after 8.
        let mut tick = 1;
        while host.peers.contains_key(&PeerId(2)) {
            tick += 1;
            assert!(tick < 40, "hostile peer never refused");
            t.inbound = vec![input(2, tick, i8::MIN)];
            host.step(&mut t, tick * 16);
        }
        assert!(t.disconnected.iter().any(|(p, _)| *p == PeerId(2)));
        assert_eq!(host.replication.peer_count(), 1);
        assert!(host.replication.entity(hostile).is_none());
        // Without client acks every snapshot is full, so a despawn shows as absence.
        let snap = last_snapshot_for(&t, 1);
        assert!(
            snap.removes.contains(&hostile)
                || (snap.baseline_tick == 0 && snap.upserts.iter().all(|e| e.id != hostile)),
            "{snap:?}"
        );

        // The transport's own Disconnected for the refused peer is a no-op.
        t.inbound = vec![TransportEvent::Disconnected {
            peer: PeerId(2),
            reason: "closed".into(),
        }];
        host.step(&mut t, 1000);
        assert_eq!(host.peer_count(), 1);

        t.inbound = vec![TransportEvent::Disconnected {
            peer: PeerId(1),
            reason: "closed".into(),
        }];
        host.step(&mut t, 1016);
        assert_eq!(host.replication.peer_count(), 0);
        assert_eq!(host.peer_count(), 0);
        assert!(verify_and_bisect_replay(&host.journal).verified);
    }

    #[test]
    fn accept_pending_connections_keeps_early_messages_for_tick_one() {
        let mut host = DedicatedServerHost::new("early", Net::coop().dedicated());
        let mut t = Scripted {
            inbound: vec![connected(1), input(1, 1, 127)],
            ..Default::default()
        };
        host.accept_pending_connections(&mut t, 0);
        let entity = host.peers[&PeerId(1)].entity;
        let before = host.replication.entity(entity).unwrap().pos_x_q64;
        host.step(&mut t, 16);
        assert_ne!(host.replication.entity(entity).unwrap().pos_x_q64, before);
        assert_eq!(host.journal.frames[0].inputs.len(), 1);
    }

    #[test]
    fn late_joiners_and_leavers_replay_and_survive_journal_eviction() {
        let mut preset = Net::coop().dedicated();
        preset.max_players = 4;
        let mut host = DedicatedServerHost::new("late", preset);
        host.journal.max_frames = 8;
        let mut t = Scripted {
            inbound: vec![connected(1)],
            ..Default::default()
        };
        host.step(&mut t, 0);
        for tick in 2..=30u64 {
            let mut events = vec![input(1, tick, 90)];
            match tick {
                5 => events.push(connected(2)),
                6..=20 => events.push(input(2, tick, -60)),
                21 => events.push(TransportEvent::Disconnected {
                    peer: PeerId(2),
                    reason: "left".into(),
                }),
                24 => events.push(connected(3)),
                25..=30 => events.push(input(3, tick, 40)),
                _ => {}
            }
            t.inbound = events;
            host.step(&mut t, tick * 16);
            let result = verify_and_bisect_replay(&host.journal);
            assert!(result.verified, "tick {tick}: {result:?}");
        }
        // Eviction folded the early frames, including peer 2's join and leave, into the base.
        assert_eq!(host.journal.frames.len(), 8);
        assert!(host.journal.peers.iter().all(|p| p.peer != PeerId(2)));
        assert!(
            host.journal
                .frames
                .iter()
                .any(|f| f.joins.iter().any(|j| j.binding.peer == PeerId(3)))
        );
        assert!(host.journal.peers.iter().any(|p| p.last_input_tick > 0));
        let parsed =
            NetReplayJournal::from_json_str(&host.journal.to_json_string().unwrap()).unwrap();
        assert!(verify_and_bisect_replay(&parsed).verified);
    }

    #[test]
    fn exhausted_avatar_ids_refuse_the_peer_instead_of_reusing_one() {
        let mut host = DedicatedServerHost::new("ids", Net::coop().dedicated());
        host.next_player_id = u64::from(u32::MAX) + 1;
        let mut t = Scripted {
            inbound: vec![connected(9)],
            ..Default::default()
        };
        host.step(&mut t, 0);
        assert_eq!(host.peer_count(), 0);
        assert_eq!(
            t.disconnected,
            vec![(PeerId(9), "entity_id_exhausted".to_owned())]
        );
    }
}
