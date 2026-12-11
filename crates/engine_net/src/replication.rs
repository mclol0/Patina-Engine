//! Authoritative ECS replication, spatial & ownership interest filtering (security boundary),
//! acknowledged-baseline delta bitpacked snapshots, server input sanity budgets, and deterministic
//! client prediction reconciliation (`#![forbid(unsafe_code)]`, pointer-width clean).
#![forbid(unsafe_code)]

use crate::bitstream::{BitReader, BitWriter};
use crate::traits::{MAX_DATAGRAM_BYTES, NetError, PeerId, PlayerId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Hard policy cap on entities packed into a single delta snapshot datagram.
pub const MAX_ENTITIES_PER_SNAPSHOT: u32 = 256;
/// Hard policy cap on acknowledged-baseline snapshots retained per peer.
pub const MAX_BASELINE_HISTORY: usize = 32;
/// Hard policy cap on unacknowledged client inputs buffered for prediction replay.
pub const MAX_PENDING_INPUTS: usize = 64;

/// Stable fixed-width network entity identifier (never derived from memory addresses or ECS slots).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct ReplicatedId(pub u32);

/// Interest visibility policy enforced strictly on the server BEFORE serialization.
///
/// Hidden entities are absent from the wire packet, never merely hidden client-side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InterestScope {
    /// Visible to all clients inside their configured spatial view radius (or whole level when radius == 0).
    #[default]
    SpatialPublic,
    /// Replicated ONLY to the owning player (e.g., private hand/inventory/quests).
    OwnerOnly { owner: PlayerId },
    /// Replicated ONLY to members of `team_id` inside spatial view radius.
    TeamOnly { team_id: u16 },
    /// Always replicated to every connected client regardless of distance (e.g., match objective).
    Global,
}

/// Authoritative 2D entity state replicated with bitpacked quantization and delta encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicatedState2d {
    pub id: ReplicatedId,
    /// Quantized fixed-point position (`1/64 px` units, signed `i32` => `±33M px` deterministic across widths).
    pub pos_x_q64: i32,
    pub pos_y_q64: i32,
    /// Quantized velocity (`1/16 px/tick` units).
    pub vel_x_q16: i16,
    pub vel_y_q16: i16,
    /// Bounded gameplay health (`0..=1000`).
    pub health: u16,
    /// Game-defined bitflags (grounded, crouched, shielded, etc.).
    pub flags: u16,
    /// Optional owning player for client prediction reconciliation.
    pub owner: Option<PlayerId>,
    /// Server-enforced visibility scope.
    pub scope: InterestScope,
}

impl ReplicatedState2d {
    #[must_use]
    pub fn from_pixels(
        id: ReplicatedId,
        pos: [f32; 2],
        vel: [f32; 2],
        health: u16,
        flags: u16,
        owner: Option<PlayerId>,
        scope: InterestScope,
    ) -> Self {
        Self {
            id,
            pos_x_q64: (f64::from(pos[0]) * 64.0)
                .round()
                .clamp(-2_000_000.0, 2_000_000.0) as i32,
            pos_y_q64: (f64::from(pos[1]) * 64.0)
                .round()
                .clamp(-2_000_000.0, 2_000_000.0) as i32,
            vel_x_q16: (f64::from(vel[0]) * 16.0)
                .round()
                .clamp(-32_000.0, 32_000.0) as i16,
            vel_y_q16: (f64::from(vel[1]) * 16.0)
                .round()
                .clamp(-32_000.0, 32_000.0) as i16,
            health: health.min(1000),
            flags,
            owner,
            scope,
        }
    }

    #[must_use]
    pub fn pos_px(&self) -> [f32; 2] {
        [self.pos_x_q64 as f32 / 64.0, self.pos_y_q64 as f32 / 64.0]
    }
}

/// Wire snapshot delta payload sent from server to one entitled client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotDelta {
    pub tick: u64,
    /// `0` means full baseline snapshot; non-zero means delta against acknowledged `baseline_tick`.
    pub baseline_tick: u64,
    /// Last client input tick processed by the server for this peer (used for prediction reconciliation).
    pub last_processed_input_tick: u64,
    /// Spawned or changed entities entitled to this client.
    pub upserts: Vec<ReplicatedState2d>,
    /// Entity IDs that despawned or left this client's interest boundary since `baseline_tick`.
    pub removes: Vec<ReplicatedId>,
}

const POS_MIN_Q64: i32 = -131_072; // -2048.0 px * 64
const POS_MAX_Q64: i32 = 131_072; // +2048.0 px * 64
const POS_SPAN_Q64: u32 = (POS_MAX_Q64 - POS_MIN_Q64) as u32;
const VEL_MIN_Q16: i32 = -4096; // -256.0 px/tick * 16
const VEL_MAX_Q16: i32 = 4096;
const VEL_SPAN_Q16: u32 = (VEL_MAX_Q16 - VEL_MIN_Q16) as u32;

impl SnapshotDelta {
    /// Encodes a bounded bitpacked delta snapshot within `MAX_DATAGRAM_BYTES`.
    pub fn encode(&self) -> Result<Vec<u8>, NetError> {
        let mut w = BitWriter::with_max_bytes(MAX_DATAGRAM_BYTES);
        w.write_u64(self.tick)?;
        w.write_u64(self.baseline_tick)?;
        w.write_u64(self.last_processed_input_tick)?;
        let up_count = u32::try_from(self.upserts.len()).map_err(|_| NetError::Malformed {
            reason: "upsert count overflow".into(),
        })?;
        let rm_count = u32::try_from(self.removes.len()).map_err(|_| NetError::Malformed {
            reason: "remove count overflow".into(),
        })?;
        w.write_ranged_u32(up_count, 0, MAX_ENTITIES_PER_SNAPSHOT)?;
        w.write_ranged_u32(rm_count, 0, MAX_ENTITIES_PER_SNAPSHOT)?;
        for st in &self.upserts {
            w.write_u32(st.id.0)?;
            let px = (st.pos_x_q64.clamp(POS_MIN_Q64, POS_MAX_Q64) - POS_MIN_Q64) as u32;
            let py = (st.pos_y_q64.clamp(POS_MIN_Q64, POS_MAX_Q64) - POS_MIN_Q64) as u32;
            let vx = (i32::from(st.vel_x_q16).clamp(VEL_MIN_Q16, VEL_MAX_Q16) - VEL_MIN_Q16) as u32;
            let vy = (i32::from(st.vel_y_q16).clamp(VEL_MIN_Q16, VEL_MAX_Q16) - VEL_MIN_Q16) as u32;
            w.write_ranged_u32(px, 0, POS_SPAN_Q64)?;
            w.write_ranged_u32(py, 0, POS_SPAN_Q64)?;
            w.write_ranged_u32(vx, 0, VEL_SPAN_Q16)?;
            w.write_ranged_u32(vy, 0, VEL_SPAN_Q16)?;
            w.write_ranged_u32(u32::from(st.health.min(1000)), 0, 1000)?;
            w.write_u16(st.flags)?;
            w.write_bool(st.owner.is_some())?;
            if let Some(owner) = st.owner {
                w.write_u64(owner.0)?;
            }
        }
        for rm in &self.removes {
            w.write_u32(rm.0)?;
        }
        Ok(w.finish())
    }

    /// Decodes a bounded bitpacked delta snapshot with strict caps and zero panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, NetError> {
        if bytes.len() > MAX_DATAGRAM_BYTES {
            return Err(NetError::Malformed {
                reason: "snapshot exceeds MAX_DATAGRAM_BYTES".into(),
            });
        }
        let mut r = BitReader::new(bytes);
        let tick = r.read_u64()?;
        let baseline_tick = r.read_u64()?;
        let last_processed_input_tick = r.read_u64()?;
        let up_count = r.read_ranged_u32(0, MAX_ENTITIES_PER_SNAPSHOT)? as usize;
        let rm_count = r.read_ranged_u32(0, MAX_ENTITIES_PER_SNAPSHOT)? as usize;

        let mut upserts = Vec::with_capacity(up_count.min(64));
        for _ in 0..up_count {
            let id = ReplicatedId(r.read_u32()?);
            let px = r.read_ranged_u32(0, POS_SPAN_Q64)? as i32 + POS_MIN_Q64;
            let py = r.read_ranged_u32(0, POS_SPAN_Q64)? as i32 + POS_MIN_Q64;
            let vx = (r.read_ranged_u32(0, VEL_SPAN_Q16)? as i32 + VEL_MIN_Q16) as i16;
            let vy = (r.read_ranged_u32(0, VEL_SPAN_Q16)? as i32 + VEL_MIN_Q16) as i16;
            let health = r.read_ranged_u32(0, 1000)? as u16;
            let flags = r.read_u16()?;
            let owner = if r.read_bool()? {
                Some(PlayerId(r.read_u64()?))
            } else {
                None
            };
            upserts.push(ReplicatedState2d {
                id,
                pos_x_q64: px,
                pos_y_q64: py,
                vel_x_q16: vx,
                vel_y_q16: vy,
                health,
                flags,
                owner,
                scope: InterestScope::SpatialPublic,
            });
        }
        let mut removes = Vec::with_capacity(rm_count.min(64));
        for _ in 0..rm_count {
            removes.push(ReplicatedId(r.read_u32()?));
        }
        r.finish_exact()?;
        Ok(Self {
            tick,
            baseline_tick,
            last_processed_input_tick,
            upserts,
            removes,
        })
    }
}

/// Client intention input frame (clients send inputs, NEVER positions or damage!).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveInput2d {
    pub tick: u64,
    /// Quantized movement axis `[-127..=127]` (`127 == 1.0`).
    pub axis_x: i8,
    pub axis_y: i8,
    /// Action button bitmask (jump, dash, interact, etc.).
    pub actions: u8,
}

impl MoveInput2d {
    pub fn encode(&self) -> Result<Vec<u8>, NetError> {
        let mut w = BitWriter::with_max_bytes(32);
        w.write_u64(self.tick)?;
        w.write_u8(self.axis_x as u8)?;
        w.write_u8(self.axis_y as u8)?;
        w.write_u8(self.actions)?;
        Ok(w.finish())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, NetError> {
        if bytes.len() > 32 {
            return Err(NetError::Malformed {
                reason: "input payload exceeds 32 bytes".into(),
            });
        }
        let mut r = BitReader::new(bytes);
        let tick = r.read_u64()?;
        let axis_x = r.read_u8()? as i8;
        let axis_y = r.read_u8()? as i8;
        let actions = r.read_u8()?;
        r.finish_exact()?;
        Ok(Self {
            tick,
            axis_x,
            axis_y,
            actions,
        })
    }
}

/// Structured server-side anti-cheat / anomaly detection event (bounded & off hot path).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnomalyEvent {
    pub player: PlayerId,
    pub tick: u64,
    pub code: &'static str,
    pub detail: String,
}

/// Deterministic fixed-step 2D character movement integrator shared verbatim by server authority
/// AND client prediction reconciliation (`1/64 px` integer fixed-point -> zero platform drift!).
#[must_use]
pub fn integrate_step_q64(
    pos_q64: [i32; 2],
    input: MoveInput2d,
    max_speed_q64_per_tick: i32,
) -> ([i32; 2], [i16; 2]) {
    let ax = i32::from(input.axis_x.clamp(-127, 127));
    let ay = i32::from(input.axis_y.clamp(-127, 127));
    // Fixed-point step: (axis / 127) * max_speed_q64_per_tick
    let dx = (ax * max_speed_q64_per_tick) / 127;
    let dy = (ay * max_speed_q64_per_tick) / 127;
    let nx = pos_q64[0]
        .saturating_add(dx)
        .clamp(POS_MIN_Q64, POS_MAX_Q64);
    let ny = pos_q64[1]
        .saturating_add(dy)
        .clamp(POS_MIN_Q64, POS_MAX_Q64);
    let vx_q16 = (dx / 4).clamp(VEL_MIN_Q16, VEL_MAX_Q16) as i16;
    let vy_q16 = (dy / 4).clamp(VEL_MIN_Q16, VEL_MAX_Q16) as i16;
    ([nx, ny], [vx_q16, vy_q16])
}

/// Per-peer observer metadata tracked on the authoritative server.
#[derive(Clone, Debug)]
struct PeerReplicaState {
    player: PlayerId,
    team_id: u16,
    observer_pos_q64: [i32; 2],
    last_acked_tick: u64,
    last_processed_input_tick: u64,
    action_cooldown_until_tick: u64,
    /// Bounded history of snapshots sent to this peer (`tick -> entity map`).
    sent_baselines: VecDeque<(u64, BTreeMap<ReplicatedId, ReplicatedState2d>)>,
}

/// One peer's simulation-relevant state in a checkpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PeerCheckpoint {
    pub peer: PeerId,
    pub player: PlayerId,
    pub team_id: u16,
    pub observer_pos_q64: [i32; 2],
    pub last_processed_input_tick: u64,
    pub action_cooldown_until_tick: u64,
}

/// Server-authoritative replication & interest-management engine.
pub struct ReplicationServer {
    pub view_radius_px: f32,
    pub max_visible_entities: usize,
    pub max_speed_q64_per_tick: i32,
    pub min_action_interval_ticks: u64,
    pub tick: u64,
    entities: BTreeMap<ReplicatedId, ReplicatedState2d>,
    peers: BTreeMap<PeerId, PeerReplicaState>,
    /// The most recent anomalies, oldest first, at most [`MAX_RECENT_ANOMALIES`]. Older ones are
    /// evicted, never refused: [`Self::anomalies_total`] counts every anomaly.
    pub anomalies: VecDeque<AnomalyEvent>,
    /// Every anomaly recorded since this server was created.
    pub anomalies_total: u64,
}

/// How many recent anomalies [`ReplicationServer::anomalies`] keeps for inspection.
pub const MAX_RECENT_ANOMALIES: usize = 256;

/// Takes the two fields, not the server, so a caller can hold a peer's state meanwhile.
fn record_anomaly(recent: &mut VecDeque<AnomalyEvent>, total: &mut u64, event: AnomalyEvent) {
    if recent.len() >= MAX_RECENT_ANOMALIES {
        recent.pop_front();
    }
    recent.push_back(event);
    *total = total.saturating_add(1);
}

impl ReplicationServer {
    #[must_use]
    pub fn new(view_radius_px: f32, max_visible_entities: usize) -> Self {
        Self {
            view_radius_px: view_radius_px.max(0.0),
            max_visible_entities: max_visible_entities.clamp(1, MAX_ENTITIES_PER_SNAPSHOT as usize),
            max_speed_q64_per_tick: 192, // 3.0 px/tick (180 px/s @ 60 Hz)
            min_action_interval_ticks: 6,
            tick: 0,
            entities: BTreeMap::new(),
            peers: BTreeMap::new(),
            anomalies: VecDeque::new(),
            anomalies_total: 0,
        }
    }

    /// The anomalies recorded after the total was `total_before`, oldest first. Only the most
    /// recent [`MAX_RECENT_ANOMALIES`] are kept, so call this at least that often.
    pub fn anomalies_since(&self, total_before: u64) -> impl Iterator<Item = &AnomalyEvent> {
        let new = self.anomalies_total.saturating_sub(total_before);
        let new = usize::try_from(new)
            .unwrap_or(usize::MAX)
            .min(self.anomalies.len());
        self.anomalies.iter().skip(self.anomalies.len() - new)
    }

    pub fn add_peer(&mut self, peer: PeerId, player: PlayerId, team_id: u16, pos_px: [f32; 2]) {
        self.peers.insert(
            peer,
            PeerReplicaState {
                player,
                team_id,
                observer_pos_q64: [
                    (f64::from(pos_px[0]) * 64.0).round() as i32,
                    (f64::from(pos_px[1]) * 64.0).round() as i32,
                ],
                last_acked_tick: 0,
                last_processed_input_tick: 0,
                action_cooldown_until_tick: 0,
                sent_baselines: VecDeque::new(),
            },
        );
    }

    /// Forget a peer and its sent baselines. Returns whether it was registered.
    pub fn remove_peer(&mut self, peer: PeerId) -> bool {
        self.peers.remove(&peer).is_some()
    }

    #[must_use]
    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }

    /// Input-validation counters `(last_processed_input_tick, action_cooldown_until_tick)`.
    pub(crate) fn peer_input_counters(&self, peer: PeerId) -> Option<(u64, u64)> {
        self.peers
            .get(&peer)
            .map(|p| (p.last_processed_input_tick, p.action_cooldown_until_tick))
    }

    pub(crate) fn set_peer_input_counters(&mut self, peer: PeerId, last: u64, cooldown: u64) {
        if let Some(p) = self.peers.get_mut(&peer) {
            p.last_processed_input_tick = last;
            p.action_cooldown_until_tick = cooldown;
        }
    }

    /// Every peer's simulation-relevant state, in peer order, for a checkpoint. Sent snapshot
    /// baselines are left out: they shape what is sent, never the simulation.
    pub(crate) fn peer_checkpoints(&self) -> Vec<PeerCheckpoint> {
        self.peers
            .iter()
            .map(|(&peer, p)| PeerCheckpoint {
                peer,
                player: p.player,
                team_id: p.team_id,
                observer_pos_q64: p.observer_pos_q64,
                last_processed_input_tick: p.last_processed_input_tick,
                action_cooldown_until_tick: p.action_cooldown_until_tick,
            })
            .collect()
    }

    /// Replace every peer and entity with a checkpoint's.
    pub(crate) fn restore_checkpoint(
        &mut self,
        peers: &[PeerCheckpoint],
        entities: &[ReplicatedState2d],
    ) {
        self.peers.clear();
        for p in peers {
            self.peers.insert(
                p.peer,
                PeerReplicaState {
                    player: p.player,
                    team_id: p.team_id,
                    observer_pos_q64: p.observer_pos_q64,
                    last_acked_tick: 0,
                    last_processed_input_tick: p.last_processed_input_tick,
                    action_cooldown_until_tick: p.action_cooldown_until_tick,
                    sent_baselines: VecDeque::new(),
                },
            );
        }
        self.entities = entities.iter().map(|e| (e.id, *e)).collect();
    }

    pub fn upsert_entity(&mut self, state: ReplicatedState2d) {
        self.entities.insert(state.id, state);
    }

    pub fn despawn_entity(&mut self, id: ReplicatedId) {
        self.entities.remove(&id);
    }

    #[must_use]
    pub fn entity(&self, id: ReplicatedId) -> Option<&ReplicatedState2d> {
        self.entities.get(&id)
    }

    pub fn entity_mut(&mut self, id: ReplicatedId) -> Option<&mut ReplicatedState2d> {
        self.entities.get_mut(&id)
    }

    /// Iterates over all replicated entity IDs currently tracked by this server.
    pub fn entity_ids(&self) -> impl Iterator<Item = ReplicatedId> + '_ {
        self.entities.keys().copied()
    }

    /// Returns the largest acknowledged-baseline history queue length across all peers.
    #[must_use]
    pub fn max_baseline_history_observed(&self) -> usize {
        self.peers
            .values()
            .map(|p| p.sent_baselines.len())
            .max()
            .unwrap_or(0)
    }

    pub fn ack_snapshot(&mut self, peer: PeerId, acked_tick: u64) {
        if let Some(p) = self.peers.get_mut(&peer)
            && acked_tick > p.last_acked_tick
        {
            p.last_acked_tick = acked_tick;
            while p.sent_baselines.len() > 1
                && p.sent_baselines
                    .front()
                    .is_some_and(|(t, _)| *t < acked_tick)
            {
                p.sent_baselines.pop_front();
            }
        }
    }

    /// Validates a client input frame against server sanity budgets and integrates the player's
    /// owned entity deterministically. Impossible axis/action floods emit [`AnomalyEvent`]s.
    pub fn apply_client_input(
        &mut self,
        peer: PeerId,
        entity_id: ReplicatedId,
        mut input: MoveInput2d,
    ) -> Result<(), NetError> {
        let Some(peer_state) = self.peers.get_mut(&peer) else {
            return Err(NetError::Disconnected { peer });
        };
        let player = peer_state.player;
        if input.tick <= peer_state.last_processed_input_tick {
            return Ok(()); // stale or duplicate input tick ignored
        }
        // Sanity check 1: detect impossible > 1.0 diagonal/axis spoofing or illegal -128 value.
        if input.axis_x == i8::MIN || input.axis_y == i8::MIN {
            record_anomaly(
                &mut self.anomalies,
                &mut self.anomalies_total,
                AnomalyEvent {
                    player,
                    tick: input.tick,
                    code: "input_axis_out_of_bounds",
                    detail: format!("clamped illegal axis ({}, {})", input.axis_x, input.axis_y),
                },
            );
            input.axis_x = input.axis_x.clamp(-127, 127);
            input.axis_y = input.axis_y.clamp(-127, 127);
        }
        // Sanity check 2: enforce action cooldown budget on the server.
        if input.actions != 0 {
            if input.tick < peer_state.action_cooldown_until_tick {
                record_anomaly(
                    &mut self.anomalies,
                    &mut self.anomalies_total,
                    AnomalyEvent {
                        player,
                        tick: input.tick,
                        code: "action_rate_exceeded",
                        detail: "stripped client action inside server cooldown window".into(),
                    },
                );
                input.actions = 0;
            } else {
                peer_state.action_cooldown_until_tick =
                    input.tick.saturating_add(self.min_action_interval_ticks);
            }
        }
        peer_state.last_processed_input_tick = input.tick;

        // Server verifies ownership before mutating any entity!
        let Some(ent) = self.entities.get_mut(&entity_id) else {
            return Ok(());
        };
        if ent.owner != Some(player) {
            record_anomaly(
                &mut self.anomalies,
                &mut self.anomalies_total,
                AnomalyEvent {
                    player,
                    tick: input.tick,
                    code: "unowned_entity_control",
                    detail: format!("player {:?} attempted to control {:?}", player, entity_id),
                },
            );
            return Ok(());
        }
        let ([nx, ny], [vx, vy]) = integrate_step_q64(
            [ent.pos_x_q64, ent.pos_y_q64],
            input,
            self.max_speed_q64_per_tick,
        );
        ent.pos_x_q64 = nx;
        ent.pos_y_q64 = ny;
        ent.vel_x_q16 = vx;
        ent.vel_y_q16 = vy;
        peer_state.observer_pos_q64 = [nx, ny];
        Ok(())
    }

    /// Builds an interest-filtered, acknowledged-baseline delta snapshot for `peer`.
    ///
    /// Entities outside `peer`'s security/spatial interest are NEVER included in `upserts`.
    pub fn build_snapshot_for_peer(&mut self, peer: PeerId) -> Result<SnapshotDelta, NetError> {
        let Some(p) = self.peers.get(&peer) else {
            return Err(NetError::Disconnected { peer });
        };
        let player = p.player;
        let team = p.team_id;
        let obs = p.observer_pos_q64;
        let radius_q64 = if self.view_radius_px > 0.0 {
            let r = (f64::from(self.view_radius_px) * 64.0).round() as i64;
            Some(r.saturating_mul(r))
        } else {
            None
        };

        let mut candidates: Vec<(i64, ReplicatedState2d)> = Vec::new();
        for &ent in self.entities.values() {
            let allowed = match ent.scope {
                InterestScope::Global => true,
                InterestScope::OwnerOnly { owner } => owner == player,
                InterestScope::TeamOnly { team_id } => team_id == team,
                InterestScope::SpatialPublic => true,
            };
            if !allowed {
                continue;
            }
            let dx = i64::from(ent.pos_x_q64) - i64::from(obs[0]);
            let dy = i64::from(ent.pos_y_q64) - i64::from(obs[1]);
            let dist_sq = dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy));
            if let Some(max_sq) = radius_q64
                && matches!(
                    ent.scope,
                    InterestScope::SpatialPublic | InterestScope::TeamOnly { .. }
                )
                && ent.owner != Some(player)
                && dist_sq > max_sq
            {
                continue;
            }
            candidates.push((dist_sq, ent));
        }

        // Deterministic priority ordering: closest entities first, tie-broken by stable ReplicatedId.
        candidates.sort_by_key(|(dist_sq, ent)| (*dist_sq, ent.id));
        candidates.truncate(self.max_visible_entities);

        let visible_now: BTreeMap<ReplicatedId, ReplicatedState2d> = candidates
            .into_iter()
            .map(|(_, ent)| (ent.id, ent))
            .collect();

        let Some(p_mut) = self.peers.get_mut(&peer) else {
            return Err(NetError::Disconnected { peer });
        };
        let baseline = if p_mut.last_acked_tick > 0 {
            p_mut
                .sent_baselines
                .iter()
                .find(|(t, _)| *t == p_mut.last_acked_tick)
                .map(|(t, map)| (*t, map.clone()))
        } else {
            None
        };

        let (baseline_tick, upserts, removes) = if let Some((btick, base_map)) = baseline {
            let mut up = Vec::new();
            let mut rm = Vec::new();
            for (&id, &st) in &visible_now {
                if base_map.get(&id) != Some(&st) {
                    up.push(st);
                }
            }
            for &id in base_map.keys() {
                if !visible_now.contains_key(&id) {
                    rm.push(id);
                }
            }
            (btick, up, rm)
        } else {
            (0, visible_now.values().copied().collect(), Vec::new())
        };

        if p_mut.sent_baselines.len() >= MAX_BASELINE_HISTORY {
            p_mut.sent_baselines.pop_front();
        }
        p_mut.sent_baselines.push_back((self.tick, visible_now));

        Ok(SnapshotDelta {
            tick: self.tick,
            baseline_tick,
            last_processed_input_tick: p_mut.last_processed_input_tick,
            upserts,
            removes,
        })
    }
}

/// Client-side replicated world mirror with local input prediction & authoritative reconciliation.
#[derive(Clone, Debug)]
pub struct ReplicationClient {
    pub local_player: PlayerId,
    pub controlled_entity: Option<ReplicatedId>,
    pub max_speed_q64_per_tick: i32,
    pub latest_server_tick: u64,
    pub entities: BTreeMap<ReplicatedId, ReplicatedState2d>,
    pending_inputs: VecDeque<MoveInput2d>,
    pub reconciliations: u64,
    pub predicted_pos_q64: [i32; 2],
}

impl ReplicationClient {
    #[must_use]
    pub fn new(local_player: PlayerId, controlled_entity: Option<ReplicatedId>) -> Self {
        Self {
            local_player,
            controlled_entity,
            max_speed_q64_per_tick: 192,
            latest_server_tick: 0,
            entities: BTreeMap::new(),
            pending_inputs: VecDeque::new(),
            reconciliations: 0,
            predicted_pos_q64: [0, 0],
        }
    }

    /// Predicts one local movement input immediately and buffers it for server reconciliation.
    pub fn predict_local_input(&mut self, input: MoveInput2d) {
        if self.pending_inputs.len() >= MAX_PENDING_INPUTS {
            self.pending_inputs.pop_front();
        }
        self.pending_inputs.push_back(input);
        let (next, _) =
            integrate_step_q64(self.predicted_pos_q64, input, self.max_speed_q64_per_tick);
        self.predicted_pos_q64 = next;
    }

    /// Applies an authoritative server [`SnapshotDelta`] and replays any unacknowledged local inputs.
    pub fn apply_snapshot(&mut self, snap: &SnapshotDelta) {
        if snap.tick <= self.latest_server_tick {
            return;
        }
        self.latest_server_tick = snap.tick;
        if snap.baseline_tick == 0 {
            let keep: BTreeSet<ReplicatedId> = snap.upserts.iter().map(|s| s.id).collect();
            self.entities.retain(|id, _| keep.contains(id));
        }
        for rm in &snap.removes {
            self.entities.remove(rm);
        }
        for &st in &snap.upserts {
            self.entities.insert(st.id, st);
        }

        while self
            .pending_inputs
            .front()
            .is_some_and(|i| i.tick <= snap.last_processed_input_tick)
        {
            self.pending_inputs.pop_front();
        }
        if let Some(cid) = self.controlled_entity
            && let Some(auth) = self.entities.get(&cid)
        {
            let mut pos = [auth.pos_x_q64, auth.pos_y_q64];
            for &pending in &self.pending_inputs {
                let (next, _) = integrate_step_q64(pos, pending, self.max_speed_q64_per_tick);
                pos = next;
            }
            if pos != self.predicted_pos_q64 {
                self.reconciliations = self.reconciliations.saturating_add(1);
                self.predicted_pos_q64 = pos;
            }
        }
    }
}

/// Hard cap on timestamped remote snapshots retained by [`SnapshotInterpolator2d`].
pub const MAX_INTERP_BUFFER: usize = 32;

/// Deterministically interpolated remote entity pose in quantized `1/64 px` fixed-point units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterpolatedPose2d {
    pub id: ReplicatedId,
    pub pos_x_q64: i32,
    pub pos_y_q64: i32,
    /// `true` when the client ran past the newest buffered snapshot and clamped without wild extrapolation.
    pub underrun: bool,
}

impl InterpolatedPose2d {
    #[must_use]
    pub fn pos_px(&self) -> [f32; 2] {
        [self.pos_x_q64 as f32 / 64.0, self.pos_y_q64 as f32 / 64.0]
    }
}

/// Fixed-capacity deterministic remote entity snapshot interpolator (`interp_delay_ms` behind server time).
///
/// Smoothly interpolates remote entities between bracketing server snapshots using integer fixed-point
/// math (bit-identical native & WASI), clamps cleanly without unbounded extrapolation on packet stalls,
/// and counts `underruns` for Studio/MCP network diagnostics.
#[derive(Clone, Debug)]
pub struct SnapshotInterpolator2d {
    pub interp_delay_ms: u64,
    pub underruns: u64,
    frames: VecDeque<(u64, BTreeMap<ReplicatedId, ReplicatedState2d>)>,
}

impl SnapshotInterpolator2d {
    #[must_use]
    pub fn new(interp_delay_ms: u64) -> Self {
        Self {
            interp_delay_ms: interp_delay_ms.max(1),
            underruns: 0,
            frames: VecDeque::with_capacity(MAX_INTERP_BUFFER),
        }
    }

    /// Pushes one reconstructed server entity table stamped at monotonic millisecond `server_time_ms`.
    pub fn push_snapshot(
        &mut self,
        server_time_ms: u64,
        entities: &BTreeMap<ReplicatedId, ReplicatedState2d>,
    ) {
        if self
            .frames
            .back()
            .is_some_and(|(t, _)| server_time_ms <= *t)
        {
            return;
        }
        if self.frames.len() >= MAX_INTERP_BUFFER {
            self.frames.pop_front();
        }
        self.frames.push_back((server_time_ms, entities.clone()));
    }

    /// Samples entity `id` at `render_time_ms.saturating_sub(interp_delay_ms)` using integer fixed-point
    /// linear interpolation (`0..=1000` permille) between the bracketing server snapshots.
    pub fn sample(&mut self, id: ReplicatedId, render_time_ms: u64) -> Option<InterpolatedPose2d> {
        let target_ms = render_time_ms.saturating_sub(self.interp_delay_ms);
        let newest = self.frames.back()?;
        if target_ms >= newest.0 {
            let st = newest.1.get(&id)?;
            let is_underrun = target_ms > newest.0;
            if is_underrun {
                self.underruns = self.underruns.saturating_add(1);
            }
            return Some(InterpolatedPose2d {
                id,
                pos_x_q64: st.pos_x_q64,
                pos_y_q64: st.pos_y_q64,
                underrun: is_underrun,
            });
        }
        let oldest = self.frames.front()?;
        if target_ms <= oldest.0 {
            let st = oldest.1.get(&id)?;
            return Some(InterpolatedPose2d {
                id,
                pos_x_q64: st.pos_x_q64,
                pos_y_q64: st.pos_y_q64,
                underrun: false,
            });
        }

        // Locate bracketing pair `(a, b)` where `a.0 <= target_ms <= b.0`.
        for i in 0..self.frames.len().saturating_sub(1) {
            let (ta, map_a) = &self.frames[i];
            let (tb, map_b) = &self.frames[i + 1];
            if *ta <= target_ms && target_ms <= *tb {
                let sb = map_b.get(&id)?;
                let Some(sa) = map_a.get(&id) else {
                    return Some(InterpolatedPose2d {
                        id,
                        pos_x_q64: sb.pos_x_q64,
                        pos_y_q64: sb.pos_y_q64,
                        underrun: false,
                    });
                };
                let span = tb.saturating_sub(*ta).max(1);
                let elapsed = target_ms.saturating_sub(*ta);
                let dx = i64::from(sb.pos_x_q64) - i64::from(sa.pos_x_q64);
                let dy = i64::from(sb.pos_y_q64) - i64::from(sa.pos_y_q64);
                let ix = i64::from(sa.pos_x_q64)
                    + (dx.saturating_mul(i64::try_from(elapsed).unwrap_or(0)))
                        / i64::try_from(span).unwrap_or(1);
                let iy = i64::from(sa.pos_y_q64)
                    + (dy.saturating_mul(i64::try_from(elapsed).unwrap_or(0)))
                        / i64::try_from(span).unwrap_or(1);
                return Some(InterpolatedPose2d {
                    id,
                    pos_x_q64: i32::try_from(ix.clamp(i64::from(i32::MIN), i64::from(i32::MAX)))
                        .unwrap_or(sb.pos_x_q64),
                    pos_y_q64: i32::try_from(iy.clamp(i64::from(i32::MIN), i64::from(i32::MAX)))
                        .unwrap_or(sb.pos_y_q64),
                    underrun: false,
                });
            }
        }
        None
    }
}

/// Structured report from [`run_replication_check`] verifying interest security, delta savings,
/// hostile-input clamping, prediction reconciliation, and measured µs/snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicationReport {
    pub full_snapshot_bytes: u32,
    pub delta_snapshot_bytes: u32,
    pub interest_hidden_absent_from_wire: bool,
    pub hostile_anomalies_recorded: u32,
    pub prediction_matched_authority: bool,
    pub snapshot_ns_per_client: u64,
    pub passed: bool,
}

/// Deterministic end-to-end authoritative replication, interest-boundary, anti-cheat sanity, and
/// client prediction reconciliation check runnable in tests, Studio, and MCP.
///
/// # Errors
/// Returns the first snapshot, codec or input error. The check builds every message itself, so an
/// error means replication is broken, not the caller's input.
pub fn run_replication_check() -> Result<ReplicationReport, NetError> {
    use web_time::Instant;

    let mut srv = ReplicationServer::new(150.0, 64);
    let peer_a = PeerId(1);
    let peer_b = PeerId(2);
    let player_a = PlayerId(1);
    let player_b = PlayerId(2);

    srv.add_peer(peer_a, player_a, 1, [0.0, 0.0]);
    srv.add_peer(peer_b, player_b, 2, [40.0, 0.0]);

    // 1. Player A (visible to both), Player B (visible to both),
    //    Player A's OwnerOnly secret (MUST NEVER reach Peer B!),
    //    Team 1 marker (MUST NEVER reach Peer B!),
    //    Far NPC at x=500 > 150 radius (MUST NEVER reach either Peer A or B!).
    srv.upsert_entity(ReplicatedState2d::from_pixels(
        ReplicatedId(10),
        [0.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(player_a),
        InterestScope::SpatialPublic,
    ));
    srv.upsert_entity(ReplicatedState2d::from_pixels(
        ReplicatedId(20),
        [40.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        Some(player_b),
        InterestScope::SpatialPublic,
    ));
    srv.upsert_entity(ReplicatedState2d::from_pixels(
        ReplicatedId(30),
        [5.0, 0.0],
        [0.0, 0.0],
        777,
        0xBEEF,
        Some(player_a),
        InterestScope::OwnerOnly { owner: player_a },
    ));
    srv.upsert_entity(ReplicatedState2d::from_pixels(
        ReplicatedId(40),
        [10.0, 0.0],
        [0.0, 0.0],
        500,
        0,
        None,
        InterestScope::TeamOnly { team_id: 1 },
    ));
    srv.upsert_entity(ReplicatedState2d::from_pixels(
        ReplicatedId(50),
        [500.0, 0.0],
        [0.0, 0.0],
        100,
        0,
        None,
        InterestScope::SpatialPublic,
    ));

    srv.tick = 1;
    let snap_a1 = srv.build_snapshot_for_peer(peer_a)?;
    let snap_b1 = srv.build_snapshot_for_peer(peer_b)?;
    let wire_a1 = snap_a1.encode()?;
    let wire_b1 = snap_b1.encode()?;
    let dec_a1 = SnapshotDelta::decode(&wire_a1)?;
    let dec_b1 = SnapshotDelta::decode(&wire_b1)?;

    // Negative wire security check: Peer B MUST NOT receive OwnerOnly(30), TeamOnly(40), or Far(50)!
    let b_ids: BTreeSet<u32> = dec_b1.upserts.iter().map(|s| s.id.0).collect();
    let a_ids: BTreeSet<u32> = dec_a1.upserts.iter().map(|s| s.id.0).collect();
    let interest_hidden_absent_from_wire = b_ids == BTreeSet::from([10, 20])
        && a_ids == BTreeSet::from([10, 20, 30, 40])
        && !b_ids.contains(&30)
        && !b_ids.contains(&40)
        && !b_ids.contains(&50);

    // Ack tick 1, then move only Player A with client prediction + fire hostile inputs from Peer B!
    srv.ack_snapshot(peer_a, 1);
    srv.ack_snapshot(peer_b, 1);

    let mut client_a = ReplicationClient::new(player_a, Some(ReplicatedId(10)));
    client_a.apply_snapshot(&dec_a1);

    // Client A predicts 5 clean steps forward; server processes first 3 and sends delta at tick 2.
    for t in 1..=5u64 {
        let inp = MoveInput2d {
            tick: t,
            axis_x: 127,
            axis_y: 0,
            actions: 0,
        };
        client_a.predict_local_input(inp);
        if t <= 3 {
            srv.apply_client_input(peer_a, ReplicatedId(10), inp)?;
        }
    }
    // Hostile Peer B attempts unowned control of Entity 10 + illegal i8::MIN axis + rapid action spam.
    let _ = srv.apply_client_input(
        peer_b,
        ReplicatedId(10),
        MoveInput2d {
            tick: 1,
            axis_x: i8::MIN,
            axis_y: 0,
            actions: 1,
        },
    );
    let _ = srv.apply_client_input(
        peer_b,
        ReplicatedId(20),
        MoveInput2d {
            tick: 2,
            axis_x: 0,
            axis_y: 0,
            actions: 1,
        },
    );

    srv.tick = 2;
    let delta_a2 = srv.build_snapshot_for_peer(peer_a)?;
    let wire_a2 = delta_a2.encode()?;
    let dec_a2 = SnapshotDelta::decode(&wire_a2)?;
    client_a.apply_snapshot(&dec_a2);

    // Server catches up inputs 4..=5 and sends tick 3 -> client predicted pos MUST match server bit-for-bit!
    for t in 4..=5u64 {
        srv.apply_client_input(
            peer_a,
            ReplicatedId(10),
            MoveInput2d {
                tick: t,
                axis_x: 127,
                axis_y: 0,
                actions: 0,
            },
        )?;
    }
    srv.tick = 3;
    let delta_a3 = srv.build_snapshot_for_peer(peer_a)?;
    let dec_a3 = SnapshotDelta::decode(&delta_a3.encode()?)?;
    client_a.apply_snapshot(&dec_a3);
    let auth_ent = srv
        .entity(ReplicatedId(10))
        .ok_or_else(|| NetError::Rejected {
            code: "replication_check_entity_missing",
            detail: "authoritative entity 10 was not spawned".into(),
        })?;
    let prediction_matched_authority = client_a.predicted_pos_q64
        == [auth_ent.pos_x_q64, auth_ent.pos_y_q64]
        && client_a.reconciliations == 0;

    // Benchmark 500 interest-filtered delta builds + bitpack encodes + decodes.
    let iters = 500u64;
    let t0 = Instant::now();
    for i in 0..iters {
        srv.tick = 10 + i;
        let d = srv.build_snapshot_for_peer(peer_a)?;
        let w = d.encode()?;
        let dec = SnapshotDelta::decode(&w)?;
        std::hint::black_box(dec);
    }
    let snapshot_ns_per_client =
        u64::try_from(t0.elapsed().as_nanos() / u128::from(iters)).unwrap_or(u64::MAX);

    let full_snapshot_bytes = u32::try_from(wire_a1.len()).unwrap_or(0);
    let delta_snapshot_bytes = u32::try_from(wire_a2.len()).unwrap_or(0);
    let hostile_anomalies_recorded = u32::try_from(srv.anomalies_total).unwrap_or(u32::MAX);
    let passed = interest_hidden_absent_from_wire
        && delta_snapshot_bytes < full_snapshot_bytes
        && hostile_anomalies_recorded >= 3
        && prediction_matched_authority;

    Ok(ReplicationReport {
        full_snapshot_bytes,
        delta_snapshot_bytes,
        interest_hidden_absent_from_wire,
        hostile_anomalies_recorded,
        prediction_matched_authority,
        snapshot_ns_per_client,
        passed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replication_interest_security_delta_savings_and_prediction_reconciliation_pass() {
        let rep = run_replication_check().unwrap();
        assert!(rep.passed, "replication check failed: {rep:?}");
        assert!(rep.delta_snapshot_bytes < rep.full_snapshot_bytes);
        assert!(rep.interest_hidden_absent_from_wire);
        assert!(rep.prediction_matched_authority);
        assert!(rep.hostile_anomalies_recorded >= 3);
    }

    #[test]
    fn remote_snapshot_interpolator_blends_fixed_point_and_counts_underruns() {
        let mut interp = SnapshotInterpolator2d::new(100);
        let id = ReplicatedId(7);
        let mut s0 = BTreeMap::new();
        s0.insert(
            id,
            ReplicatedState2d::from_pixels(
                id,
                [0.0, 0.0],
                [0.0, 0.0],
                100,
                0,
                None,
                InterestScope::SpatialPublic,
            ),
        );
        let mut s1 = BTreeMap::new();
        s1.insert(
            id,
            ReplicatedState2d::from_pixels(
                id,
                [20.0, -10.0],
                [0.0, 0.0],
                100,
                0,
                None,
                InterestScope::SpatialPublic,
            ),
        );
        interp.push_snapshot(100, &s0);
        interp.push_snapshot(200, &s1);

        // render_time_ms = 250 with delay 100 => target_ms = 150 (exact midpoint between 100 & 200!).
        let mid = interp.sample(id, 250).expect("midpoint sample");
        assert!(!mid.underrun);
        assert_eq!(mid.pos_px(), [10.0, -5.0]);
        assert_eq!(interp.underruns, 0);

        // render_time_ms = 350 => target_ms = 250 > newest 200 => clamps cleanly & records underrun!
        let stall = interp.sample(id, 350).expect("underrun clamp");
        assert!(stall.underrun);
        assert_eq!(stall.pos_px(), [20.0, -10.0]);
        assert_eq!(interp.underruns, 1);
    }
}
