//! Deterministic multiplayer input-replay evidence bundles, first-divergent-tick desync
//! bisection, embedded per-tick network telemetry, and an optional game-owned integrity /
//! anti-cheat hook seam (`#![forbid(unsafe_code)]`, pointer-width clean).
//!
//! - **Replay review is Patina's wedge:** a disputed match is re-simulated deterministically from
//!   its bounded `NetReplayJournal` to verify outcomes or pinpoint the exact `first_divergent_tick`.
//! - **Privacy by construction:** journals never store auth tickets, resume secrets, raw client
//!   IPs, or private chat messages.
//! - **No engine kernel driver or ban list:** `IntegrityHook` is an optional game-owned seam
//!   defaulting to `NoOpIntegrityHook` (never bundles, downloads, or silently enables kernel software).
#![forbid(unsafe_code)]

use crate::modes::state_checksum;
use crate::replication::{
    AnomalyEvent, InterestScope, MoveInput2d, ReplicatedId, ReplicatedState2d, ReplicationServer,
};
use crate::sim_transport::NetProfile;
use crate::traits::{NetError, PeerId, PlayerId};
use engine_core::digest::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Current fixed format version for serialized [`NetReplayJournal`] evidence bundles.
/// Version 2 adds per-frame joins and leaves and per-peer input counters; version 1 bundles,
/// which have neither, still load.
pub const REPLAY_JOURNAL_FORMAT_VERSION: u16 = 2;
const OLDEST_READABLE_REPLAY_FORMAT: u16 = 1;
/// Hard retention cap on ticks retained per journal (10 minutes at 60 Hz).
pub const MAX_REPLAY_TICKS: usize = 36_000;
/// Hard cap on opaque challenge/response passthrough payload for `IntegrityHook`.
pub const MAX_INTEGRITY_PAYLOAD_BYTES: usize = 4096;

/// Embedded per-tick network profiling telemetry ("the Halo lesson": makes lag reports actionable).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickNetTelemetry {
    pub bytes_in: u32,
    pub bytes_out: u32,
    pub reconciliations: u32,
    pub anomalies: u32,
    pub median_rtt_ms: u32,
}

/// One recorded tick of canonical inputs, server state checksum, and embedded network telemetry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetReplayFrame {
    pub tick: u64,
    /// Canonical server-accepted inputs for this tick, sorted by `(peer_id, entity_id)`.
    pub inputs: Vec<(PeerId, ReplicatedId, MoveInput2d)>,
    /// Server authoritative SHA-256 `state_checksum` after applying `inputs`.
    pub server_checksum: String,
    /// Embedded network stats observed on this tick.
    pub telemetry: TickNetTelemetry,
    /// Peers admitted since the previous frame, applied before `inputs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joins: Vec<ReplayJoin>,
    /// Peers removed during this tick (disconnected or refused), applied after `inputs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaves: Vec<ReplayLeave>,
}

/// A peer that joined after the journal's first frame, with its spawned avatar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayJoin {
    pub binding: ReplayPeerBinding,
    pub avatar: ReplicatedState2d,
}

/// A peer removed from the match, with the avatar despawned alongside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayLeave {
    pub peer: PeerId,
    pub entity: ReplicatedId,
}

/// Peer roster binding recorded at match start (contains no IP addresses, tickets, or secrets).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayPeerBinding {
    pub peer: PeerId,
    pub player: PlayerId,
    pub team_id: u16,
    pub controlled_entity: ReplicatedId,
    /// Server input-validation state at the journal's first frame. Zero for a fresh peer; set
    /// when old frames are evicted so replay continues from the same per-peer state.
    #[serde(default)]
    pub last_input_tick: u64,
    #[serde(default)]
    pub action_cooldown_until_tick: u64,
}

impl ReplayPeerBinding {
    #[must_use]
    pub fn new(
        peer: PeerId,
        player: PlayerId,
        team_id: u16,
        controlled_entity: ReplicatedId,
    ) -> Self {
        Self {
            peer,
            player,
            team_id,
            controlled_entity,
            last_input_tick: 0,
            action_cooldown_until_tick: 0,
        }
    }
}

/// Fixed-width metadata header recorded once at the start of a [`NetReplayJournal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayJournalHeader {
    pub protocol_version: u16,
    pub schema_hash: u64,
    pub content_hash: u64,
    pub seed: u64,
    pub impairment_profile: NetProfile,
    pub max_frames: u32,
}

/// Self-contained, bounded, privacy-redacted multiplayer replay evidence bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetReplayJournal {
    pub format_version: u16,
    pub protocol_version: u16,
    pub schema_hash: u64,
    pub content_hash: u64,
    pub seed: u64,
    pub impairment_profile: NetProfile,
    pub max_frames: u32,
    pub peers: Vec<ReplayPeerBinding>,
    pub initial_entities: Vec<ReplicatedState2d>,
    pub frames: VecDeque<NetReplayFrame>,
}

impl NetReplayJournal {
    #[must_use]
    pub fn new(
        header: ReplayJournalHeader,
        mut peers: Vec<ReplayPeerBinding>,
        mut initial_entities: Vec<ReplicatedState2d>,
    ) -> Self {
        peers.sort_by_key(|p| (p.peer, p.player));
        initial_entities.sort_by_key(|e| e.id);
        Self {
            format_version: REPLAY_JOURNAL_FORMAT_VERSION,
            protocol_version: header.protocol_version,
            schema_hash: header.schema_hash,
            content_hash: header.content_hash,
            seed: header.seed,
            impairment_profile: header.impairment_profile,
            max_frames: header
                .max_frames
                .clamp(1, u32::try_from(MAX_REPLAY_TICKS).unwrap_or(u32::MAX)),
            peers,
            initial_entities,
            frames: VecDeque::new(),
        }
    }

    /// Appends one recorded tick with a fixed roster; see [`Self::record_frame_with_roster`].
    pub fn record_frame(
        &mut self,
        tick: u64,
        inputs: Vec<(PeerId, ReplicatedId, MoveInput2d)>,
        server_checksum: String,
        telemetry: TickNetTelemetry,
    ) {
        self.record_frame_with_roster(
            tick,
            Vec::new(),
            inputs,
            Vec::new(),
            server_checksum,
            telemetry,
        );
    }

    /// Appends one recorded tick, canonically sorting its roster changes and inputs. When the
    /// retention cap evicts the oldest frame, that frame is folded into the starting roster and
    /// entities, so the retained frames still replay from a matching state.
    pub fn record_frame_with_roster(
        &mut self,
        tick: u64,
        mut joins: Vec<ReplayJoin>,
        mut inputs: Vec<(PeerId, ReplicatedId, MoveInput2d)>,
        mut leaves: Vec<ReplayLeave>,
        server_checksum: String,
        telemetry: TickNetTelemetry,
    ) {
        joins.sort_by_key(|j| (j.binding.peer, j.binding.player));
        inputs.sort_by_key(|(peer, ent, inp)| (*peer, *ent, inp.tick));
        leaves.sort_by_key(|l| (l.peer, l.entity));
        let cap = usize::try_from(self.max_frames)
            .unwrap_or(MAX_REPLAY_TICKS)
            .min(MAX_REPLAY_TICKS);
        while self.frames.len() >= cap {
            if let Some(oldest) = self.frames.pop_front() {
                self.rebase_past(&oldest);
            }
        }
        self.frames.push_back(NetReplayFrame {
            tick,
            inputs,
            server_checksum,
            telemetry,
            joins,
            leaves,
        });
    }

    /// Advance the starting roster and entities past an evicted frame.
    fn rebase_past(&mut self, frame: &NetReplayFrame) {
        let mut server = replay_server(&self.peers, &self.initial_entities);
        apply_replay_frame(&mut server, frame);
        let mut peers: Vec<ReplayPeerBinding> = self
            .peers
            .iter()
            .copied()
            .chain(frame.joins.iter().map(|j| j.binding))
            .filter(|b| !frame.leaves.iter().any(|l| l.peer == b.peer))
            .collect();
        for binding in &mut peers {
            if let Some((last, cooldown)) = server.peer_input_counters(binding.peer) {
                binding.last_input_tick = last;
                binding.action_cooldown_until_tick = cooldown;
            }
        }
        peers.sort_by_key(|p| (p.peer, p.player));
        self.peers = peers;
        self.initial_entities = server
            .entity_ids()
            .filter_map(|id| server.entity(id).copied())
            .collect();
    }

    /// Computes a pointer-width-clean canonical SHA-256 digest of the entire evidence bundle.
    #[must_use]
    pub fn canonical_bundle_digest(&self) -> String {
        let mut raw = Vec::with_capacity(64 + self.frames.len() * 48);
        raw.extend_from_slice(&self.format_version.to_le_bytes());
        raw.extend_from_slice(&self.protocol_version.to_le_bytes());
        raw.extend_from_slice(&self.schema_hash.to_le_bytes());
        raw.extend_from_slice(&self.content_hash.to_le_bytes());
        raw.extend_from_slice(&self.seed.to_le_bytes());
        let frame_count = u64::try_from(self.frames.len()).unwrap_or(u64::MAX);
        raw.extend_from_slice(&frame_count.to_le_bytes());
        for f in &self.frames {
            raw.extend_from_slice(&f.tick.to_le_bytes());
            raw.extend_from_slice(f.server_checksum.as_bytes());
            raw.extend_from_slice(&f.telemetry.bytes_in.to_le_bytes());
            raw.extend_from_slice(&f.telemetry.bytes_out.to_le_bytes());
            raw.extend_from_slice(&f.telemetry.anomalies.to_le_bytes());
            // Roster changes are hashed only when present, so fixed-roster digests are unchanged.
            for j in &f.joins {
                raw.extend_from_slice(b"join");
                raw.extend_from_slice(&j.binding.peer.0.to_le_bytes());
                raw.extend_from_slice(&j.binding.player.0.to_le_bytes());
                raw.extend_from_slice(&j.binding.controlled_entity.0.to_le_bytes());
            }
            for l in &f.leaves {
                raw.extend_from_slice(b"leave");
                raw.extend_from_slice(&l.peer.0.to_le_bytes());
                raw.extend_from_slice(&l.entity.0.to_le_bytes());
            }
        }
        sha256_hex(&raw)
    }

    /// Exports the evidence bundle to bounded JSON for offline review, CI, or MCP inspection.
    pub fn to_json_string(&self) -> Result<String, NetError> {
        serde_json::to_string(self).map_err(|e| NetError::Malformed {
            reason: format!("failed to serialize replay journal: {e}"),
        })
    }

    /// Parses a bounded JSON evidence bundle with strict retention & version verification.
    pub fn from_json_str(raw: &str) -> Result<Self, NetError> {
        if raw.len() > 8 * 1024 * 1024 {
            return Err(NetError::Malformed {
                reason: "replay evidence bundle exceeds 8 MiB safety cap".into(),
            });
        }
        let journal: Self = serde_json::from_str(raw).map_err(|e| NetError::Malformed {
            reason: format!("invalid replay evidence bundle JSON: {e}"),
        })?;
        if !(OLDEST_READABLE_REPLAY_FORMAT..=REPLAY_JOURNAL_FORMAT_VERSION)
            .contains(&journal.format_version)
        {
            return Err(NetError::Rejected {
                code: "unsupported_replay_version",
                detail: format!(
                    "unsupported replay format version {}",
                    journal.format_version
                ),
            });
        }
        if journal.frames.len() > MAX_REPLAY_TICKS {
            return Err(NetError::Malformed {
                reason: "replay journal exceeds MAX_REPLAY_TICKS retention cap".into(),
            });
        }
        Ok(journal)
    }
}

/// Outcome of deterministically re-simulating and bisecting a [`NetReplayJournal`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayBisectResult {
    pub ticks_verified: u64,
    pub verified: bool,
    pub first_divergent_tick: Option<u64>,
    pub expected_checksum: Option<String>,
    pub actual_checksum: Option<String>,
    pub culprit_inputs: Vec<(u64, u32, i8, i8, u8)>,
    pub telemetry_at_divergence: Option<TickNetTelemetry>,
    pub total_anomalies_recorded: u64,
}

/// Deterministically re-simulates `journal` from its initial entities + peer inputs and returns
/// either full verification or the exact `first_divergent_tick` with forensic context.
#[must_use]
pub fn verify_and_bisect_replay(journal: &NetReplayJournal) -> ReplayBisectResult {
    let mut server = replay_server(&journal.peers, &journal.initial_entities);

    let mut verified_count = 0u64;
    for frame in &journal.frames {
        apply_replay_frame(&mut server, frame);
        let states: Vec<ReplicatedState2d> = server
            .entity_ids()
            .filter_map(|id| server.entity(id).copied())
            .collect();
        let actual = state_checksum(frame.tick, &states);
        if actual != frame.server_checksum {
            let culprit_inputs = frame
                .inputs
                .iter()
                .map(|(p, e, i)| (p.0, e.0, i.axis_x, i.axis_y, i.actions))
                .collect();
            return ReplayBisectResult {
                ticks_verified: verified_count,
                verified: false,
                first_divergent_tick: Some(frame.tick),
                expected_checksum: Some(frame.server_checksum.clone()),
                actual_checksum: Some(actual),
                culprit_inputs,
                telemetry_at_divergence: Some(frame.telemetry),
                total_anomalies_recorded: u64::try_from(server.anomalies.len()).unwrap_or(u64::MAX),
            };
        }
        verified_count = verified_count.saturating_add(1);
    }

    ReplayBisectResult {
        ticks_verified: verified_count,
        verified: true,
        first_divergent_tick: None,
        expected_checksum: None,
        actual_checksum: None,
        culprit_inputs: Vec::new(),
        telemetry_at_divergence: None,
        total_anomalies_recorded: u64::try_from(server.anomalies.len()).unwrap_or(u64::MAX),
    }
}

fn replay_server(peers: &[ReplayPeerBinding], entities: &[ReplicatedState2d]) -> ReplicationServer {
    let mut server = ReplicationServer::new(0.0, 256);
    for p in peers {
        server.add_peer(p.peer, p.player, p.team_id, [0.0, 0.0]);
        server.set_peer_input_counters(p.peer, p.last_input_tick, p.action_cooldown_until_tick);
    }
    for &ent in entities {
        server.upsert_entity(ent);
    }
    server
}

/// Apply one frame in the server's order: admissions, then inputs, then removals.
fn apply_replay_frame(server: &mut ReplicationServer, frame: &NetReplayFrame) {
    server.tick = frame.tick;
    for j in &frame.joins {
        let b = j.binding;
        server.add_peer(b.peer, b.player, b.team_id, [0.0, 0.0]);
        server.set_peer_input_counters(b.peer, b.last_input_tick, b.action_cooldown_until_tick);
        server.upsert_entity(j.avatar);
    }
    for &(peer, ent_id, inp) in &frame.inputs {
        let _ = server.apply_client_input(peer, ent_id, inp);
    }
    for l in &frame.leaves {
        server.despawn_entity(l.entity);
        server.remove_peer(l.peer);
    }
}

/// Decision returned by a game-owned [`IntegrityHook`] (anti-cheat / moderation integration seam).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum IntegrityVerdict {
    Allow,
    FlagForReplayReview { reason: String },
    RefuseSession { code: String, reason: String },
}

/// Lifecycle & opaque challenge/response events delivered to a game-owned [`IntegrityHook`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IntegritySessionEvent {
    SessionStarted { player: PlayerId, peer: PeerId },
    OpaqueChallengeResponse { player: PlayerId, payload: Vec<u8> },
    ServerAnomaly { anomaly: AnomalyEvent },
    SessionEnded { player: PlayerId, peer: PeerId },
}

/// Optional game-owned integrity / third-party anti-cheat seam.
///
/// Patina NEVER ships a kernel driver, account system, or global ban database. Games either keep
/// [`NoOpIntegrityHook`] or plug in server-side replay flagging or an explicit third-party vendor
/// (EAC / BattlEye / VAC) behind this bounded, synchronous trait.
pub trait IntegrityHook: Send + Sync {
    fn on_event(&mut self, event: &IntegritySessionEvent) -> IntegrityVerdict;
}

/// Safe default integrity hook that performs zero external checks and never refuses sessions.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoOpIntegrityHook;

impl IntegrityHook for NoOpIntegrityHook {
    fn on_event(&mut self, _event: &IntegritySessionEvent) -> IntegrityVerdict {
        IntegrityVerdict::Allow
    }
}

/// Pure server-side anomaly-threshold hook that flags sessions for deterministic replay review
/// first and only refuses sessions after crossing the game's configured severe threshold.
#[derive(Clone, Debug)]
pub struct ReplayReviewIntegrityHook {
    pub flag_threshold: u32,
    pub refuse_threshold: u32,
    counts: std::collections::BTreeMap<PlayerId, u32>,
}

impl ReplayReviewIntegrityHook {
    #[must_use]
    pub fn new(flag_threshold: u32, refuse_threshold: u32) -> Self {
        Self {
            flag_threshold: flag_threshold.max(1),
            refuse_threshold: refuse_threshold.max(flag_threshold.max(1)),
            counts: std::collections::BTreeMap::new(),
        }
    }
}

impl IntegrityHook for ReplayReviewIntegrityHook {
    fn on_event(&mut self, event: &IntegritySessionEvent) -> IntegrityVerdict {
        match event {
            IntegritySessionEvent::OpaqueChallengeResponse { payload, .. }
                if payload.len() > MAX_INTEGRITY_PAYLOAD_BYTES =>
            {
                IntegrityVerdict::RefuseSession {
                    code: "integrity_payload_oversized".into(),
                    reason: "Opaque integrity payload exceeded 4 KiB cap".into(),
                }
            }
            IntegritySessionEvent::ServerAnomaly { anomaly } => {
                let count = self.counts.entry(anomaly.player).or_insert(0);
                *count = count.saturating_add(1);
                if *count >= self.refuse_threshold {
                    IntegrityVerdict::RefuseSession {
                        code: "server_anomaly_threshold".into(),
                        reason: format!(
                            "Player {:?} reached {count} server validation anomalies ({})",
                            anomaly.player, anomaly.code
                        ),
                    }
                } else if *count >= self.flag_threshold {
                    IntegrityVerdict::FlagForReplayReview {
                        reason: format!(
                            "Player {:?} flagged after {count} anomalies ({})",
                            anomaly.player, anomaly.code
                        ),
                    }
                } else {
                    IntegrityVerdict::Allow
                }
            }
            IntegritySessionEvent::SessionEnded { player, .. } => {
                self.counts.remove(player);
                IntegrityVerdict::Allow
            }
            _ => IntegrityVerdict::Allow,
        }
    }
}

/// Summary report returned by [`run_replay_evidence_check`] for Studio, MCP, and CI verification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayEvidenceReport {
    pub recorded_ticks: u64,
    pub clean_replay_verified: bool,
    pub tampered_first_divergent_tick: Option<u64>,
    pub bundle_json_bytes: u32,
    pub bundle_digest: String,
    pub integrity_flagged_ok: bool,
    pub integrity_refused_ok: bool,
    pub passed: bool,
}

/// Records a deterministic 30-tick 2-player match into a [`NetReplayJournal`], verifies clean
/// replay + JSON roundtrip, proves tampered tick-18 bisection pinpoints `Some(18)`, and checks
/// the optional game-owned [`IntegrityHook`] seam.
#[must_use]
pub fn run_replay_evidence_check() -> ReplayEvidenceReport {
    let peers = vec![
        ReplayPeerBinding::new(PeerId(1), PlayerId(1), 1, ReplicatedId(1)),
        ReplayPeerBinding::new(PeerId(2), PlayerId(2), 1, ReplicatedId(2)),
    ];
    let initial = vec![
        ReplicatedState2d::from_pixels(
            ReplicatedId(1),
            [0.0, 0.0],
            [0.0, 0.0],
            100,
            0,
            Some(PlayerId(1)),
            InterestScope::SpatialPublic,
        ),
        ReplicatedState2d::from_pixels(
            ReplicatedId(2),
            [32.0, 0.0],
            [0.0, 0.0],
            100,
            0,
            Some(PlayerId(2)),
            InterestScope::SpatialPublic,
        ),
    ];

    let mut server = ReplicationServer::new(0.0, 64);
    for p in &peers {
        server.add_peer(p.peer, p.player, p.team_id, [0.0, 0.0]);
    }
    for &ent in &initial {
        server.upsert_entity(ent);
    }

    let mut journal = NetReplayJournal::new(
        ReplayJournalHeader {
            protocol_version: 1,
            schema_hash: 0x5C4E_AA01,
            content_hash: 0xC077_0001,
            seed: 0x2026_1211,
            impairment_profile: NetProfile::WifiJitter,
            max_frames: 1024,
        },
        peers,
        initial,
    );

    for tick in 1..=30u64 {
        server.tick = tick;
        let i1 = MoveInput2d {
            tick,
            axis_x: if tick <= 20 { 127 } else { 0 },
            axis_y: 0,
            actions: 0,
        };
        let i2 = MoveInput2d {
            tick,
            axis_x: if tick % 2 == 0 { -64 } else { 64 },
            axis_y: 32,
            actions: 0,
        };
        let _ = server.apply_client_input(PeerId(1), ReplicatedId(1), i1);
        let _ = server.apply_client_input(PeerId(2), ReplicatedId(2), i2);
        let states: Vec<ReplicatedState2d> = server
            .entity_ids()
            .filter_map(|id| server.entity(id).copied())
            .collect();
        let csum = state_checksum(tick, &states);
        journal.record_frame(
            tick,
            vec![
                (PeerId(1), ReplicatedId(1), i1),
                (PeerId(2), ReplicatedId(2), i2),
            ],
            csum,
            TickNetTelemetry {
                bytes_in: 36,
                bytes_out: 68,
                reconciliations: 0,
                anomalies: 0,
                median_rtt_ms: 48,
            },
        );
    }

    let bundle_json = journal.to_json_string().unwrap_or_default();
    let roundtrip = NetReplayJournal::from_json_str(&bundle_json);
    let clean_res =
        roundtrip
            .as_ref()
            .map(verify_and_bisect_replay)
            .unwrap_or(ReplayBisectResult {
                ticks_verified: 0,
                verified: false,
                first_divergent_tick: Some(0),
                expected_checksum: None,
                actual_checksum: None,
                culprit_inputs: Vec::new(),
                telemetry_at_divergence: None,
                total_anomalies_recorded: 0,
            });

    // Tamper tick 18 (index 17) checksum to prove exact bisection to tick 18.
    let mut tampered = journal.clone();
    if let Some(frame) = tampered.frames.get_mut(17) {
        frame.server_checksum = "0000_tampered_checksum".into();
    }
    let tampered_res = verify_and_bisect_replay(&tampered);

    // Exercise game-owned IntegrityHook seam (flag at 1 anomaly, refuse at 2 anomalies).
    let mut hook = ReplayReviewIntegrityHook::new(1, 2);
    let ev = IntegritySessionEvent::ServerAnomaly {
        anomaly: AnomalyEvent {
            player: PlayerId(9),
            tick: 18,
            code: "unowned_entity_control",
            detail: "attempted control of another player's entity".into(),
        },
    };
    let v1 = hook.on_event(&ev);
    let v2 = hook.on_event(&ev);
    let integrity_flagged_ok = matches!(v1, IntegrityVerdict::FlagForReplayReview { .. });
    let integrity_refused_ok = matches!(v2, IntegrityVerdict::RefuseSession { .. });

    let bundle_digest = journal.canonical_bundle_digest();
    let bundle_json_bytes = u32::try_from(bundle_json.len()).unwrap_or(u32::MAX);
    let clean_replay_verified = clean_res.verified && clean_res.ticks_verified == 30;
    let passed = clean_replay_verified
        && tampered_res.first_divergent_tick == Some(18)
        && integrity_flagged_ok
        && integrity_refused_ok;

    ReplayEvidenceReport {
        recorded_ticks: 30,
        clean_replay_verified,
        tampered_first_divergent_tick: tampered_res.first_divergent_tick,
        bundle_json_bytes,
        bundle_digest,
        integrity_flagged_ok,
        integrity_refused_ok,
        passed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roster_journal() -> NetReplayJournal {
        let header = ReplayJournalHeader {
            protocol_version: 1,
            schema_hash: 7,
            content_hash: 8,
            seed: 9,
            impairment_profile: NetProfile::Lan,
            max_frames: 4,
        };
        let mut journal = NetReplayJournal::new(header, Vec::new(), Vec::new());
        let avatar = ReplicatedState2d::from_pixels(
            ReplicatedId(2),
            [24.0, 0.0],
            [0.0, 0.0],
            100,
            0,
            Some(PlayerId(2)),
            InterestScope::SpatialPublic,
        );
        let join = ReplayJoin {
            binding: ReplayPeerBinding::new(PeerId(2), PlayerId(2), 1, ReplicatedId(2)),
            avatar,
        };
        let input = MoveInput2d {
            tick: 3,
            axis_x: 64,
            axis_y: 0,
            actions: 0,
        };
        journal.record_frame_with_roster(
            3,
            vec![join],
            vec![(PeerId(2), ReplicatedId(2), input)],
            vec![ReplayLeave {
                peer: PeerId(2),
                entity: ReplicatedId(2),
            }],
            "c".into(),
            TickNetTelemetry::default(),
        );
        journal
    }

    /// The serialized bytes are fixed-width data only, so this golden holds on 64-bit native and
    /// wasm32 alike (CI runs this crate's library tests on wasm32-wasip1).
    #[test]
    fn roster_journal_json_is_golden_and_digest_is_width_clean() {
        let journal = roster_journal();
        let json = journal.to_json_string().unwrap();
        assert_eq!(json, GOLDEN_ROSTER_JSON);
        assert_eq!(NetReplayJournal::from_json_str(&json).unwrap(), journal);
        assert_eq!(journal.canonical_bundle_digest(), GOLDEN_ROSTER_DIGEST);
    }

    #[test]
    fn version_one_bundles_without_roster_changes_still_load() {
        let mut json = roster_journal().to_json_string().unwrap();
        json = json.replacen("\"format_version\":2", "\"format_version\":1", 1);
        let start = json.find(",\"joins\"").unwrap();
        let end = json.find(",\"leaves\"").unwrap();
        let leaves_end = json[end..].find("}]").unwrap() + end + 2;
        json.replace_range(start..leaves_end, "");
        let journal = NetReplayJournal::from_json_str(&json).unwrap();
        assert_eq!(journal.format_version, 1);
        assert!(journal.frames[0].joins.is_empty() && journal.frames[0].leaves.is_empty());
        let newer = json.replacen("\"format_version\":1", "\"format_version\":3", 1);
        assert!(NetReplayJournal::from_json_str(&newer).is_err());
    }

    const GOLDEN_ROSTER_JSON: &str = r#"{"format_version":2,"protocol_version":1,"schema_hash":7,"content_hash":8,"seed":9,"impairment_profile":"lan","max_frames":4,"peers":[],"initial_entities":[],"frames":[{"tick":3,"inputs":[[2,2,{"tick":3,"axis_x":64,"axis_y":0,"actions":0}]],"server_checksum":"c","telemetry":{"bytes_in":0,"bytes_out":0,"reconciliations":0,"anomalies":0,"median_rtt_ms":0},"joins":[{"binding":{"peer":2,"player":2,"team_id":1,"controlled_entity":2,"last_input_tick":0,"action_cooldown_until_tick":0},"avatar":{"id":2,"pos_x_q64":1536,"pos_y_q64":0,"vel_x_q16":0,"vel_y_q16":0,"health":100,"flags":0,"owner":2,"scope":{"kind":"spatial_public"}}}],"leaves":[{"peer":2,"entity":2}]}]}"#;
    const GOLDEN_ROSTER_DIGEST: &str =
        "ba47d3ce1d883c1897de1c8d949ec1271660e3e6b6842c458adaab1c9063f11f";

    #[test]
    fn replay_evidence_roundtrip_bisects_tampered_tick_and_is_width_clean() {
        let a = run_replay_evidence_check();
        let b = run_replay_evidence_check();
        eprintln!(
            "Replay evidence: ticks={}, verified={}, tampered_tick={:?}, json={} B, digest={}",
            a.recorded_ticks,
            a.clean_replay_verified,
            a.tampered_first_divergent_tick,
            a.bundle_json_bytes,
            &a.bundle_digest[..16]
        );
        assert!(a.passed, "replay evidence failed: {a:?}");
        assert_eq!(a.bundle_digest, b.bundle_digest);
        assert_eq!(a.tampered_first_divergent_tick, Some(18));
    }

    #[test]
    fn noop_integrity_hook_never_refuses_and_oversized_challenge_fails_closed() {
        let mut noop = NoOpIntegrityHook;
        let start = IntegritySessionEvent::SessionStarted {
            player: PlayerId(1),
            peer: PeerId(1),
        };
        assert_eq!(noop.on_event(&start), IntegrityVerdict::Allow);

        let mut policy = ReplayReviewIntegrityHook::new(2, 4);
        let big = IntegritySessionEvent::OpaqueChallengeResponse {
            player: PlayerId(1),
            payload: vec![0xAA; MAX_INTEGRITY_PAYLOAD_BYTES + 1],
        };
        assert!(matches!(
            policy.on_event(&big),
            IntegrityVerdict::RefuseSession { .. }
        ));
    }
}
