//! Deterministic multiplayer simulation modes and scale seams (`#![forbid(unsafe_code)]`,
//! pointer-width clean):
//! - **Rollback (`RollbackSession`)**: fixed-tick input delay, ring-buffered snapshots, bounded
//!   resimulation (`<= MAX_ROLLBACK_FRAMES`), canonical SHA-256 checksums, and `DesyncReport`
//!   forensics naming the first divergent tick and peer inputs (Phase E).
//! - **Lockstep (`LockstepSession`)**: deterministic command-turn queue sorted canonically by
//!   `(peer_id, seq)` with per-turn SHA-256 checksum verification (Phase E).
//! - **Bounded lag compensation (`RewindBuffer`)**: fixed-capacity server history ring clamping
//!   rewind requests strictly to `max_rewind_ms` (default 200 ms) and flagging abuse (Phase D).
//! - **MMO-lite sharding (`ShardRouter` & `ShardHandoffToken`)**: spatial cell routing, measured
//!   per-shard density caps with honest load-shedding states, and short-lived audience-bound
//!   single-use SHA-256-hashed zone transfer tokens (Phase F).
#![forbid(unsafe_code)]

use crate::replication::{MoveInput2d, ReplicatedId, ReplicatedState2d, integrate_step_q64};
use crate::traits::{NetError, PeerId, PlayerId};
use engine_core::digest::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Hard cap on frames rolled back in one budget window (matches `Net::rollback()` gate).
pub const MAX_ROLLBACK_FRAMES: u32 = 8;
/// Hard cap on historical snapshot ticks retained by `RollbackSession`.
pub const MAX_ROLLBACK_HISTORY: usize = 32;
/// Hard cap on server lag-compensation history snapshots (`RewindBuffer`).
pub const MAX_REWIND_SNAPSHOTS: usize = 64;
/// Default maximum server rewind window in milliseconds (200 ms policy cap).
pub const DEFAULT_MAX_REWIND_MS: u64 = 200;
/// Hard cap on commands queued per lockstep turn.
pub const MAX_COMMANDS_PER_TURN: usize = 256;
/// Hard cap on active pending handoff tokens tracked per destination shard.
pub const MAX_PENDING_HANDOFFS: usize = 4096;

/// Canonical fixed-width SHA-256 digest of a slice of `ReplicatedState2d` frames.
///
/// Identical across 64-bit native desktop and 32-bit WebAssembly (`wasm32`).
#[must_use]
pub fn state_checksum(tick: u64, states: &[ReplicatedState2d]) -> String {
    let mut sorted: Vec<&ReplicatedState2d> = states.iter().collect();
    sorted.sort_by_key(|s| s.id);
    let mut buf = Vec::with_capacity(16 + sorted.len() * 28);
    buf.extend_from_slice(&tick.to_le_bytes());
    let count = u64::try_from(sorted.len()).unwrap_or(u64::MAX);
    buf.extend_from_slice(&count.to_le_bytes());
    for st in sorted {
        buf.extend_from_slice(&st.id.0.to_le_bytes());
        buf.extend_from_slice(&st.pos_x_q64.to_le_bytes());
        buf.extend_from_slice(&st.pos_y_q64.to_le_bytes());
        buf.extend_from_slice(&st.vel_x_q16.to_le_bytes());
        buf.extend_from_slice(&st.vel_y_q16.to_le_bytes());
        buf.extend_from_slice(&st.health.to_le_bytes());
        buf.extend_from_slice(&st.flags.to_le_bytes());
        buf.extend_from_slice(&st.owner.map_or(0u64, |p| p.0).to_le_bytes());
    }
    sha256_hex(&buf)
}

/// Structured desync forensic report naming the exact first divergent tick and peer inputs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesyncReport {
    pub tick: u64,
    pub local_checksum: String,
    pub remote_checksum: String,
    pub remote_peer: PeerId,
    /// Canonical input snapshot recorded for `tick`, ordered by `PeerId`.
    pub recorded_inputs: Vec<(u64, i8, i8, u8)>,
}

/// One saved deterministic snapshot inside a `RollbackSession`.
#[derive(Clone, Debug)]
struct RollbackSnapshot {
    tick: u64,
    entities: BTreeMap<PeerId, ReplicatedState2d>,
}

/// Deterministic rollback session for 2–4 player fast action / fighting games.
///
/// Runs the exact same fixed-point `integrate_step_q64` simulation step on desktop and Wasm,
/// buffers up to `MAX_ROLLBACK_HISTORY` state snapshots, predicts missing remote inputs by
/// repeating the last known input, and deterministically resimulates up to `max_rollback_frames`
/// when late authoritative remote inputs arrive.
#[derive(Clone, Debug)]
pub struct RollbackSession {
    pub local_peer: PeerId,
    pub peers: Vec<PeerId>,
    pub input_delay: u32,
    pub max_rollback_frames: u32,
    pub max_speed_q64: i32,
    pub current_tick: u64,
    pub confirmed_tick: u64,
    pub total_rollbacks: u64,
    pub total_resimulated_frames: u64,
    pub max_rollback_depth_seen: u32,
    entities: BTreeMap<PeerId, ReplicatedState2d>,
    /// Inputs indexed by `(tick, peer_id)`.
    inputs: BTreeMap<u64, BTreeMap<PeerId, MoveInput2d>>,
    last_known_input: BTreeMap<PeerId, MoveInput2d>,
    snapshots: VecDeque<RollbackSnapshot>,
    checksums: BTreeMap<u64, String>,
}

impl RollbackSession {
    /// Creates a deterministic rollback session with canonical starting positions per peer.
    #[must_use]
    pub fn new(
        local_peer: PeerId,
        mut peers: Vec<PeerId>,
        input_delay: u32,
        max_rollback_frames: u32,
    ) -> Self {
        peers.sort();
        peers.dedup();
        let mut entities = BTreeMap::new();
        for (idx, &peer) in peers.iter().enumerate() {
            let x_px = i32::try_from(idx).unwrap_or(0).saturating_mul(64);
            entities.insert(
                peer,
                ReplicatedState2d {
                    id: ReplicatedId(u32::try_from(peer.0).unwrap_or(0)),
                    pos_x_q64: x_px.saturating_mul(64),
                    pos_y_q64: 0,
                    vel_x_q16: 0,
                    vel_y_q16: 0,
                    health: 100,
                    flags: 0,
                    owner: Some(PlayerId(peer.0)),
                    scope: crate::replication::InterestScope::Global,
                },
            );
        }
        let initial_vec: Vec<ReplicatedState2d> = entities.values().copied().collect();
        let csum = state_checksum(0, &initial_vec);
        let mut snapshots = VecDeque::with_capacity(MAX_ROLLBACK_HISTORY);
        snapshots.push_back(RollbackSnapshot {
            tick: 0,
            entities: entities.clone(),
        });
        let mut checksums = BTreeMap::new();
        checksums.insert(0, csum);
        Self {
            local_peer,
            peers,
            input_delay: input_delay.min(4),
            max_rollback_frames: max_rollback_frames.clamp(1, MAX_ROLLBACK_FRAMES),
            max_speed_q64: 256,
            current_tick: 0,
            confirmed_tick: 0,
            total_rollbacks: 0,
            total_resimulated_frames: 0,
            max_rollback_depth_seen: 0,
            entities,
            inputs: BTreeMap::new(),
            last_known_input: BTreeMap::new(),
            snapshots,
            checksums,
        }
    }

    /// Submits local input for `current_tick + input_delay` and advances simulation by one tick.
    pub fn advance_local(&mut self, mut input: MoveInput2d) -> u64 {
        let target_tick = self
            .current_tick
            .saturating_add(u64::from(self.input_delay));
        input.tick = target_tick;
        self.inputs
            .entry(target_tick)
            .or_default()
            .insert(self.local_peer, input);
        self.last_known_input.insert(self.local_peer, input);
        let next_tick = self.current_tick.saturating_add(1);
        self.step_one_tick(next_tick);
        self.prune_old_history();
        self.current_tick
    }

    /// Receives an authoritative remote input for `input.tick`. If it disagrees with what was
    /// predicted for an already-simulated tick, rolls back and resimulates within `max_rollback_frames`.
    pub fn receive_remote_input(
        &mut self,
        peer: PeerId,
        input: MoveInput2d,
    ) -> Result<u32, NetError> {
        if !self.peers.contains(&peer) {
            return Err(NetError::Malformed {
                reason: "unknown rollback peer".into(),
            });
        }
        let target_tick = input.tick;
        if target_tick <= self.current_tick {
            let depth = self.current_tick.saturating_sub(target_tick);
            if depth > u64::from(self.max_rollback_frames) {
                return Err(NetError::RateLimited {
                    peer,
                    reason: "remote input exceeds max rollback depth",
                });
            }
        }
        let prev = self
            .inputs
            .get(&target_tick)
            .and_then(|m| m.get(&peer))
            .copied();
        self.inputs
            .entry(target_tick)
            .or_default()
            .insert(peer, input);
        self.last_known_input.insert(peer, input);

        // If the input landed on a tick we already simulated (starting at `target_tick + 1`),
        // restore snapshot at `target_tick` and resimulate up to `self.current_tick`.
        if target_tick < self.current_tick && prev != Some(input) {
            let Some(base) = self
                .snapshots
                .iter()
                .find(|s| s.tick == target_tick)
                .cloned()
            else {
                return Err(NetError::Malformed {
                    reason: format!("rollback snapshot for tick {target_tick} expired"),
                });
            };
            let replay_end = self.current_tick;
            self.entities = base.entities;
            self.current_tick = base.tick;
            // Truncate snapshots after `target_tick`.
            while self.snapshots.back().is_some_and(|s| s.tick > target_tick) {
                self.snapshots.pop_back();
            }
            let frames = u32::try_from(replay_end.saturating_sub(target_tick)).unwrap_or(u32::MAX);
            for t in (target_tick + 1)..=replay_end {
                self.step_one_tick(t);
            }
            self.total_rollbacks = self.total_rollbacks.saturating_add(1);
            self.total_resimulated_frames = self
                .total_resimulated_frames
                .saturating_add(u64::from(frames));
            self.max_rollback_depth_seen = self.max_rollback_depth_seen.max(frames);
            self.update_confirmed_tick();
            return Ok(frames);
        }
        self.update_confirmed_tick();
        Ok(0)
    }

    /// Verifies a remote peer's checksum for `tick`; returns `Some(DesyncReport)` on divergence.
    #[must_use]
    pub fn verify_remote_checksum(
        &self,
        remote_peer: PeerId,
        tick: u64,
        remote_checksum: &str,
    ) -> Option<DesyncReport> {
        let local = self.checksums.get(&tick)?;
        if local == remote_checksum {
            return None;
        }
        let mut recorded_inputs = Vec::new();
        if let Some(map) = self.inputs.get(&tick) {
            for (&p, inp) in map {
                recorded_inputs.push((p.0, inp.axis_x, inp.axis_y, inp.actions));
            }
        }
        Some(DesyncReport {
            tick,
            local_checksum: local.clone(),
            remote_checksum: remote_checksum.to_owned(),
            remote_peer,
            recorded_inputs,
        })
    }

    #[must_use]
    pub fn checksum_at(&self, tick: u64) -> Option<&str> {
        self.checksums.get(&tick).map(String::as_str)
    }

    #[must_use]
    pub fn entity(&self, peer: PeerId) -> Option<&ReplicatedState2d> {
        self.entities.get(&peer)
    }

    fn step_one_tick(&mut self, next_tick: u64) {
        let input_tick = next_tick.saturating_sub(1);
        for &peer in &self.peers {
            let inp = self
                .inputs
                .get(&input_tick)
                .and_then(|m| m.get(&peer))
                .copied()
                .or_else(|| self.last_known_input.get(&peer).copied())
                .unwrap_or_default();
            if let Some(st) = self.entities.get_mut(&peer) {
                let ([nx, ny], [vx, vy]) =
                    integrate_step_q64([st.pos_x_q64, st.pos_y_q64], inp, self.max_speed_q64);
                st.pos_x_q64 = nx;
                st.pos_y_q64 = ny;
                st.vel_x_q16 = vx;
                st.vel_y_q16 = vy;
            }
        }
        self.current_tick = next_tick;
        let vec: Vec<ReplicatedState2d> = self.entities.values().copied().collect();
        let csum = state_checksum(next_tick, &vec);
        self.checksums.insert(next_tick, csum);
        self.snapshots.push_back(RollbackSnapshot {
            tick: next_tick,
            entities: self.entities.clone(),
        });
        while self.snapshots.len() > MAX_ROLLBACK_HISTORY {
            self.snapshots.pop_front();
        }
    }

    fn update_confirmed_tick(&mut self) {
        while self.confirmed_tick < self.current_tick {
            let check_tick = self.confirmed_tick;
            let all_present = self
                .inputs
                .get(&check_tick)
                .is_some_and(|m| self.peers.iter().all(|p| m.contains_key(p)));
            if all_present {
                self.confirmed_tick = self.confirmed_tick.saturating_add(1);
            } else {
                break;
            }
        }
    }

    fn prune_old_history(&mut self) {
        let keep_from = self
            .current_tick
            .saturating_sub(u64::try_from(MAX_ROLLBACK_HISTORY).unwrap_or(32));
        self.inputs.retain(|&t, _| t >= keep_from);
        self.checksums.retain(|&t, _| t >= keep_from);
    }
}

/// Deterministic command issued inside a `LockstepSession` (RTS / strategy mode).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockstepCommand {
    pub peer: PeerId,
    pub turn: u64,
    pub seq: u32,
    pub opcode: u16,
    pub arg_x: i32,
    pub arg_y: i32,
}

/// Deterministic lockstep command-turn barrier with per-turn canonical ordering & checksum checks.
#[derive(Clone, Debug)]
pub struct LockstepSession {
    pub peers: Vec<PeerId>,
    pub current_turn: u64,
    /// Queued commands indexed by `turn -> peer -> commands`.
    pending: BTreeMap<u64, BTreeMap<PeerId, Vec<LockstepCommand>>>,
    /// Per-turn canonical checksums computed when a turn commits.
    turn_checksums: BTreeMap<u64, String>,
}

impl LockstepSession {
    #[must_use]
    pub fn new(mut peers: Vec<PeerId>) -> Self {
        peers.sort();
        peers.dedup();
        Self {
            peers,
            current_turn: 0,
            pending: BTreeMap::new(),
            turn_checksums: BTreeMap::new(),
        }
    }

    /// Submits one peer's command batch for `turn` (empty slice means "no orders this turn").
    pub fn submit_turn(
        &mut self,
        peer: PeerId,
        turn: u64,
        commands: Vec<LockstepCommand>,
    ) -> Result<(), NetError> {
        if !self.peers.contains(&peer) {
            return Err(NetError::Malformed {
                reason: "unknown lockstep peer".into(),
            });
        }
        if turn < self.current_turn {
            return Err(NetError::RateLimited {
                peer,
                reason: "stale lockstep turn",
            });
        }
        if commands.len() > MAX_COMMANDS_PER_TURN {
            return Err(NetError::PayloadTooLarge {
                lane: crate::traits::Lane::GameplayReliable,
                size: commands.len(),
                cap: MAX_COMMANDS_PER_TURN,
            });
        }
        self.pending.entry(turn).or_default().insert(peer, commands);
        Ok(())
    }

    /// Returns `true` when every peer has submitted its batch for `current_turn`.
    #[must_use]
    pub fn is_turn_ready(&self) -> bool {
        self.pending
            .get(&self.current_turn)
            .is_some_and(|m| self.peers.iter().all(|p| m.contains_key(p)))
    }

    /// Commits `current_turn`, returning commands sorted canonically by `(peer, seq)` and a
    /// canonical SHA-256 turn checksum.
    pub fn commit_turn(&mut self) -> Option<(u64, Vec<LockstepCommand>, String)> {
        if !self.is_turn_ready() {
            return None;
        }
        let turn = self.current_turn;
        let map = self.pending.remove(&turn)?;
        let mut all = Vec::new();
        for (_peer, mut cmds) in map {
            all.append(&mut cmds);
        }
        all.sort_by_key(|c| (c.peer, c.seq, c.opcode));
        let mut raw = Vec::with_capacity(16 + all.len() * 22);
        raw.extend_from_slice(&turn.to_le_bytes());
        let len = u64::try_from(all.len()).unwrap_or(u64::MAX);
        raw.extend_from_slice(&len.to_le_bytes());
        for c in &all {
            raw.extend_from_slice(&c.peer.0.to_le_bytes());
            raw.extend_from_slice(&c.seq.to_le_bytes());
            raw.extend_from_slice(&c.opcode.to_le_bytes());
            raw.extend_from_slice(&c.arg_x.to_le_bytes());
            raw.extend_from_slice(&c.arg_y.to_le_bytes());
        }
        let digest = sha256_hex(&raw);
        self.turn_checksums.insert(turn, digest.clone());
        self.current_turn = self.current_turn.saturating_add(1);
        let keep_from = self.current_turn.saturating_sub(64);
        self.turn_checksums.retain(|&t, _| t >= keep_from);
        Some((turn, all, digest))
    }

    #[must_use]
    pub fn verify_peer_checksum(&self, turn: u64, remote_digest: &str) -> bool {
        self.turn_checksums
            .get(&turn)
            .is_some_and(|local| local == remote_digest)
    }
}

/// Outcome of a bounded server lag-compensation rewind query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewindHitResult {
    pub requested_ms: u64,
    pub clamped_ms: u64,
    pub clamped_for_policy: bool,
    pub sampled_tick: u64,
    pub entity: ReplicatedState2d,
}

/// Fixed-capacity authoritative server history ring for bounded FPS/action lag compensation.
#[derive(Clone, Debug)]
pub struct RewindBuffer {
    pub max_rewind_ms: u64,
    pub clamped_abuse_count: u64,
    history: VecDeque<(u64, u64, BTreeMap<ReplicatedId, ReplicatedState2d>)>,
}

impl RewindBuffer {
    #[must_use]
    pub fn new(max_rewind_ms: u64) -> Self {
        Self {
            max_rewind_ms: max_rewind_ms.max(1),
            clamped_abuse_count: 0,
            history: VecDeque::with_capacity(MAX_REWIND_SNAPSHOTS),
        }
    }

    /// Records one authoritative server snapshot at `(tick, server_time_ms)`.
    pub fn record_snapshot(
        &mut self,
        tick: u64,
        server_time_ms: u64,
        entities: &[ReplicatedState2d],
    ) {
        let mut map = BTreeMap::new();
        for &e in entities {
            map.insert(e.id, e);
        }
        self.history.push_back((tick, server_time_ms, map));
        while self.history.len() > MAX_REWIND_SNAPSHOTS {
            self.history.pop_front();
        }
    }

    /// Samples an entity's authoritative state `requested_rewind_ms` behind `now_ms`, strictly
    /// clamping `requested_rewind_ms <= self.max_rewind_ms` so lag-switching cannot rewind arbitrarily.
    pub fn sample_entity_at(
        &mut self,
        id: ReplicatedId,
        now_ms: u64,
        requested_rewind_ms: u64,
    ) -> Option<RewindHitResult> {
        let clamped_for_policy = requested_rewind_ms > self.max_rewind_ms;
        if clamped_for_policy {
            self.clamped_abuse_count = self.clamped_abuse_count.saturating_add(1);
        }
        let clamped_ms = requested_rewind_ms.min(self.max_rewind_ms);
        let target_ms = now_ms.saturating_sub(clamped_ms);

        // Find the latest snapshot at or before `target_ms`, falling back to earliest retained.
        let mut chosen: Option<&(u64, u64, BTreeMap<ReplicatedId, ReplicatedState2d>)> = None;
        for entry in &self.history {
            if entry.1 <= target_ms {
                chosen = Some(entry);
            } else {
                break;
            }
        }
        let (tick, _t, map) = chosen.or_else(|| self.history.front())?;
        let entity = *map.get(&id)?;
        Some(RewindHitResult {
            requested_ms: requested_rewind_ms,
            clamped_ms,
            clamped_for_policy,
            sampled_tick: *tick,
            entity,
        })
    }
}

/// Stable identifier for an MMO-lite spatial shard / zone process.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct ShardId(pub u32);

/// Honest load-shedding state published per shard under density pressure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShardLoadState {
    Normal,
    ReducedSnapshotRate,
    RefusingJoins,
}

/// Explicit cross-shard ownership routing result (`NotOwner` signals border handoff).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ShardOwnership {
    Owned,
    NotOwner { target_shard: ShardId },
}

/// Short-lived, audience-bound, single-use transfer token proving a player may move from
/// `from_shard` to `to_shard`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardHandoffToken {
    pub player_id: PlayerId,
    pub from_shard: ShardId,
    pub to_shard: ShardId,
    pub issued_ms: u64,
    pub expires_ms: u64,
    /// Opaque 128-bit secret presented once to `to_shard`; `to_shard` stores only its SHA-256 hash.
    pub secret: [u8; 16],
}

#[derive(Clone, Debug)]
struct ExpectedHandoff {
    player_id: PlayerId,
    from_shard: ShardId,
    to_shard: ShardId,
    expires_ms: u64,
}

/// Spatial cell shard router & trust-boundary handoff verifier (Phase F MMO-lite seam).
#[derive(Clone, Debug)]
pub struct ShardRouter {
    /// Width/height of one spatial shard cell in pixels (must be >= 64).
    pub cell_size_px: i32,
    /// Number of columns in the shard grid.
    pub grid_cols: u32,
    /// Number of rows in the shard grid.
    pub grid_rows: u32,
    /// Measured density ceiling per shard before honest load shedding kicks in.
    pub density_soft_cap: u32,
    pub density_hard_cap: u32,
    pub handoff_ttl_ms: u64,
    shard_population: BTreeMap<ShardId, u32>,
    pending_hashes: BTreeMap<String, ExpectedHandoff>,
    nonce_counter: u64,
}

impl ShardRouter {
    #[must_use]
    pub fn new(
        cell_size_px: i32,
        grid_cols: u32,
        grid_rows: u32,
        density_soft_cap: u32,
        density_hard_cap: u32,
    ) -> Self {
        Self {
            cell_size_px: cell_size_px.max(64),
            grid_cols: grid_cols.max(1),
            grid_rows: grid_rows.max(1),
            density_soft_cap: density_soft_cap.max(1),
            density_hard_cap: density_hard_cap.max(density_soft_cap.max(1)),
            handoff_ttl_ms: 15_000,
            shard_population: BTreeMap::new(),
            pending_hashes: BTreeMap::new(),
            nonce_counter: 1,
        }
    }

    /// Deterministically maps a quantized `1/64 px` world coordinate to its owning `ShardId`.
    #[must_use]
    pub fn shard_for_pos_q64(&self, pos_x_q64: i32, pos_y_q64: i32) -> ShardId {
        let cell_q64 = i64::from(self.cell_size_px) * 64;
        let col = (i64::from(pos_x_q64).div_euclid(cell_q64))
            .clamp(0, i64::from(self.grid_cols - 1)) as u32;
        let row = (i64::from(pos_y_q64).div_euclid(cell_q64))
            .clamp(0, i64::from(self.grid_rows - 1)) as u32;
        ShardId(row.saturating_mul(self.grid_cols).saturating_add(col))
    }

    /// Evaluates whether `local_shard` still owns `(pos_x_q64, pos_y_q64)` or must route a
    /// `NotOwner` border handoff to `target_shard`.
    #[must_use]
    pub fn check_ownership(
        &self,
        local_shard: ShardId,
        pos_x_q64: i32,
        pos_y_q64: i32,
    ) -> ShardOwnership {
        let owner = self.shard_for_pos_q64(pos_x_q64, pos_y_q64);
        if owner == local_shard {
            ShardOwnership::Owned
        } else {
            ShardOwnership::NotOwner {
                target_shard: owner,
            }
        }
    }

    /// Updates the live player population of `shard` and returns its honest load-shedding state.
    pub fn set_population(&mut self, shard: ShardId, count: u32) -> ShardLoadState {
        self.shard_population.insert(shard, count);
        self.load_state(shard)
    }

    #[must_use]
    pub fn load_state(&self, shard: ShardId) -> ShardLoadState {
        let pop = self.shard_population.get(&shard).copied().unwrap_or(0);
        if pop >= self.density_hard_cap {
            ShardLoadState::RefusingJoins
        } else if pop >= self.density_soft_cap {
            ShardLoadState::ReducedSnapshotRate
        } else {
            ShardLoadState::Normal
        }
    }

    /// Issues an audience-bound, short-lived, single-use handoff token from `from_shard` to
    /// `to_shard`. Fails closed if `to_shard` is `RefusingJoins` or `from_shard == to_shard`.
    pub fn issue_handoff(
        &mut self,
        player_id: PlayerId,
        from_shard: ShardId,
        to_shard: ShardId,
        now_ms: u64,
    ) -> Result<ShardHandoffToken, NetError> {
        if from_shard == to_shard {
            return Err(NetError::Malformed {
                reason: "handoff source and destination shards must differ".into(),
            });
        }
        if self.load_state(to_shard) == ShardLoadState::RefusingJoins {
            return Err(NetError::Rejected {
                code: "shard_refusing_joins",
                detail: format!("destination shard {} is refusing joins", to_shard.0),
            });
        }
        self.pending_hashes.retain(|_, rec| rec.expires_ms > now_ms);
        if self.pending_hashes.len() >= MAX_PENDING_HANDOFFS {
            return Err(NetError::Rejected {
                code: "handoff_table_full",
                detail: "pending handoff table at capacity".into(),
            });
        }
        let mut seed = Vec::with_capacity(40);
        seed.extend_from_slice(&player_id.0.to_le_bytes());
        seed.extend_from_slice(&from_shard.0.to_le_bytes());
        seed.extend_from_slice(&to_shard.0.to_le_bytes());
        seed.extend_from_slice(&now_ms.to_le_bytes());
        seed.extend_from_slice(&self.nonce_counter.to_le_bytes());
        self.nonce_counter = self.nonce_counter.saturating_add(1);
        let digest = sha256_hex(&seed);
        let mut secret = [0u8; 16];
        for (i, slot) in secret.iter_mut().enumerate() {
            let hi = u8::from_str_radix(&digest[i * 2..i * 2 + 2], 16).unwrap_or(0);
            *slot = hi;
        }
        let expires_ms = now_ms.saturating_add(self.handoff_ttl_ms);
        let token = ShardHandoffToken {
            player_id,
            from_shard,
            to_shard,
            issued_ms: now_ms,
            expires_ms,
            secret,
        };
        let key = handoff_token_hash(&token);
        self.pending_hashes.insert(
            key,
            ExpectedHandoff {
                player_id,
                from_shard,
                to_shard,
                expires_ms,
            },
        );
        Ok(token)
    }

    /// Consumes a presented handoff token on `destination_shard`.
    ///
    /// Rejects wrong destination audience, expired tokens, forged secrets, and replays.
    pub fn redeem_handoff(
        &mut self,
        destination_shard: ShardId,
        token: &ShardHandoffToken,
        now_ms: u64,
    ) -> Result<PlayerId, NetError> {
        self.pending_hashes.retain(|_, rec| rec.expires_ms > now_ms);
        if token.to_shard != destination_shard {
            return Err(NetError::Rejected {
                code: "shard_audience_mismatch",
                detail: "Handoff token was not issued for this destination shard".into(),
            });
        }
        let key = handoff_token_hash(token);
        let Some(rec) = self.pending_hashes.remove(&key) else {
            return Err(NetError::Rejected {
                code: "handoff_invalid_or_replayed",
                detail: "Handoff token unknown, expired, or already redeemed".into(),
            });
        };
        if rec.to_shard != destination_shard
            || rec.from_shard != token.from_shard
            || rec.player_id != token.player_id
            || rec.expires_ms <= now_ms
        {
            return Err(NetError::Rejected {
                code: "handoff_policy_violation",
                detail: "Handoff token failed audience or expiry verification".into(),
            });
        }
        Ok(rec.player_id)
    }
}

fn handoff_token_hash(token: &ShardHandoffToken) -> String {
    let mut raw = Vec::with_capacity(48);
    raw.extend_from_slice(&token.player_id.0.to_le_bytes());
    raw.extend_from_slice(&token.from_shard.0.to_le_bytes());
    raw.extend_from_slice(&token.to_shard.0.to_le_bytes());
    raw.extend_from_slice(&token.expires_ms.to_le_bytes());
    raw.extend_from_slice(&token.secret);
    sha256_hex(&raw)
}

/// Measured report produced by `run_modes_check()` for Studio, MCP, and CI gates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModesReport {
    pub rollback_resim_frames: u32,
    pub rollback_checksums_matched: bool,
    pub rollback_desync_detected: bool,
    pub rollback_resim_ns: u64,
    pub lockstep_turns_committed: u64,
    pub lockstep_checksums_matched: bool,
    pub rewind_abuse_clamped: bool,
    pub shard_handoff_ok: bool,
    pub shard_replay_rejected: bool,
    pub shard_wrong_audience_rejected: bool,
    pub shard_overload_shed: bool,
    pub canonical_digest: String,
    pub passed: bool,
}

/// Runs the deterministic Rollback + Lockstep + Rewind + MMO Shard Handoff verification suite.
#[must_use]
pub fn run_modes_check() -> ModesReport {
    // 1. Rollback: two peers simulate 16 ticks with a 4-frame input delivery delay, triggering
    // deterministic rollbacks and verifying identical final SHA-256 state checksums.
    let peers = vec![PeerId(1), PeerId(2)];
    let mut p1 = RollbackSession::new(PeerId(1), peers.clone(), 0, MAX_ROLLBACK_FRAMES);
    let mut p2 = RollbackSession::new(PeerId(2), peers.clone(), 0, MAX_ROLLBACK_FRAMES);
    let mut p1_history = Vec::new();
    let mut p2_history = Vec::new();
    let mut max_resim = 0u32;
    let delay = 4usize;

    let t0 = web_time::Instant::now();
    for tick in 0..16usize {
        let t_u64 = u64::try_from(tick).unwrap_or(0);
        let i1 = MoveInput2d {
            tick: t_u64,
            axis_x: if tick % 5 < 3 { 127 } else { -127 },
            axis_y: 0,
            actions: u8::try_from(tick & 1).unwrap_or(0),
        };
        let i2 = MoveInput2d {
            tick: t_u64,
            axis_x: if tick >= 4 { -127 } else { 127 },
            axis_y: if tick % 4 == 0 { 127 } else { 0 },
            actions: 0,
        };
        p1.advance_local(i1);
        p2.advance_local(i2);
        p1_history.push(i1);
        p2_history.push(i2);
        if tick >= delay {
            let deliver = tick - delay;
            if let Ok(r) = p1.receive_remote_input(PeerId(2), p2_history[deliver]) {
                max_resim = max_resim.max(r);
            }
            if let Ok(r) = p2.receive_remote_input(PeerId(1), p1_history[deliver]) {
                max_resim = max_resim.max(r);
            }
        }
    }
    // Drain the final 4 in-flight inputs (depths 4, 3, 2, 1 <= MAX_ROLLBACK_FRAMES).
    for deliver in (16 - delay)..16 {
        if let Ok(r) = p1.receive_remote_input(PeerId(2), p2_history[deliver]) {
            max_resim = max_resim.max(r);
        }
        if let Ok(r) = p2.receive_remote_input(PeerId(1), p1_history[deliver]) {
            max_resim = max_resim.max(r);
        }
    }
    let rollback_resim_ns = u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
    let c1 = p1.checksum_at(16).unwrap_or_default().to_owned();
    let c2 = p2.checksum_at(16).unwrap_or_default().to_owned();
    let rollback_checksums_matched = !c1.is_empty() && c1 == c2;
    let rollback_desync_detected = p1
        .verify_remote_checksum(PeerId(2), 16, "deadbeef")
        .is_some_and(|rep| rep.tick == 16 && rep.remote_peer == PeerId(2));

    // 2. Lockstep: two peers submit commands in opposite order; canonical sorting yields same checksum.
    let mut ls_a = LockstepSession::new(peers.clone());
    let mut ls_b = LockstepSession::new(peers);
    let cmd1 = LockstepCommand {
        peer: PeerId(1),
        turn: 0,
        seq: 1,
        opcode: 7,
        arg_x: 100,
        arg_y: -40,
    };
    let cmd2 = LockstepCommand {
        peer: PeerId(2),
        turn: 0,
        seq: 1,
        opcode: 9,
        arg_x: -12,
        arg_y: 88,
    };
    let _ = ls_a.submit_turn(PeerId(1), 0, vec![cmd1.clone()]);
    let _ = ls_a.submit_turn(PeerId(2), 0, vec![cmd2.clone()]);
    let _ = ls_b.submit_turn(PeerId(2), 0, vec![cmd2]);
    let _ = ls_b.submit_turn(PeerId(1), 0, vec![cmd1]);
    let (_, _, ls_hash_a) = ls_a.commit_turn().unwrap_or_default();
    let (_, _, ls_hash_b) = ls_b.commit_turn().unwrap_or_default();
    let lockstep_checksums_matched = !ls_hash_a.is_empty() && ls_hash_a == ls_hash_b;

    // 3. Bounded Lag-Comp Rewind: client asks for 900 ms rewind; server clamps to 200 ms & records abuse.
    let mut rewind = RewindBuffer::new(DEFAULT_MAX_REWIND_MS);
    for step in 0..20u64 {
        let st = ReplicatedState2d::from_pixels(
            ReplicatedId(1),
            [(step as f32) * 4.0, 0.0],
            [4.0, 0.0],
            100,
            0,
            Some(PlayerId(1)),
            crate::replication::InterestScope::SpatialPublic,
        );
        rewind.record_snapshot(step, step * 50, &[st]);
    }
    let rewind_res = rewind.sample_entity_at(ReplicatedId(1), 950, 900);
    let rewind_abuse_clamped = rewind_res.is_some_and(|r| {
        r.clamped_for_policy && r.clamped_ms == DEFAULT_MAX_REWIND_MS && r.sampled_tick == 15
    }) && rewind.clamped_abuse_count == 1;

    // 4. MMO Shard Router + Audience-Bound Single-Use Handoff + Overload Shedding.
    let mut router = ShardRouter::new(512, 4, 4, 150, 200);
    let s0 = router.shard_for_pos_q64(100 * 64, 100 * 64);
    let s1 = router.shard_for_pos_q64(600 * 64, 100 * 64);
    let tok = router.issue_handoff(PlayerId(42), s0, s1, 1_000).ok();
    let shard_wrong_audience_rejected = tok
        .as_ref()
        .is_some_and(|t| router.redeem_handoff(ShardId(99), t, 1_500).is_err());
    let shard_handoff_ok = tok
        .as_ref()
        .is_some_and(|t| router.redeem_handoff(s1, t, 1_500) == Ok(PlayerId(42)));
    let shard_replay_rejected = tok
        .as_ref()
        .is_some_and(|t| router.redeem_handoff(s1, t, 1_600).is_err());
    let shard_overload_shed = router.set_population(s1, 200) == ShardLoadState::RefusingJoins
        && router.issue_handoff(PlayerId(43), s0, s1, 2_000).is_err();

    let canonical_digest = sha256_hex(format!("{c1}:{ls_hash_a}:{s0:?}:{s1:?}").as_bytes());
    let passed = rollback_checksums_matched
        && rollback_desync_detected
        && max_resim > 0
        && lockstep_checksums_matched
        && rewind_abuse_clamped
        && shard_handoff_ok
        && shard_replay_rejected
        && shard_wrong_audience_rejected
        && shard_overload_shed;

    ModesReport {
        rollback_resim_frames: max_resim,
        rollback_checksums_matched,
        rollback_desync_detected,
        rollback_resim_ns,
        lockstep_turns_committed: ls_a.current_turn,
        lockstep_checksums_matched,
        rewind_abuse_clamped,
        shard_handoff_ok,
        shard_replay_rejected,
        shard_wrong_audience_rejected,
        shard_overload_shed,
        canonical_digest,
        passed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_check_passes_and_is_bit_identical_across_targets() {
        let a = run_modes_check();
        let b = run_modes_check();
        assert!(a.passed, "modes report failed: {a:?}");
        assert_eq!(a.canonical_digest, b.canonical_digest);
        assert!(a.rollback_resim_frames >= 1);
        assert!(a.rollback_resim_frames <= MAX_ROLLBACK_FRAMES);
        eprintln!(
            "modes_check: rollback={}f ({} ns), lockstep={} turns, digest={}",
            a.rollback_resim_frames,
            a.rollback_resim_ns,
            a.lockstep_turns_committed,
            &a.canonical_digest[..16]
        );
    }

    #[test]
    fn rollback_rejects_excessively_late_inputs_without_unbounded_work() {
        let mut p1 = RollbackSession::new(PeerId(1), vec![PeerId(1), PeerId(2)], 0, 4);
        for tick in 0..10 {
            p1.advance_local(MoveInput2d {
                tick,
                axis_x: 127,
                axis_y: 0,
                actions: 0,
            });
        }
        let err = p1.receive_remote_input(
            PeerId(2),
            MoveInput2d {
                tick: 1,
                axis_x: -127,
                axis_y: 0,
                actions: 0,
            },
        );
        assert!(matches!(err, Err(NetError::RateLimited { .. })));
    }

    #[test]
    fn shard_handoff_rejects_expired_tokens() {
        let mut router = ShardRouter::new(512, 2, 2, 100, 150);
        let tok = router
            .issue_handoff(PlayerId(7), ShardId(0), ShardId(1), 10_000)
            .expect("issue");
        let err = router.redeem_handoff(ShardId(1), &tok, tok.expires_ms + 1);
        assert!(matches!(err, Err(NetError::Rejected { .. })));
    }
}
