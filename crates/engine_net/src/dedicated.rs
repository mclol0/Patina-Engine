//! Transport-agnostic headless dedicated authoritative server host and open Prometheus / JSON
//! metrics export (`#![forbid(unsafe_code)]`, pointer-width clean).
//!
//! Composes Patina's `ServerSessionManager`, `ReplicationServer`, `PeerRateLimiter`,
//! `IntegrityHook`, and `NetReplayJournal` behind any [`TransportAdapter`] (native QUIC TLS 1.3, WebSocket fallback,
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
use crate::session::{
    AssignRefusal, RejectCode, ServerPolicy, ServerSessionManager, SessionMessage, SessionState,
};
use crate::session_client::{SessionClient, SessionEvent, SessionTarget};
use crate::sim_transport::NetProfile;
use crate::traits::{
    AllowAllLocalAuth, Authenticator, Lane, NetError, PeerId, PlayerId, TransportAdapter,
    TransportEvent,
};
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
    /// Sequence number of the next state delta sent to this peer.
    next_state_seq: u32,
    packets_in: u64,
    bytes_in: u64,
    packets_out: u64,
    bytes_out: u64,
    anomalies: u32,
}

/// The session policy a [`DedicatedServerHost`] enforces for `preset`. Clients need its
/// [`SessionTarget`] to connect.
#[must_use]
pub fn dedicated_session_policy(preset: &NetPresetConfig) -> ServerPolicy {
    ServerPolicy {
        schema_hash: preset.schema_hash,
        tick_rate_hz: preset.sim_tick_hz,
        snapshot_rate_hz: preset.snapshot_hz,
        max_players: preset.max_players.max(1),
        allow_unencrypted: preset.allow_unencrypted_transport,
        ..ServerPolicy::default()
    }
}

/// Reusable headless authoritative server host driving any [`TransportAdapter`].
///
/// A connected peer becomes a player only after the session handshake: exact version, schema,
/// content and mode match, encrypted transport unless the preset allows plaintext, and the
/// game's [`Authenticator`]. The player's avatar spawns then, `Welcome` names it, and inputs are
/// accepted only in sequence after that. Snapshots go out as `StateDelta` messages stamped with
/// the session's replication epoch.
pub struct DedicatedServerHost {
    pub name: String,
    pub preset: NetPresetConfig,
    pub sessions: ServerSessionManager,
    pub replication: ReplicationServer,
    pub limiter: PeerRateLimiter,
    pub integrity: ReplayReviewIntegrityHook,
    pub journal: NetReplayJournal,
    pub tick: u64,
    pub rate_limited_packets: u64,
    peers: BTreeMap<PeerId, ConnectedPeerSlot>,
    policy: ServerPolicy,
    authenticator: Box<dyn Authenticator>,
    next_entity_id: u64,
    /// Inputs accepted while admitting peers before tick 1, applied on the next `step`.
    deferred_inputs: Vec<(PeerId, MoveInput2d)>,
    tick_us_ring: VecDeque<u64>,
    inbound_scratch: Vec<TransportEvent>,
    /// Roster changes since the last recorded frame, written with it.
    pending_joins: Vec<ReplayJoin>,
    pending_leaves: Vec<ReplayLeave>,
    /// Set when the host has no safe session key: every connection is then refused with this.
    refusing: Option<String>,
}

/// Wasm hosts cannot accept remote connections, so they keep the deterministic session key.
#[cfg(target_family = "wasm")]
#[allow(clippy::unnecessary_wraps)] // matches the native signature
fn session_secret_key() -> Result<[u8; 32], String> {
    Ok([0; 32])
}

/// 32 bytes of OS randomness for the session manager's secret key.
#[cfg(not(target_family = "wasm"))]
fn session_secret_key() -> Result<[u8; 32], String> {
    let mut key = [0u8; 32];
    getrandom::getrandom(&mut key).map_err(|e| {
        format!("server refuses players: no OS randomness for session secrets ({e})")
    })?;
    Ok(key)
}

impl DedicatedServerHost {
    #[must_use]
    /// A host for `preset`. On native targets its session secrets are keyed with 32 bytes of OS
    /// randomness, so resume secrets cannot be guessed.
    ///
    /// If the OS has no randomness to give, the host fails closed: it refuses every connection,
    /// and [`Self::refusal_reason`] says why. A server binary should check that before it binds.
    pub fn new(name: impl Into<String>, preset: NetPresetConfig) -> Self {
        Self::with_key_source(name, preset, session_secret_key())
    }

    fn with_key_source(
        name: impl Into<String>,
        preset: NetPresetConfig,
        key: Result<[u8; 32], String>,
    ) -> Self {
        let (key, refusing) = match key {
            Ok(key) => (key, None),
            Err(why) => {
                log::error!("{why}");
                ([0; 32], Some(why))
            }
        };
        let max_peers = usize::try_from(preset.max_players.max(1)).unwrap_or(16);
        let replication =
            ReplicationServer::new(preset.view_radius, preset.max_visible_entities as usize);
        let limiter = PeerRateLimiter::new(PeerRatePolicy::default(), max_peers.max(16));
        let policy = dedicated_session_policy(&preset);
        // The journal names the session clients joined, as the ready line does.
        let journal = NetReplayJournal::new(
            ReplayJournalHeader {
                protocol_version: policy.protocol_version,
                schema_hash: policy.schema_hash,
                content_hash: policy.content_hash,
                seed: 0x2026_1211,
                impairment_profile: NetProfile::Lan,
                max_frames: 2048,
            },
            Vec::new(),
            Vec::new(),
        );
        Self {
            name: name.into(),
            sessions: ServerSessionManager::with_secret_key(policy.clone(), key),
            policy,
            authenticator: Box::new(AllowAllLocalAuth::default()),
            preset,
            replication,
            limiter,
            integrity: ReplayReviewIntegrityHook::new(3, 8),
            journal,
            tick: 0,
            rate_limited_packets: 0,
            peers: BTreeMap::new(),
            next_entity_id: 1,
            deferred_inputs: Vec::new(),
            tick_us_ring: VecDeque::with_capacity(MAX_TICK_SAMPLES),
            inbound_scratch: Vec::new(),
            pending_joins: Vec::new(),
            pending_leaves: Vec::new(),
            refusing,
        }
    }

    /// Why the host refuses every connection, if it does: it had no OS randomness to key its
    /// session secrets with.
    #[must_use]
    pub fn refusal_reason(&self) -> Option<&str> {
        self.refusing.as_deref()
    }

    /// Use `authenticator` to admit players. The default, [`AllowAllLocalAuth`], admits every
    /// ticket and is for local development only.
    #[must_use]
    pub fn with_authenticator(mut self, authenticator: Box<dyn Authenticator>) -> Self {
        self.authenticator = authenticator;
        self
    }

    /// What clients must present in `ClientHello` to join this host.
    #[must_use]
    pub fn session_target(&self) -> SessionTarget {
        SessionTarget::from(&self.policy)
    }

    /// Decide where an authenticated player goes, without changing anything yet.
    fn place(
        peers: &BTreeMap<PeerId, ConnectedPeerSlot>,
        cap: usize,
        next_entity_id: u64,
        player: PlayerId,
    ) -> Result<ReplicatedId, AssignRefusal> {
        if peers.len() >= cap {
            return Err(AssignRefusal {
                code: RejectCode::ServerFull,
                detail: format!("the server holds at most {cap} players"),
            });
        }
        if peers.values().any(|slot| slot.player == player) {
            return Err(AssignRefusal {
                code: RejectCode::AuthRefused,
                detail: format!("player {} is already connected", player.0),
            });
        }
        // Refuse rather than reuse an entity ID after u32::MAX.
        u32::try_from(next_entity_id)
            .map(ReplicatedId)
            .map_err(|_| AssignRefusal {
                code: RejectCode::ServerFull,
                detail: "no free replicated entity ID".into(),
            })
    }

    /// Spawn an admitted player's avatar and record it in the replay journal: in the starting
    /// roster before the first frame, as a join afterwards.
    fn spawn_player(&mut self, peer: PeerId, player: PlayerId, entity: ReplicatedId) {
        self.next_entity_id = u64::from(entity.0).saturating_add(1);
        let start_x = (entity.0.saturating_sub(1) as f32) * 24.0;
        let avatar = ReplicatedState2d::from_pixels(
            entity,
            [start_x, 0.0],
            [0.0, 0.0],
            100,
            0,
            Some(player),
            InterestScope::SpatialPublic,
        );
        self.replication.add_peer(peer, player, 1, [start_x, 0.0]);
        self.replication.upsert_entity(avatar);
        let binding = ReplayPeerBinding::new(peer, player, 1, entity);
        if self.journal.frames.is_empty() {
            self.journal.peers.push(binding);
            self.journal.initial_entities.push(avatar);
        } else {
            self.pending_joins.push(ReplayJoin { binding, avatar });
        }
        let _ = self
            .integrity
            .on_event(&IntegritySessionEvent::SessionStarted { player, peer });
        self.peers.insert(
            peer,
            ConnectedPeerSlot {
                player,
                entity,
                next_state_seq: 1,
                packets_in: 0,
                bytes_in: 0,
                packets_out: 0,
                bytes_out: 0,
                anomalies: 0,
            },
        );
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
        self.sessions.on_disconnected(peer);
    }

    /// Number of players that completed the handshake.
    #[must_use]
    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }

    /// Transport peers of the players that completed the handshake, in ID order.
    #[must_use]
    pub fn peer_ids(&self) -> Vec<PeerId> {
        self.peers.keys().copied().collect()
    }

    /// Polls `transport` and runs handshakes before tick 1, without advancing the simulation or
    /// recording empty pre-match frames into `self.journal`. Inputs accepted meanwhile are
    /// applied on the first tick.
    pub fn accept_pending_connections(
        &mut self,
        transport: &mut dyn TransportAdapter,
        now_ms: u64,
    ) {
        self.inbound_scratch.clear();
        transport.poll(now_ms, &mut self.inbound_scratch);
        let events = std::mem::take(&mut self.inbound_scratch);
        let mut inputs = std::mem::take(&mut self.deferred_inputs);
        let _ = self.handle_events(transport, events, now_ms, &mut inputs);
        self.deferred_inputs = inputs;
    }

    /// Run transport events through rate limits and the session layer. Accepted inputs are
    /// appended to `inputs`; returns the bytes received.
    fn handle_events(
        &mut self,
        transport: &mut dyn TransportAdapter,
        events: Vec<TransportEvent>,
        now_ms: u64,
        inputs: &mut Vec<(PeerId, MoveInput2d)>,
    ) -> u32 {
        let mut bytes_in = 0u32;
        for event in events {
            match event {
                TransportEvent::Connected { peer, remote_label } => {
                    if let Some(why) = &self.refusing {
                        transport.disconnect(peer, why);
                        continue;
                    }
                    self.sessions.on_connected_at(peer, remote_label, now_ms);
                }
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
                    bytes_in =
                        bytes_in.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX));
                    if let Some(slot) = self.peers.get_mut(&peer) {
                        slot.packets_in = slot.packets_in.saturating_add(1);
                        slot.bytes_in = slot
                            .bytes_in
                            .saturating_add(u64::try_from(payload.len()).unwrap_or(u64::MAX));
                    }
                    if let Some(input) =
                        self.on_session_message(transport, peer, lane, &payload, now_ms)
                    {
                        inputs.push((peer, input));
                    }
                }
            }
        }
        // A connection that never finishes the handshake would hold a transport slot forever.
        for peer in self.sessions.expire_stalled_handshakes(now_ms) {
            transport.disconnect(peer, "session handshake timed out");
            self.cleanup_peer(peer);
        }
        bytes_in
    }

    /// One message through the session layer: answer the handshake, admit the player when it
    /// completes, refuse it when it fails, and return an accepted movement input.
    fn on_session_message(
        &mut self,
        transport: &mut dyn TransportAdapter,
        peer: PeerId,
        lane: Lane,
        payload: &[u8],
        now_ms: u64,
    ) -> Option<MoveInput2d> {
        let security = transport.peer_security(peer);
        let cap = usize::try_from(self.policy.max_players).unwrap_or(usize::MAX);
        let mut placed = None;
        let outcome = {
            let Self {
                sessions,
                authenticator,
                peers,
                next_entity_id,
                ..
            } = self;
            sessions.on_message_assigning(
                peer,
                lane,
                payload,
                now_ms,
                &security,
                authenticator.as_mut(),
                &mut |peer, player| {
                    let entity = Self::place(peers, cap, *next_entity_id, player)?;
                    placed = Some((peer, player, entity));
                    Ok(Some(entity))
                },
            )
        };
        // The session layer counts and drops bad packets instead of failing.
        let (replies, accepted) = outcome.ok()?;
        if let Some((peer, player, entity)) = placed {
            self.spawn_player(peer, player, entity);
        }
        let mut refusal = None;
        for (reply_lane, reply) in &replies {
            if let SessionMessage::Reject { code, detail } = reply {
                refusal = Some(format!("rejected: {}: {detail}", code.as_str()));
            }
            if let Ok(bytes) = reply.encode() {
                let _ = transport.send(peer, *reply_lane, &bytes);
            }
        }
        if self.sessions.peer_state(peer) == SessionState::Failed {
            // Some transports drop unsent data on close, so the reason repeats the Reject.
            let reason = refusal.unwrap_or_else(|| "rejected".into());
            transport.disconnect(peer, &reason);
            self.cleanup_peer(peer);
            return None;
        }
        let (_player, _tick, input) = accepted?;
        MoveInput2d::decode(&input).ok()
    }

    /// Advances one authoritative server tick over `transport` at millisecond clock `now_ms`.
    pub fn step(&mut self, transport: &mut dyn TransportAdapter, now_ms: u64) {
        let t0 = web_time::Instant::now();
        self.tick = self.tick.saturating_add(1);
        self.replication.tick = self.tick;

        self.sessions.server_tick = self.tick;

        self.inbound_scratch.clear();
        transport.poll(now_ms, &mut self.inbound_scratch);
        let events = std::mem::take(&mut self.inbound_scratch);

        let mut tick_inputs = Vec::new();
        let mut tick_bytes_out = 0u32;
        let anomalies_before = self.replication.anomalies_total;
        let mut tick_anomalies = Vec::new();
        let mut inputs = std::mem::take(&mut self.deferred_inputs);
        let tick_bytes_in = self.handle_events(transport, events, now_ms, &mut inputs);
        // Apply in the order the replay journal records them: by peer (each peer has one
        // avatar), then input tick. Arrival order varies with UDP reordering; replay must not.
        inputs.sort_by_key(|(peer, input)| (*peer, input.tick));
        for (peer, input) in inputs {
            if let Some(slot) = self.peers.get(&peer) {
                let entity = slot.entity;
                let before = self.replication.anomalies_total;
                let _ = self.replication.apply_client_input(peer, entity, input);
                // Taken per input: the replication server keeps only recent anomalies.
                tick_anomalies.extend(self.replication.anomalies_since(before).cloned());
                tick_inputs.push((peer, entity, input));
            }
        }

        // Feed any new anomalies through the game-owned IntegrityHook.
        let mut refuse_peers = Vec::new();
        for anomaly in tick_anomalies {
            if let Some((&peer, slot)) = self
                .peers
                .iter_mut()
                .find(|(_, s)| s.player == anomaly.player)
            {
                slot.anomalies = slot.anomalies.saturating_add(1);
                if let IntegrityVerdict::RefuseSession { reason, .. } = self
                    .integrity
                    .on_event(&IntegritySessionEvent::ServerAnomaly { anomaly })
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
            let (Some(epoch), Some(slot)) =
                (self.sessions.peer_epoch(peer), self.peers.get_mut(&peer))
            else {
                continue;
            };
            let seq = slot.next_state_seq;
            slot.next_state_seq = seq.wrapping_add(1);
            if let Ok(delta) = self.replication.build_snapshot_for_peer(peer)
                && let Ok(snapshot) = delta.encode()
                && let Ok(wire) = (SessionMessage::StateDelta {
                    seq,
                    epoch,
                    tick: self.tick,
                    payload: snapshot,
                })
                .encode()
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
                .anomalies_total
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
            anomalies_recorded: self.replication.anomalies_total,
            shedding_state,
            per_peer,
        }
    }
}

/// Count and drain the snapshots among a session client's events.
fn count_snapshots(events: &mut Vec<SessionEvent>) -> u32 {
    let count = events
        .drain(..)
        .filter(|e| matches!(e, SessionEvent::State { payload, .. } if SnapshotDelta::decode(payload).is_ok()))
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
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
    let mut session = SessionClient::new(host.session_target(), b"local-dev".to_vec(), [0x5A; 16]);
    let mut client_evs = Vec::new();
    // Finish the handshake before tick 1, so the player is in the replay's starting roster.
    for _ in 0..500 {
        host.accept_pending_connections(&mut transport, 0);
        session.poll(&mut client, 0, &mut client_evs);
        if host.peer_count() >= 1 && session.is_active() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    client_evs.clear();

    let mut client_snaps = 0u32;
    for step_idx in 1..=12u64 {
        let inp = MoveInput2d {
            tick: step_idx,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        let _ = session.send_input(&mut client, step_idx, inp.encode()?);
        std::thread::sleep(Duration::from_millis(2));
        host.step(&mut transport, step_idx * 16);
        session.poll(&mut client, step_idx * 16, &mut client_evs);
        client_snaps = client_snaps.saturating_add(count_snapshots(&mut client_evs));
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
    let mut session = SessionClient::new(host.session_target(), b"local-dev".to_vec(), [0x5A; 16]);
    let mut client_evs = Vec::new();
    // Finish the handshake before tick 1, so the player is in the replay's starting roster.
    let mut now = 0u64;
    for _ in 0..64 {
        link.pump(now);
        session.poll(&mut link.client, now, &mut client_evs);
        link.pump(now);
        host.accept_pending_connections(&mut link.server, now);
        if host.peer_count() >= 1 && session.is_active() {
            break;
        }
        now += 4;
    }
    client_evs.clear();

    let mut client_snaps = 0u32;
    for step_idx in 1..=12u64 {
        let now = now + step_idx * 16;
        let inp = MoveInput2d {
            tick: step_idx,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        let _ = session.send_input(&mut link.client, step_idx, inp.encode()?);
        link.pump(now);
        host.step(&mut link.server, now);
        link.pump(now + 8);
        session.poll(&mut link.client, now + 8, &mut client_evs);
        client_snaps = client_snaps.saturating_add(count_snapshots(&mut client_evs));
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

    /// Each native host keys its session secrets with its own OS randomness.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn dedicated_hosts_key_session_secrets_with_os_randomness() {
        let a = DedicatedServerHost::new("a", Net::coop().dedicated());
        let b = DedicatedServerHost::new("b", Net::coop().dedicated());
        assert_ne!(a.sessions.secret_key(), [0; 32]);
        assert_ne!(a.sessions.secret_key(), b.sessions.secret_key());
    }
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

    use crate::session::{ClientSession, DEFAULT_HANDSHAKE_TIMEOUT_MS};
    use crate::traits::{AuthRefusal, ConnectionFacts, TransportSecurity, TransportStats};

    /// Hands out scripted events and records what the host sends and disconnects.
    #[derive(Default)]
    struct Scripted {
        inbound: Vec<TransportEvent>,
        sent: Vec<(PeerId, Lane, Vec<u8>)>,
        disconnected: Vec<(PeerId, String)>,
        plaintext: bool,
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
        fn security(&self) -> TransportSecurity {
            if self.plaintext {
                TransportSecurity::Unencrypted {
                    reason: "test".into(),
                }
            } else {
                TransportSecurity::InProcess
            }
        }
        fn stats(&self) -> TransportStats {
            TransportStats::default()
        }
    }

    fn connected(peer: u64) -> TransportEvent {
        TransportEvent::Connected {
            peer: PeerId(peer),
            remote_label: "test".into(),
        }
    }

    fn message(peer: PeerId, lane: Lane, msg: &SessionMessage) -> TransportEvent {
        TransportEvent::Message {
            peer,
            lane,
            payload: msg.encode().unwrap(),
        }
    }

    fn move_input(tick: u64, axis_x: i8) -> Vec<u8> {
        MoveInput2d {
            tick,
            axis_x,
            axis_y: 0,
            actions: 0,
        }
        .encode()
        .unwrap()
    }

    /// A scripted client running a real `ClientSession` against the host.
    struct Player {
        peer: PeerId,
        session: ClientSession,
        /// How far into `Scripted::sent` this player has read.
        read_to: usize,
        states: u32,
    }

    impl Player {
        fn new(host: &DedicatedServerHost, peer: u64) -> Self {
            let target = host.session_target();
            Self::with_schema(peer, target.schema_hash, target)
        }

        fn with_schema(peer: u64, schema_hash: u64, target: SessionTarget) -> Self {
            Self {
                peer: PeerId(peer),
                session: ClientSession::new(
                    schema_hash,
                    target.content_hash,
                    target.mode_id,
                    b"ticket".to_vec(),
                ),
                read_to: 0,
                states: 0,
            }
        }

        fn hello(&mut self) -> Vec<TransportEvent> {
            let hello = self.session.begin_handshake([1; 16]);
            vec![
                connected(self.peer.0),
                message(self.peer, Lane::ControlReliable, &hello),
            ]
        }

        /// Read what the host sent this player since the last call; return its replies.
        fn read(&mut self, t: &Scripted) -> Vec<TransportEvent> {
            let mut replies = Vec::new();
            for (peer, _, bytes) in &t.sent[self.read_to..] {
                if *peer != self.peer {
                    continue;
                }
                if let Ok((reply, state)) = self.session.on_message(bytes, 0) {
                    if let Some((lane, msg)) = reply {
                        replies.push(message(self.peer, lane, &msg));
                    }
                    if state.is_some() {
                        self.states += 1;
                    }
                }
            }
            self.read_to = t.sent.len();
            replies
        }

        fn active(&self) -> bool {
            self.session.state == SessionState::Active
        }

        fn input(&mut self, tick: u64, axis_x: i8) -> TransportEvent {
            let frame = self
                .session
                .make_input_frame(tick, move_input(tick, axis_x))
                .expect("player is active");
            message(self.peer, Lane::InputUnreliable, &frame)
        }
    }

    /// Run handshakes before tick 1 until every player is welcomed or refused.
    fn join_before_start(
        host: &mut DedicatedServerHost,
        t: &mut Scripted,
        players: &mut [&mut Player],
    ) {
        let mut events: Vec<_> = players.iter_mut().flat_map(|p| p.hello()).collect();
        for _ in 0..4 {
            t.inbound = events;
            host.accept_pending_connections(t, 0);
            events = players.iter_mut().flat_map(|p| p.read(t)).collect();
        }
    }

    fn last_snapshot_for(t: &Scripted, peer: PeerId) -> SnapshotDelta {
        let (_, _, wire) = t
            .sent
            .iter()
            .rev()
            .find(|(p, lane, _)| *p == peer && *lane == Lane::StateUnreliable)
            .expect("snapshot sent");
        let SessionMessage::StateDelta { payload, .. } = SessionMessage::decode(wire).unwrap()
        else {
            panic!("state lane carried a non-state message");
        };
        SnapshotDelta::decode(&payload).unwrap()
    }

    fn entity_count(host: &DedicatedServerHost) -> usize {
        host.replication.entity_ids().count()
    }

    /// The replication server keeps only its 256 most recent anomalies. Every later anomaly must
    /// still reach the integrity hook and the metrics, or a long-running server stops refusing
    /// cheaters.
    #[test]
    fn anomalies_past_the_recent_window_still_reach_the_integrity_hook() {
        let mut host = DedicatedServerHost::new("anomalies", Net::coop().dedicated());
        host.integrity = ReplayReviewIntegrityHook::new(250, 300);
        let mut t = Scripted::default();
        let (mut p1, mut p2) = (Player::new(&host, 1), Player::new(&host, 2));
        join_before_start(&mut host, &mut t, &mut [&mut p1, &mut p2]);
        let mut tick = 0;
        while host.peers.contains_key(&PeerId(2)) {
            tick += 1;
            assert!(
                tick <= 300,
                "hostile peer never refused: total {} slot {}",
                host.replication.anomalies_total,
                host.peers[&PeerId(2)].anomalies
            );
            t.inbound = vec![p2.input(tick, i8::MIN), p1.input(tick, 0)];
            host.step(&mut t, tick * 16);
        }
        assert_eq!(tick, 300, "refused at the 300th anomaly");
        assert!(t.disconnected.iter().any(|(p, _)| *p == PeerId(2)));
        assert_eq!(host.replication.anomalies_total, 300);
        assert_eq!(
            host.replication.anomalies.len(),
            crate::replication::MAX_RECENT_ANOMALIES
        );
        assert_eq!(host.replication.anomalies.back().unwrap().tick, 300);
        assert_eq!(host.metrics_snapshot(&t).anomalies_recorded, 300);
        assert_eq!(host.journal.frames.back().unwrap().telemetry.anomalies, 1);
    }

    #[test]
    fn refused_and_disconnected_peers_despawn_avatars_and_free_replication_state() {
        let mut host = DedicatedServerHost::new("cleanup", Net::coop().dedicated());
        let mut t = Scripted::default();
        let (mut p1, mut p2) = (Player::new(&host, 1), Player::new(&host, 2));
        join_before_start(&mut host, &mut t, &mut [&mut p1, &mut p2]);
        assert!(p1.active() && p2.active());
        host.step(&mut t, 0);
        let hostile = host.peers[&PeerId(2)].entity;
        assert_eq!(host.replication.peer_count(), 2);
        assert!(
            last_snapshot_for(&t, PeerId(1))
                .upserts
                .iter()
                .any(|e| e.id == hostile)
        );

        // i8::MIN axes are anomalies; the review hook refuses the session after 8.
        let mut tick = 1;
        while host.peers.contains_key(&PeerId(2)) {
            tick += 1;
            assert!(tick < 40, "hostile peer never refused");
            t.inbound = vec![p2.input(tick, i8::MIN)];
            host.step(&mut t, tick * 16);
        }
        assert!(t.disconnected.iter().any(|(p, _)| *p == PeerId(2)));
        assert_eq!(host.replication.peer_count(), 1);
        assert!(host.replication.entity(hostile).is_none());
        // Without client acks every snapshot is full, so a despawn shows as absence.
        let snap = last_snapshot_for(&t, PeerId(1));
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
        assert_eq!(host.sessions.peer_state(PeerId(1)), SessionState::Closed);
        assert!(verify_and_bisect_replay(&host.journal).verified);
    }

    /// Connections that never finish the handshake are dropped once their deadline passes,
    /// so they cannot hold every slot; a real player then joins.
    #[test]
    fn stalled_handshakes_are_disconnected_and_free_their_slots() {
        let mut host = DedicatedServerHost::new("stalled", Net::coop().dedicated());
        let mut t = Scripted {
            inbound: vec![connected(7), connected(8)],
            ..Scripted::default()
        };
        host.accept_pending_connections(&mut t, 1_000);
        host.accept_pending_connections(&mut t, 1_000 + DEFAULT_HANDSHAKE_TIMEOUT_MS - 1);
        assert!(t.disconnected.is_empty(), "dropped before the deadline");
        host.accept_pending_connections(&mut t, 1_000 + DEFAULT_HANDSHAKE_TIMEOUT_MS);
        let mut dropped: Vec<_> = t
            .disconnected
            .iter()
            .map(|(p, r)| (p.0, r.as_str()))
            .collect();
        dropped.sort_unstable();
        assert_eq!(
            dropped,
            [
                (7, "session handshake timed out"),
                (8, "session handshake timed out")
            ]
        );
        assert_eq!(host.sessions.handshake_timeouts, 2);
        assert_eq!(host.sessions.peer_state(PeerId(7)), SessionState::Closed);

        // A player who completes the handshake in time is never expired.
        let mut p1 = Player::new(&host, 1);
        join_before_start(&mut host, &mut t, &mut [&mut p1]);
        assert!(p1.active());
        host.step(&mut t, 60_000);
        assert_eq!(host.peer_count(), 1);
        assert_eq!(t.disconnected.len(), 2);
    }

    /// Without OS randomness the host refuses every player instead of keying resume secrets
    /// with something guessable.
    #[test]
    fn a_host_without_randomness_refuses_every_player() {
        let mut host = DedicatedServerHost::with_key_source(
            "no-entropy",
            Net::coop().dedicated(),
            Err("no randomness".into()),
        );
        assert_eq!(host.refusal_reason(), Some("no randomness"));
        let mut t = Scripted {
            inbound: vec![connected(1)],
            ..Scripted::default()
        };
        host.accept_pending_connections(&mut t, 0);
        assert_eq!(
            t.disconnected,
            vec![(PeerId(1), "no randomness".to_owned())]
        );
        assert_eq!(host.sessions.peer_state(PeerId(1)), SessionState::Closed);
        assert_eq!(
            DedicatedServerHost::new("ok", Net::coop().dedicated()).refusal_reason(),
            None
        );
    }

    /// The replay journal records the session clients join, not placeholder hashes.
    #[test]
    fn the_replay_journal_header_names_the_session() {
        let mut preset = Net::coop().dedicated();
        preset.schema_hash = 0x5EED_0001_2345_6789;
        let host = DedicatedServerHost::new("journal", preset);
        let target = host.session_target();
        let journal = &host.journal;
        assert_eq!(journal.schema_hash, 0x5EED_0001_2345_6789);
        assert_eq!(journal.schema_hash, target.schema_hash);
        assert_eq!(journal.content_hash, target.content_hash);
        assert_eq!(journal.protocol_version, host.policy.protocol_version);
    }

    #[test]
    fn accept_pending_connections_keeps_early_inputs_for_tick_one() {
        let mut host = DedicatedServerHost::new("early", Net::coop().dedicated());
        let mut t = Scripted::default();
        let mut p1 = Player::new(&host, 1);
        join_before_start(&mut host, &mut t, &mut [&mut p1]);
        t.inbound = vec![p1.input(1, 127)];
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
        let mut t = Scripted::default();
        let mut p1 = Player::new(&host, 1);
        let mut p2 = Player::new(&host, 2);
        let mut p3 = Player::new(&host, 3);
        join_before_start(&mut host, &mut t, &mut [&mut p1]);
        host.step(&mut t, 0);
        for tick in 2..=30u64 {
            let mut events = vec![p1.input(tick, 90)];
            events.extend(p1.read(&t));
            match tick {
                5 => events.extend(p2.hello()),
                24 => events.extend(p3.hello()),
                21 => events.push(TransportEvent::Disconnected {
                    peer: PeerId(2),
                    reason: "left".into(),
                }),
                _ => {}
            }
            for (player, axis) in [(&mut p2, -60), (&mut p3, 40)] {
                let replies = player.read(&t);
                if tick < 21 || player.peer == PeerId(3) {
                    events.extend(replies);
                    if player.active() {
                        events.push(player.input(tick, axis));
                    }
                }
            }
            t.inbound = events;
            host.step(&mut t, tick * 16);
            let result = verify_and_bisect_replay(&host.journal);
            assert!(result.verified, "tick {tick}: {result:?}");
        }
        assert!(p3.active());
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
    fn exhausted_entity_ids_refuse_the_player_instead_of_reusing_one() {
        let mut host = DedicatedServerHost::new("ids", Net::coop().dedicated());
        host.next_entity_id = u64::from(u32::MAX) + 1;
        let mut t = Scripted::default();
        let mut p9 = Player::new(&host, 9);
        join_before_start(&mut host, &mut t, &mut [&mut p9]);
        assert_eq!(host.peer_count(), 0);
        assert_eq!(entity_count(&host), 0);
        assert_eq!(
            p9.session.last_reject.as_ref().map(|r| r.0),
            Some(RejectCode::ServerFull)
        );
        assert_eq!(
            t.disconnected,
            vec![(
                PeerId(9),
                "rejected: server_full: no free replicated entity ID".to_owned()
            )]
        );
    }

    #[test]
    fn inputs_before_the_handshake_are_dropped_and_spawn_nothing() {
        let mut host = DedicatedServerHost::new("early-input", Net::coop().dedicated());
        let frame = SessionMessage::InputFrame {
            seq: 1,
            tick: 1,
            payload: move_input(1, 127),
        };
        let mut t = Scripted {
            inbound: vec![
                connected(1),
                message(PeerId(1), Lane::InputUnreliable, &frame),
                // A bare movement packet, as hosts accepted before sessions were wired in.
                TransportEvent::Message {
                    peer: PeerId(1),
                    lane: Lane::InputUnreliable,
                    payload: move_input(2, 127),
                },
            ],
            ..Default::default()
        };
        host.step(&mut t, 16);
        assert_eq!(host.peer_count(), 0);
        assert_eq!(entity_count(&host), 0);
        assert!(host.sessions.dropped_pre_active >= 1);
        assert!(t.sent.is_empty(), "{:?}", t.sent);
        assert!(host.journal.frames[0].inputs.is_empty());
    }

    struct RefuseAll;
    impl Authenticator for RefuseAll {
        fn verify(
            &mut self,
            _ticket: &[u8],
            _facts: &ConnectionFacts,
        ) -> Result<PlayerId, AuthRefusal> {
            Err(AuthRefusal {
                code: "banned",
                message: "ticket refused by the game".into(),
            })
        }
    }

    #[test]
    fn wrong_schema_refused_tickets_and_plaintext_are_rejected_and_disconnected() {
        let preset = Net::coop().dedicated();
        let cases = [
            ("schema", "rejected: schema_mismatch: "),
            (
                "ticket",
                "rejected: auth_refused: ticket refused by the game",
            ),
            ("plaintext", "rejected: unencrypted_refused: "),
        ];
        for (name, reason) in cases {
            let mut host = DedicatedServerHost::new(name, preset.clone());
            if name == "ticket" {
                host = host.with_authenticator(Box::new(RefuseAll));
            }
            let mut t = Scripted {
                plaintext: name == "plaintext",
                ..Default::default()
            };
            let mut player = if name == "schema" {
                Player::with_schema(1, 0xBAD, host.session_target())
            } else {
                Player::new(&host, 1)
            };
            join_before_start(&mut host, &mut t, &mut [&mut player]);
            assert_eq!(player.session.state, SessionState::Failed, "{name}");
            assert_eq!(host.peer_count(), 0, "{name}");
            assert_eq!(entity_count(&host), 0, "{name}");
            assert_eq!(t.disconnected.len(), 1, "{name}");
            assert!(
                t.disconnected[0].1.starts_with(reason),
                "{name}: {:?}",
                t.disconnected
            );
        }

        // A preset that allows plaintext admits the same peer.
        let mut open = preset;
        open.allow_unencrypted_transport = true;
        let mut host = DedicatedServerHost::new("plaintext-allowed", open);
        let mut t = Scripted {
            plaintext: true,
            ..Default::default()
        };
        let mut player = Player::new(&host, 1);
        join_before_start(&mut host, &mut t, &mut [&mut player]);
        assert!(player.active());
    }

    /// UDP can deliver a later input first. The host must apply a tick's inputs in the order the
    /// journal records them, or the replay of honest, reordered traffic diverges.
    #[test]
    fn reordered_inputs_within_a_tick_replay_identically() {
        let mut host = DedicatedServerHost::new("reorder", Net::coop().dedicated());
        let mut t = Scripted::default();
        let mut p1 = Player::new(&host, 1);
        join_before_start(&mut host, &mut t, &mut [&mut p1]);
        let first = p1.input(1, 127);
        let second = p1.input(2, 127);
        t.inbound = vec![second, first];
        host.step(&mut t, 16);
        assert_eq!(host.journal.frames[0].inputs.len(), 2);
        let result = verify_and_bisect_replay(&host.journal);
        assert!(result.verified, "{result:?}");
        assert_eq!(result.first_divergent_tick, None);
    }

    #[test]
    fn welcome_names_the_avatar_and_replayed_inputs_are_dropped() {
        let mut host = DedicatedServerHost::new("welcome", Net::coop().dedicated());
        let mut t = Scripted::default();
        let mut p1 = Player::new(&host, 1);
        join_before_start(&mut host, &mut t, &mut [&mut p1]);
        let avatar = host.peers[&PeerId(1)].entity;
        assert_eq!(p1.session.controlled_entity, Some(avatar));

        // The same input frame twice: the session's replay window drops the copy.
        let input = p1.input(1, 127);
        t.inbound = vec![input.clone(), input];
        host.step(&mut t, 16);
        assert_eq!(host.sessions.dropped_replays, 1);
        assert_eq!(host.journal.frames[0].inputs.len(), 1);

        // Snapshots arrive as StateDelta messages the client's session accepts.
        let _ = p1.read(&t);
        assert_eq!(p1.states, 1);
        assert!(
            last_snapshot_for(&t, PeerId(1))
                .upserts
                .iter()
                .any(|e| e.id == avatar)
        );
    }
}
