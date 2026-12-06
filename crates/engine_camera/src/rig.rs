//! The camera rig: one deterministic fixed step per tick (ADR-0009 §2-§3).

use std::mem;

use glam::{IVec2, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::bounds::{BlendState, BoundsState, Limits};
use crate::command::{
    BoundsTransition, CameraCommand, Shot, ShotFocus, ShotHold, ShotId, ShotReduced,
    StampedCommand, ZoomMode, ZoomRequest,
};
use crate::config::{CameraRigConfig, FocusMode, FollowMode, MovingQuantize};
use crate::input::{CameraMotionPrefs, CameraTarget, RigInput, ShakeLevel, ViewInfo};
use crate::lookahead::{LeadInput, LeadState};
use crate::num::{SUBPIXEL_GRID, SpringCoeffs, clamp_f, grid_round, packer_snap, spring_step};
use crate::pose::CameraPose;
use crate::shake::{ShakeOutcome, ShakeState, StartGate};
use crate::shot::{MoveStep, Phase, ShotState, moves_by_cut, reduce};
use crate::trace::{CameraTrace, TraceRecord};
use crate::zoom::{ZoomResolution, resolve_zoom, zoom_step_count};
use crate::{MAX_PENDING_COMMANDS, MAX_SHAKE_SOURCES, MAX_SHOTS};

/// Cached step coefficients (recomputed lazily after `Configure` or deserialization).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Coeffs {
    valid: bool,
    follow: SpringCoeffs,
    lead: SpringCoeffs,
    h: f32,
    vmax: f32,
    vmax_h: f32,
    ticks_per_s: u64,
}

/// Counters for diagnostics and tests ("logged" in the scope means recorded here and in the
/// trace; the ECS adapter logs changes).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RigStats {
    /// Steps taken.
    pub steps: u64,
    /// Shake sources started.
    pub shake_starts: u64,
    /// Shake requests merged into an active source (rate limit or full table).
    pub shake_merged: u64,
    /// Shake requests dropped (shake `Off`, empty, or nothing to merge into).
    pub shake_dropped: u64,
    /// Commands dropped (full queue, full shot stack, or a shot that is not finite).
    pub commands_dropped: u64,
    /// Zoom requests the layout could not honour.
    pub zooms_skipped: u64,
    /// The last zoom request's resolution.
    pub last_zoom: Option<ZoomResolution>,
}

/// A read-only view of the rig's internal state.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RigSnapshot {
    /// Follow state (Lock: the unclamped dead-zoned target).
    pub follow_x: Vec2,
    /// Follow velocity in px/s.
    pub follow_v: Vec2,
    /// Lead.
    pub lead: Vec2,
    /// Lead target `L*`.
    pub lead_target: Vec2,
    /// Lead engaged.
    pub engaged: bool,
    /// Last pre-quantization centre (after bounds state clamp and shot).
    pub unquantized_center: Vec2,
    /// Unrounded allowed-centre range `(lo, hi)`.
    pub limits: Option<(Vec2, Vec2)>,
    /// Current bounds rect.
    pub rect: Option<(Vec2, Vec2)>,
    /// Current zoom step.
    pub zoom_current: u32,
    /// Zoom step being walked to.
    pub zoom_target: u32,
    /// Active shake sources.
    pub shake_sources: u32,
    /// Shots on the stack.
    pub shots: u32,
    /// Pending commands.
    pub pending: u32,
    /// The last step settled (rest quantum in use).
    pub settled: bool,
    /// The view of the last step (or `SetView`).
    pub view: ViewInfo,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
struct ZoomState {
    current: u32,
    target: u32,
    mode: ZoomMode,
    counter: u16,
}

/// Deterministic fixed-step camera rig (ADR-0009). GPU-free and ECS-free.
///
/// Feed it one [`RigInput`] per fixed tick with [`step`](Self::step); send
/// [`StampedCommand`]s with [`command`](Self::command); read the result with
/// [`pose`](Self::pose) or, with `interpolate`, [`sample`](Self::sample).
///
/// The rig can be saved and restored with serde. A restored rig sanitizes its configuration
/// on its first command or step (see [`config`](Self::config)), so a hand-edited file cannot
/// make it panic.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraRig {
    config: CameraRigConfig,
    #[serde(skip)]
    coeffs: Coeffs,
    // Follow.
    x: Vec2,
    v: Vec2,
    hz: f32,
    hv: f32,
    // Focus.
    focus3: Vec3,
    focus_s: Vec2,
    prev_focus_s: Vec2,
    has_focus: bool,
    last_motion_tick: Option<u64>,
    // Lead.
    lead: LeadState,
    prev_l: Vec2,
    // Bounds.
    bounds: BoundsState,
    limits: Option<Limits>,
    follow_out: Vec2,
    // Zoom.
    zoom: ZoomState,
    // Shake.
    shake: ShakeState,
    #[serde(default)]
    last_raw_shake: IVec2,
    #[serde(default)]
    last_bounded_shake: IVec2,
    // Shots.
    shots: Vec<ShotState>,
    // Output.
    unquantized: Vec2,
    prev: CameraPose,
    curr: CameraPose,
    settled: bool,
    last_view: ViewInfo,
    last_zview: ViewInfo,
    last_prefs: CameraMotionPrefs,
    last_tick: Option<u64>,
    next_id: u32,
    push_seq: u32,
    stats: RigStats,
    pending: Vec<StampedCommand>,
    cut_this_step: bool,
    /// The centre jumped in this step or immediate command without a follow cut: a shot that
    /// entered, exited or was revealed by cut, a re-evaluation that shows where a shot's cut
    /// lands (a shot command applied just before an immediate one), or a `SetBounds` cut that
    /// changed the rect. The interpolation history is reset to the new pose
    /// (`previous == current`), so [`sample`](Self::sample) never pans across the jump. Unlike
    /// `cut_this_step` it leaves the focus and lead history alone, so the Lock + interpolate
    /// target phase keeps lerping the focus. Always `false` between calls (not serialized).
    #[serde(skip)]
    center_cut: bool,
    #[serde(skip)]
    trace: Option<CameraTrace>,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self::new(CameraRigConfig::default())
    }
}

impl CameraRig {
    /// A rig at the origin with `config` (sanitized). Reserves every per-tick buffer.
    pub fn new(config: CameraRigConfig) -> Self {
        let config = config.sanitized();
        let quantum = config.shake.quantum_px;
        let mut rig = Self {
            config,
            coeffs: Coeffs::default(),
            x: Vec2::ZERO,
            v: Vec2::ZERO,
            hz: 0.0,
            hv: 0.0,
            focus3: Vec3::ZERO,
            focus_s: Vec2::ZERO,
            prev_focus_s: Vec2::ZERO,
            has_focus: false,
            last_motion_tick: None,
            lead: LeadState::default(),
            prev_l: Vec2::ZERO,
            bounds: BoundsState::default(),
            limits: None,
            follow_out: Vec2::ZERO,
            zoom: ZoomState::default(),
            shake: ShakeState::default(),
            last_raw_shake: IVec2::ZERO,
            last_bounded_shake: IVec2::ZERO,
            shots: Vec::with_capacity(MAX_SHOTS),
            unquantized: Vec2::ZERO,
            prev: CameraPose {
                shake_quantum: quantum,
                ..CameraPose::default()
            },
            curr: CameraPose {
                shake_quantum: quantum,
                ..CameraPose::default()
            },
            settled: true,
            last_view: ViewInfo::default(),
            last_zview: ViewInfo::default(),
            last_prefs: CameraMotionPrefs::default(),
            last_tick: None,
            next_id: 0,
            push_seq: 0,
            stats: RigStats::default(),
            pending: Vec::with_capacity(MAX_PENDING_COMMANDS),
            cut_this_step: false,
            center_cut: false,
            trace: None,
        };
        rig.refresh_coeffs();
        rig
    }

    /// The (sanitized) configuration. A rig read back with serde sanitizes its stored
    /// configuration on its first [`command`](Self::command) or [`step`](Self::step); until
    /// then this returns the configuration as deserialized.
    pub fn config(&self) -> &CameraRigConfig {
        &self.config
    }

    /// Replaces the configuration at once. Not recorded in replays: use
    /// [`CameraCommand::Configure`] where a replay must see the change.
    pub fn set_config(&mut self, config: CameraRigConfig) {
        self.config = config.sanitized();
        self.coeffs.valid = false;
        self.refresh_coeffs();
    }

    /// The current pose (after the last step or immediate command).
    ///
    /// When [`CameraRigConfig::interpolate`] is `true`, step-pose shake is room-limited over the
    /// swept centre span across `alpha ∈ [0, 1]` rather than the step centre alone (except after
    /// a follow `Cut`, or a centre cut outside target phase), so step traces can differ from
    /// `interpolate: false`.
    pub fn pose(&self) -> CameraPose {
        self.curr
    }

    /// The pose before the last step (equal to [`pose`](Self::pose) right after a cut).
    pub fn previous_pose(&self) -> CameraPose {
        self.prev
    }

    /// Tick of the last step.
    pub fn last_tick(&self) -> Option<u64> {
        self.last_tick
    }

    /// Whether the rig has a focus: a [`CameraCommand::Cut`] gave it one, or a step found a
    /// valid target. A new rig has none, so together with [`last_tick`](Self::last_tick)
    /// `None` it tells whether a rig that never stepped has received a cut.
    pub fn has_focus(&self) -> bool {
        self.has_focus
    }

    /// The view of the last step or `SetView`.
    pub fn view(&self) -> ViewInfo {
        self.last_view
    }

    /// The preferences of the last step (`CameraMotionPrefs::default()` before the first step,
    /// when the rig has not been given any yet).
    pub fn prefs(&self) -> CameraMotionPrefs {
        self.last_prefs
    }

    /// The top shot's id.
    pub fn active_shot(&self) -> Option<ShotId> {
        self.shots.last().map(|s| s.shot.id)
    }

    /// Counters.
    pub fn stats(&self) -> RigStats {
        self.stats
    }

    /// Starts recording a [`CameraTrace`] of the newest `capacity` steps (allocates once).
    pub fn enable_trace(&mut self, capacity: usize) {
        self.trace = Some(CameraTrace::with_capacity(capacity));
    }

    /// Stops recording and drops the trace.
    pub fn disable_trace(&mut self) {
        self.trace = None;
    }

    /// The recorded trace, if tracing is on.
    pub fn trace(&self) -> Option<&CameraTrace> {
        self.trace.as_ref()
    }

    /// Internal state for tests and tools.
    pub fn snapshot(&self) -> RigSnapshot {
        RigSnapshot {
            follow_x: self.x,
            follow_v: self.v,
            lead: self.lead.l,
            lead_target: self.lead.l_target,
            engaged: self.lead.engaged,
            unquantized_center: self.unquantized,
            limits: self.limits.map(|l| (l.lo, l.hi)),
            rect: self.bounds.rect,
            zoom_current: self.zoom.current,
            zoom_target: self.zoom.target,
            shake_sources: self.shake.source_count() as u32,
            shots: self.shots.len() as u32,
            pending: self.pending.len() as u32,
            settled: self.settled,
            view: self.last_view,
        }
    }

    /// Capacities of the per-tick buffers `[pending, shake sources, shots, trace]` (they never
    /// grow while stepping).
    #[doc(hidden)]
    pub fn capacity_fingerprint(&self) -> [usize; 4] {
        [
            self.pending.capacity(),
            self.shake.sources.capacity(),
            self.shots.capacity(),
            self.trace.as_ref().map_or(0, CameraTrace::allocated),
        ]
    }

    fn refresh_coeffs(&mut self) {
        let h = self.config.step_secs;
        let follow = match self.config.follow.mode {
            FollowMode::Spring { omega } => SpringCoeffs::new(omega, h),
            FollowMode::Lock => SpringCoeffs {
                omega: 0.0,
                h,
                e: 1.0,
            },
        };
        let vmax = self.config.follow.max_speed.unwrap_or(f32::INFINITY);
        self.coeffs = Coeffs {
            valid: true,
            follow,
            lead: SpringCoeffs::new(self.config.lookahead.omega, h),
            h,
            vmax,
            vmax_h: vmax * h,
            ticks_per_s: ((1.0 / h).round() as u64).max(1),
        };
        let cap = self.config.shake.cap_px;
        self.last_raw_shake = self.last_raw_shake.clamp(-cap, cap);
        self.last_bounded_shake = self.last_bounded_shake.clamp(-cap, cap);
    }

    fn reset_shake_hold(&mut self) {
        self.last_raw_shake = IVec2::ZERO;
        self.last_bounded_shake = IVec2::ZERO;
    }

    /// Restores what deserialization leaves out: the step coefficients (`#[serde(skip)]`, so
    /// they are invalid only after deserialization) and the reserved buffers. A deserialized
    /// configuration is sanitized here too (and `R-HOLD`'s `last_*_shake` fields are clamped to
    /// `[-cap_px, cap_px]` in `refresh_coeffs`), because serde writes fields as stored: a
    /// hand-edited negative shake cap or out-of-range hold field cannot panic or exceed `cap_px`.
    /// `sanitized()` is the identity on a sanitized configuration, so a rig that was
    /// serialized and read back continues bit for bit.
    fn ensure_runtime(&mut self) {
        if !self.coeffs.valid {
            self.config = self.config.sanitized();
            self.refresh_coeffs();
        }
        if self.pending.capacity() < MAX_PENDING_COMMANDS {
            self.pending
                .reserve(MAX_PENDING_COMMANDS - self.pending.len());
        }
        if self.shake.sources.capacity() < MAX_SHAKE_SOURCES {
            self.shake
                .sources
                .reserve(MAX_SHAKE_SOURCES - self.shake.sources.len());
        }
        if self.shots.capacity() < MAX_SHOTS {
            self.shots.reserve(MAX_SHOTS - self.shots.len());
        }
    }

    // ------------------------------------------------------------------------------ commands

    /// Sends a command. Due immediate commands (`Cut`, `SetBounds { Cut }`, `SetView`) apply
    /// at once and re-evaluate the current pose (no time advances, no trace record). Everything
    /// else waits for the first step whose tick is `>= at_tick` (unstamped: the next step), in
    /// insertion order. A full queue drops the command (`RigStats::commands_dropped`).
    ///
    /// Ordering with an immediate command: before a due immediate command applies, the due
    /// queued `SetBounds`, `PushShot` and `ReleaseShot` commands apply first, in insertion
    /// order, so a later immediate command is never overtaken by an earlier one (for example a
    /// queued `SetBounds { Blend }` followed by a `SetBounds { Cut }`: the cut's rect is the
    /// one that stays). They use the preferences, view and tick of the last step. The other
    /// queued commands (`Kick`, `Rumble`, `RumbleFloor`, `Zoom`, `ZoomReset`, `Configure`)
    /// still wait for the next step, because they depend on its tick and view; they then apply
    /// after the immediate command even if they were sent before it.
    ///
    /// A rig that has never stepped has no motion preferences yet (whether a
    /// `ShotReduced::Drop` shot is shown, or a bounds blend runs, depends on them), so before
    /// its first step no queued command is applied early: they all wait for that step and
    /// apply there in insertion order, with its preferences. The one exception keeps a later
    /// bounds cut from being undone: a due immediate `SetBounds { Cut }` replaces every
    /// earlier due `SetBounds` still queued, so those are removed (applying them first would
    /// leave nothing of them either).
    pub fn command(&mut self, c: StampedCommand) {
        self.ensure_runtime();
        let last = self.last_tick;
        if due_now(c.at_tick, last) && c.command.is_immediate() {
            let tick = last.unwrap_or(0);
            let mut pending = mem::take(&mut self.pending);
            if last.is_some() {
                for e in pending.extract_if(.., |e| {
                    due_now(e.at_tick, last) && applies_before_immediate(&e.command)
                }) {
                    self.apply_command(e.command, tick);
                }
            } else if matches!(c.command, CameraCommand::SetBounds { .. }) {
                pending.retain(|e| {
                    !(due_now(e.at_tick, last)
                        && matches!(e.command, CameraCommand::SetBounds { .. }))
                });
            }
            self.pending = pending;
            self.apply_command(c.command, tick);
            self.reevaluate();
        } else if self.pending.len() < MAX_PENDING_COMMANDS {
            self.pending.push(c);
        } else {
            self.stats.commands_dropped += 1;
        }
    }

    fn gate(&self, tick: u64) -> StartGate {
        StartGate {
            tick,
            max_starts: self.config.shake.max_starts_per_s,
            ticks_per_s: self.coeffs.ticks_per_s,
        }
    }

    fn count_shake(&mut self, outcome: ShakeOutcome) {
        match outcome {
            ShakeOutcome::Started => {
                self.stats.shake_starts += 1;
                self.next_id = self.next_id.wrapping_add(1);
            }
            ShakeOutcome::Merged => self.stats.shake_merged += 1,
            ShakeOutcome::Dropped => self.stats.shake_dropped += 1,
        }
    }

    fn apply_command(&mut self, command: CameraCommand, tick: u64) {
        match command {
            CameraCommand::Cut { focus } => self.apply_cut(focus),
            CameraCommand::PushShot(shot) => self.push_shot(shot),
            CameraCommand::ReleaseShot(id) => self.release_shot(id),
            CameraCommand::Kick(ev) => {
                if self.last_prefs.shake == ShakeLevel::Off {
                    self.stats.shake_dropped += 1;
                } else {
                    let gate = self.gate(tick);
                    let outcome = self.shake.kick(ev, self.next_id, &gate);
                    self.count_shake(outcome);
                }
            }
            CameraCommand::Rumble(ev) => {
                if self.last_prefs.shake == ShakeLevel::Off {
                    self.stats.shake_dropped += 1;
                } else {
                    let gate = self.gate(tick);
                    let outcome = self.shake.rumble(ev, self.next_id, &gate);
                    self.count_shake(outcome);
                }
            }
            CameraCommand::RumbleFloor { trauma, preset } => {
                if self.last_prefs.shake == ShakeLevel::Off {
                    self.stats.shake_dropped += 1;
                } else {
                    let gate = self.gate(tick);
                    match self.shake.floor(trauma, preset, &gate) {
                        ShakeOutcome::Started => self.stats.shake_starts += 1,
                        ShakeOutcome::Merged => {}
                        ShakeOutcome::Dropped => self.stats.shake_dropped += 1,
                    }
                }
            }
            CameraCommand::Zoom(req) => self.apply_zoom_request(req),
            CameraCommand::ZoomReset { mode } => {
                if self.last_prefs.zoom {
                    self.zoom.target = 0;
                    self.zoom.mode = mode;
                }
            }
            CameraCommand::SetBounds { rect, transition } => self.apply_bounds(rect, transition),
            CameraCommand::SetView(view) => self.last_view = view.sanitized(),
            CameraCommand::Configure(config) => {
                self.config = config.sanitized();
                self.coeffs.valid = false;
                self.refresh_coeffs();
            }
        }
    }

    fn apply_cut(&mut self, focus: Vec3) {
        // A focus that is not finite, or whose framed point `(X, Y − H) + offset` overflows,
        // is ignored (like a shot that cannot be framed): the follow never jumps to infinity.
        let s = Vec2::new(focus.x, focus.y - focus.z);
        if !(focus.is_finite() && (s + self.config.follow.offset).is_finite()) {
            return;
        }
        self.x = s + self.config.follow.offset;
        self.v = Vec2::ZERO;
        self.hz = focus.z;
        self.hv = 0.0;
        self.focus_s = s;
        self.prev_focus_s = s;
        self.focus3 = focus;
        self.has_focus = true;
        self.last_motion_tick = None;
        self.lead = LeadState::default();
        self.prev_l = Vec2::ZERO;
        self.cut_this_step = true;
        self.reset_shake_hold();
        self.settled = true;
    }

    fn apply_bounds(&mut self, rect: Option<(Vec2, Vec2)>, transition: BoundsTransition) {
        let rect = rect.filter(|(a, b)| a.is_finite() && b.is_finite());
        match (transition, self.bounds.rect, rect) {
            (BoundsTransition::Blend { ticks }, Some(from), Some(to))
                if ticks > 0 && self.last_prefs.bounds_blend =>
            {
                self.bounds.blend = Some(BlendState {
                    from,
                    to,
                    ticks,
                    elapsed: 0,
                });
            }
            _ => {
                // A cut to a different rect may move the clamped centre at once: reset the
                // interpolation history so no frame lerps from the old clamp (which can lie
                // outside the new rect). An unchanged rect keeps the history, so a game that
                // sends the same `SetBounds { Cut }` every tick keeps its interpolation.
                if self.bounds.rect != rect {
                    self.center_cut = true;
                }
                self.reset_shake_hold();
                self.bounds.rect = rect;
                self.bounds.blend = None;
            }
        }
    }

    fn apply_zoom_request(&mut self, req: ZoomRequest) {
        if !self.last_prefs.zoom {
            return;
        }
        let res = resolve_zoom(&self.last_view, self.config.zoom.max_ratio, req.stop);
        if res.skipped {
            self.stats.zooms_skipped += 1;
        }
        self.stats.last_zoom = Some(res);
        self.zoom.target = res.steps;
        self.zoom.mode = req.mode;
    }

    fn push_shot(&mut self, shot: Shot) {
        let prefs = self.last_prefs;
        if !shot_is_finite(&shot) {
            // Rejected before it can replace an entry or reach the pose.
            self.stats.commands_dropped += 1;
            return;
        }
        if !prefs.sweeps && shot.reduced == ShotReduced::Drop {
            return;
        }
        // An id already on the stack is replaced (removed, then pushed again). If it held the
        // zoom, the zoom is let go below unless the new entry takes it over.
        let mut released = None;
        if let Some(i) = self.shots.iter().position(|s| s.shot.id == shot.id) {
            let old = self.shots.remove(i);
            if old.zoomed {
                released = old.shot.zoom;
            }
        }
        if self.shots.len() >= MAX_SHOTS {
            self.stats.commands_dropped += 1;
            self.sync_shot_zoom(released);
            return;
        }
        let seq = self.push_seq;
        self.push_seq = self.push_seq.wrapping_add(1);
        let mut at = self
            .shots
            .iter()
            .position(|s| s.shot.priority > shot.priority)
            .unwrap_or(self.shots.len());
        let becomes_top = at == self.shots.len();
        if becomes_top && self.shots.last().is_some_and(|s| s.phase == Phase::Exiting) {
            // A released shot that is still exiting is not shown under the new top.
            self.shots.pop();
            at = self.shots.len();
        }
        let st = ShotState {
            shot,
            phase: if becomes_top {
                Phase::Entering
            } else {
                Phase::Pending
            },
            from: self.unquantized,
            pos: self.unquantized,
            vel: Vec2::ZERO,
            elapsed: 0,
            last_target: self.focus_s,
            push_seq: seq,
            zoomed: false,
        };
        self.shots.insert(at, st);
        self.sync_shot_zoom(released);
    }

    fn release_shot(&mut self, id: ShotId) {
        let Some(i) = self.shots.iter().position(|s| s.shot.id == id) else {
            return;
        };
        if i + 1 == self.shots.len() {
            self.begin_exit(i);
        } else {
            let old = self.shots.remove(i);
            self.sync_shot_zoom(if old.zoomed { old.shot.zoom } else { None });
        }
    }

    fn begin_exit(&mut self, i: usize) {
        let st = &mut self.shots[i];
        if st.phase == Phase::Exiting {
            return;
        }
        st.phase = Phase::Exiting;
        st.from = st.pos;
        st.elapsed = 0;
        // An exiting shot no longer holds the zoom: it walks back to step 0.
        self.sync_shot_zoom(None);
    }

    /// Derives the zoom target from the shot stack after a change to it (a shot's zoom holds
    /// while the shot is the top, ADR-0009 §9).
    ///
    /// The top owns the zoom when it is shown (entering or holding), has a zoom request and
    /// zoom is allowed for it (`prefs.zoom`, and not a `PanOnly` shot without sweeps). When the
    /// owner changes, the new owner's request is applied; when no entry owns the zoom any
    /// more, it walks back to step 0 with the mode of the request let go. `released` is the
    /// request of an owner the caller has just removed from the stack. A zoom the game set
    /// with [`CameraCommand::Zoom`] while no shot owned the zoom is left alone, and so is the
    /// zoom while the owner stays the same.
    fn sync_shot_zoom(&mut self, released: Option<ZoomRequest>) {
        let prefs = self.last_prefs;
        let want = self.shots.len().checked_sub(1).filter(|&i| {
            let st = &self.shots[i];
            matches!(st.phase, Phase::Entering | Phase::Holding)
                && st.shot.zoom.is_some()
                && shot_zoom_allowed(&st.shot, &prefs)
        });
        let owner = self.shots.iter().position(|s| s.zoomed);
        if want.is_some() && want == owner {
            return;
        }
        let mut let_go = released;
        if let Some(i) = owner {
            let st = &mut self.shots[i];
            st.zoomed = false;
            let_go = st.shot.zoom;
        }
        if let Some(i) = want
            && let Some(req) = self.shots[i].shot.zoom
        {
            self.apply_zoom_request(req);
            self.shots[i].zoomed = true;
        } else if let Some(req) = let_go
            && prefs.zoom
        {
            self.zoom.target = 0;
            self.zoom.mode = req.mode;
        }
    }

    // ---------------------------------------------------------------------------------- step

    /// One fixed step (ADR-0009 §2: commands, preferences, zoom, focus, lead, dead zone and
    /// follow, bounds, shot, soft band, quantization, shake, pose). Deterministic: the result
    /// depends only on the configuration, the inputs and commands so far, the ticks and seeds.
    ///
    /// Ticks should increase by one per step; a tick lower than the last one resets the
    /// time-based state (shakes, rate limit, lead timing).
    pub fn step(&mut self, input: &RigInput<'_>) -> CameraPose {
        self.ensure_runtime();
        let tick = input.tick;
        if self.last_tick.is_some_and(|l| tick < l) {
            self.shake.reset_timing();
            self.reset_shake_hold();
            self.lead.reset_timing();
            self.last_motion_tick = None;
        }
        let view = input.view.sanitized();
        let prefs = input.prefs;
        // S0. Prelude.
        self.prev = self.curr;
        self.prev_focus_s = self.focus_s;
        self.prev_l = self.lead.l;
        self.last_view = view;
        self.last_prefs = prefs;
        self.cut_this_step = false;
        self.center_cut = false;
        // S1. Due commands, in insertion order.
        let mut pending = mem::take(&mut self.pending);
        for c in pending.extract_if(.., |c| c.at_tick.is_none_or(|t| t <= tick)) {
            self.apply_command(c.command, tick);
        }
        self.pending = pending;
        self.last_view = view;
        // S2. Preference gates.
        if !prefs.lookahead || !self.config.lookahead.enabled {
            self.lead = LeadState::default();
        }
        if !prefs.zoom {
            self.zoom.current = 0;
            self.zoom.target = 0;
        }
        if prefs.shake == ShakeLevel::Off {
            self.shake.clear();
            // Redundant with S12 / R3-3 (`Off` evaluates `raw = 0`, which bounds `|shown| <= 0`);
            // kept as an explicit invariant clear alongside `shake.clear()`.
            self.reset_shake_hold();
        }
        // S3. Zoom.
        let zoom_walking = self.advance_zoom(&view);
        let zview = view.zoomed(self.zoom.current);
        self.last_zview = zview;
        let n = zview.texels_per_px() as f32;
        // S4. Focus.
        let had_focus = self.has_focus;
        let prev_motion = self.last_motion_tick;
        let primary = input.targets.first().filter(|t| t.is_valid()).copied();
        let found = self.select_focus(input.targets, primary, &zview);
        let (v_raw, step_started) = match found {
            Some((s, p3)) => {
                self.focus_s = s;
                self.focus3 = p3;
                self.has_focus = true;
                if self.focus_s != self.prev_focus_s {
                    self.last_motion_tick = Some(tick);
                }
                let hint = primary
                    .and_then(|p| p.velocity_hint)
                    .filter(|v| v.is_finite());
                let delta = if had_focus {
                    self.focus_s - self.prev_focus_s
                } else {
                    Vec2::ZERO
                };
                (
                    hint.unwrap_or(delta),
                    primary.is_some_and(|p| p.step_started),
                )
            }
            None => (Vec2::ZERO, false),
        };
        // S5. Lead.
        let rest_quantum = self.config.quantize.rest_quantum_px.unwrap_or(1.0 / n);
        if self.config.lookahead.enabled && prefs.lookahead {
            let cfg = self.config.lookahead;
            let coeffs = self.coeffs.lead;
            self.lead.step(
                &cfg,
                &coeffs,
                &LeadInput {
                    tick,
                    v_raw,
                    step_started,
                    prev_motion,
                    rest_quantum,
                },
            );
        }
        let lead_changed = self.lead.l != self.prev_l;
        // S6/S7. Desired, dead zone, follow.
        let settled_follow = self.follow(&zview);
        // S8. Bounds (advance a blend, limits, state clamp).
        let blending = self.bounds.blend.is_some();
        self.bounds.advance();
        self.update_limits(&zview);
        // S9. Shot.
        let (pre, bypass, shot_moving) = self.advance_shots(input.targets, &prefs, &zview);
        // Last guard: a non-finite centre (an overflowing shot or follow) holds the previous one.
        let pre = if pre.is_finite() {
            pre
        } else {
            self.unquantized
        };
        self.unquantized = pre;
        self.settled = settled_follow
            && !lead_changed
            && !shot_moving
            && !blending
            && self.bounds.blend.is_none()
            && !zoom_walking;
        // S10-S13.
        let pose = self.output(tick, &zview, &prefs, pre, bypass);
        self.set_pose(pose);
        if let Some(trace) = &mut self.trace {
            trace.push(TraceRecord::from_pose(tick, &pose));
        }
        self.stats.steps += 1;
        self.last_tick = Some(tick);
        pose
    }

    fn advance_zoom(&mut self, view: &ViewInfo) -> bool {
        let count = zoom_step_count(view, self.config.zoom.max_ratio);
        self.zoom.target = self.zoom.target.min(count);
        self.zoom.current = self.zoom.current.min(count);
        if self.zoom.current == self.zoom.target {
            self.zoom.counter = 0;
            return false;
        }
        match self.zoom.mode {
            ZoomMode::Cut => self.zoom.current = self.zoom.target,
            ZoomMode::Stepped { ticks_per_step } => {
                if self.zoom.counter == 0 {
                    if self.zoom.current < self.zoom.target {
                        self.zoom.current += 1;
                    } else {
                        self.zoom.current -= 1;
                    }
                    self.zoom.counter = ticks_per_step.max(1);
                }
                self.zoom.counter -= 1;
            }
        }
        self.zoom.current != self.zoom.target
    }

    fn select_focus(
        &self,
        targets: &[CameraTarget],
        primary: Option<CameraTarget>,
        zview: &ViewInfo,
    ) -> Option<(Vec2, Vec3)> {
        match self.config.focus {
            FocusMode::Primary => primary.map(|p| (p.screen_point(), p.position)),
            FocusMode::Blend {
                keep_primary_inside,
            } => {
                let weighted = |divisor: f32| {
                    let mut ws = 0.0f32;
                    let mut s = Vec2::ZERO;
                    let mut p3 = Vec3::ZERO;
                    for t in targets {
                        if t.is_valid() && t.weight > 0.0 {
                            let w = t.weight / divisor;
                            ws += w;
                            s += t.screen_point() * w;
                            p3 += t.position * w;
                        }
                    }
                    (ws > 0.0).then(|| (s / ws, p3 / ws))
                };
                // Huge weights or points can overflow the sums: retry with the weights divided
                // by the largest one, then hold the last focus if that overflows too. (Dividing
                // by 1 is exact, so finite sums are bit-identical to the plain weighted mean.)
                let finite = |r: &(Vec2, Vec3)| r.0.is_finite() && r.1.is_finite();
                let (mut s, p3) = match weighted(1.0) {
                    None => return None,
                    Some(r) if finite(&r) => r,
                    Some(_) => {
                        let w_max = targets
                            .iter()
                            .filter(|t| t.is_valid() && t.weight > 0.0)
                            .fold(0.0f32, |m, t| m.max(t.weight));
                        weighted(w_max).filter(finite)?
                    }
                };
                if let (Some(f), Some(p)) = (keep_primary_inside, primary) {
                    let half = zview.world_size() * 0.5;
                    let pp = p.screen_point();
                    s = Vec2::new(
                        clamp_f(s.x, pp.x - f * half.x, pp.x + f * half.x),
                        clamp_f(s.y, pp.y - f * half.y, pp.y + f * half.y),
                    );
                }
                Some((s, p3))
            }
        }
    }

    /// S6/S7: desired point, dead zone, Lock or spring (with the speed cap). Returns whether the
    /// follow has settled within one physical pixel.
    fn follow(&mut self, zview: &ViewInfo) -> bool {
        let f = self.config.follow;
        let desired = (self.focus_s + self.lead.l) + f.offset;
        let t = Vec2::new(
            dead_zone(desired.x, self.x.x, f.dead_zone.x),
            dead_zone(desired.y, self.x.y, f.dead_zone.y),
        );
        let h = self.coeffs.h;
        let eps = zview.physical_px();
        let (x1, v1) = match f.mode {
            FollowMode::Lock => {
                self.hz = self.focus3.z;
                self.hv = 0.0;
                (t, (t - self.x) / h)
            }
            FollowMode::Spring { .. } => {
                let (ax, avx) = self.spring_axis(self.x.x, self.v.x, t.x);
                let (ay, avy) = self.spring_axis(self.x.y, self.v.y, t.y);
                let (hz, hv) = self.spring_axis(self.hz, self.hv, self.focus3.z);
                self.hz = hz;
                self.hv = hv;
                (Vec2::new(ax, ay), Vec2::new(avx, avy))
            }
        };
        if x1.is_finite() && v1.is_finite() {
            self.x = x1;
            self.v = v1;
        } else {
            // An overflowing desired point (finite inputs near f32::MAX): keep the last finite
            // state at rest instead of carrying NaN or infinity forward.
            self.v = Vec2::ZERO;
        }
        if !(self.hz.is_finite() && self.hv.is_finite()) {
            self.hz = self.focus3.z;
            self.hv = 0.0;
        }
        let (x1, v1) = (self.x, self.v);
        let settled_axis = |x: f32, v: f32, t: f32| (x - t).abs() < eps && (v * h).abs() < eps;
        let h_settled = match f.mode {
            FollowMode::Lock => true,
            FollowMode::Spring { .. } => settled_axis(self.hz, self.hv, self.focus3.z),
        };
        settled_axis(x1.x, v1.x, t.x) && settled_axis(x1.y, v1.y, t.y) && h_settled
    }

    fn spring_axis(&self, x: f32, v: f32, target: f32) -> (f32, f32) {
        let (mut x1, mut v1) = spring_step(x, v, target, &self.coeffs.follow);
        if self.config.follow.max_speed.is_some() {
            let dx = x1 - x;
            let cap = self.coeffs.vmax_h;
            if dx > cap {
                x1 = x + cap;
            } else if dx < -cap {
                x1 = x - cap;
            }
            v1 = clamp_f(v1, -self.coeffs.vmax, self.coeffs.vmax);
        }
        (x1, v1)
    }

    /// S8 (without the blend advance): limits, the Spring state clamp and the clamped follow
    /// output. Lock keeps its unclamped state, so a later re-clamp starts from the target.
    fn update_limits(&mut self, zview: &ViewInfo) {
        self.limits = self
            .bounds
            .rect
            .map(|r| Limits::compute(r, zview, self.config.bounds.extents));
        self.follow_out = self.x;
        let Some(lim) = self.limits else {
            return;
        };
        let band = self.config.bounds.soft_band_px;
        let spring = matches!(self.config.follow.mode, FollowMode::Spring { .. });
        for a in 0..2 {
            let al = lim.axis(a);
            let c = al.clamp_state(self.x[a], band);
            if spring && c != self.x[a] {
                self.x[a] = c;
                self.v[a] = 0.0;
            }
            self.follow_out[a] = c;
        }
    }

    fn shot_target(&mut self, i: usize, targets: &[CameraTarget]) -> Vec2 {
        let focus_s = self.focus_s;
        let st = &mut self.shots[i];
        let base = match st.shot.focus {
            ShotFocus::Point(p) => Vec2::new(p.x, p.y - p.z),
            ShotFocus::Target(idx) => {
                match targets.get(usize::from(idx)).filter(|t| t.is_valid()) {
                    Some(t) => {
                        st.last_target = t.screen_point();
                        st.last_target
                    }
                    None => st.last_target,
                }
            }
            ShotFocus::Blend => focus_s,
        };
        base + st.shot.offset
    }

    /// S9: advances the top shot. Returns `(pre, bypass_bounds, moving)`.
    fn advance_shots(
        &mut self,
        targets: &[CameraTarget],
        prefs: &CameraMotionPrefs,
        zview: &ViewInfo,
    ) -> (Vec2, bool, bool) {
        let h = self.coeffs.h;
        let eps = zview.physical_px();
        // Each pass either returns or removes/settles one shot, so this terminates.
        for _ in 0..(2 * MAX_SHOTS + 2) {
            let Some(top) = self.shots.len().checked_sub(1) else {
                return (self.follow_out, false, false);
            };
            let target = self.shot_target(top, targets);
            let phase = self.shots[top].phase;
            let bypass = self.shots[top].shot.bypass_bounds;
            match phase {
                Phase::Pending => {
                    // Revealed by a pop: hold, no re-entry. The centre jumps to the shot, which
                    // counts as a cut (no interpolated pan across it).
                    let st = &mut self.shots[top];
                    st.phase = Phase::Holding;
                    st.pos = target;
                    self.center_cut = true;
                    self.reset_shake_hold();
                    self.sync_shot_zoom(None);
                    return (target, bypass, false);
                }
                Phase::Entering => {
                    let st = &mut self.shots[top];
                    let m = reduce(st.shot.enter, st.shot.reduced, prefs);
                    let step = st.advance(m, target, h, eps);
                    if let MoveStep::Moving(p) = step {
                        return (p, bypass, true);
                    }
                    st.phase = Phase::Holding;
                    st.elapsed = 0;
                    st.vel = Vec2::ZERO;
                    if matches!(step, MoveStep::Jumped) {
                        self.center_cut = true;
                        self.reset_shake_hold();
                    }
                    return (target, bypass, false);
                }
                Phase::Holding => {
                    let st = &mut self.shots[top];
                    st.pos = target;
                    if let ShotHold::Ticks(n) = st.shot.hold {
                        st.elapsed = st.elapsed.saturating_add(1);
                        if st.elapsed >= n.max(1) {
                            self.begin_exit(top);
                            continue;
                        }
                    }
                    return (target, bypass, false);
                }
                Phase::Exiting => {
                    let dest = if top > 0 {
                        self.shot_target(top - 1, targets)
                    } else {
                        self.follow_out
                    };
                    let st = &mut self.shots[top];
                    let m = reduce(st.shot.exit, st.shot.reduced, prefs);
                    let step = st.advance(m, dest, h, eps);
                    if let MoveStep::Moving(p) = step {
                        return (p, bypass, true);
                    }
                    if matches!(step, MoveStep::Jumped) {
                        self.center_cut = true;
                        self.reset_shake_hold();
                    }
                    self.shots.pop();
                    let out = match self.shots.last_mut() {
                        Some(below) => {
                            // Revealed: a shot that never showed holds with no re-entry; a
                            // holding shot below continues holding this tick.
                            if below.phase != Phase::Holding {
                                below.phase = Phase::Holding;
                                below.elapsed = 0;
                            }
                            below.pos = dest;
                            (dest, below.shot.bypass_bounds, false)
                        }
                        None => (self.follow_out, false, false),
                    };
                    self.sync_shot_zoom(None);
                    return out;
                }
            }
        }
        (self.follow_out, false, false)
    }

    // -------------------------------------------------------------------------- re-evaluate

    /// Re-runs bounds, shot position (frozen), quantization and shake for the current tick
    /// after an immediate command. No time advances and no trace record is pushed.
    fn reevaluate(&mut self) {
        self.ensure_runtime();
        let count = zoom_step_count(&self.last_view, self.config.zoom.max_ratio);
        let zview = self.last_view.zoomed(self.zoom.current.min(count));
        self.last_zview = zview;
        self.update_limits(&zview);
        let (pre, bypass, by_cut) = self.frozen_shot_centre();
        let pre = if pre.is_finite() {
            pre
        } else {
            self.unquantized
        };
        // Showing where a shot's cut lands moves the centre at once: that is a cut, so the
        // interpolation history is reset (as when the next step completes the cut) and no
        // sample pans from the old centre. A centre that does not move keeps the history.
        if by_cut {
            self.reset_shake_hold();
            if pre != self.unquantized {
                self.center_cut = true;
            }
        }
        self.unquantized = pre;
        let tick = self.last_tick.unwrap_or(0);
        let prefs = self.last_prefs;
        let pose = self.output(tick, &zview, &prefs, pre, bypass);
        self.set_pose(pose);
    }

    /// The unquantized centre and bypass flag a re-evaluation shows, without advancing time:
    /// the follow when no shot is shown, else the top shot's frozen position. The third value
    /// says whether the centre is where a shot's cut lands (see below), so the caller can
    /// treat the move to it as a cut.
    ///
    /// A top whose current move arrives by cut (an entry or exit that the next step completes
    /// at once, judged with the last step's preferences) shows where that cut lands: the
    /// shot's own point for an entry, the shot below or the follow for an exit. So the frame
    /// between the command and the next step never shows a place the next step jumps away
    /// from (for example a `ReleaseShot` queued before a `Cut`: the frame shows the player,
    /// not the released shot). An easing or springing move shows its frozen position, where
    /// the next step continues from.
    fn frozen_shot_centre(&mut self) -> (Vec2, bool, bool) {
        let prefs = self.last_prefs;
        let Some(top) = self.shots.len().checked_sub(1) else {
            return (self.follow_out, false, false);
        };
        let st = self.shots[top];
        match st.phase {
            Phase::Pending => (self.follow_out, false, false),
            Phase::Entering if moves_by_cut(reduce(st.shot.enter, st.shot.reduced, &prefs)) => {
                (self.shot_target(top, &[]), st.shot.bypass_bounds, true)
            }
            Phase::Exiting if moves_by_cut(reduce(st.shot.exit, st.shot.reduced, &prefs)) => {
                match top.checked_sub(1) {
                    Some(below) => (
                        self.shot_target(below, &[]),
                        self.shots[below].shot.bypass_bounds,
                        true,
                    ),
                    None => (self.follow_out, false, true),
                }
            }
            Phase::Entering | Phase::Holding | Phase::Exiting => {
                (st.pos, st.shot.bypass_bounds, false)
            }
        }
    }

    /// Stores the pose of a step or re-evaluation. After a follow cut (`Cut`) or a centre cut
    /// (a shot cut, or a bounds cut that changed the rect) the interpolation history is reset
    /// to the new pose, so `previous == current` and [`sample`](Self::sample) does not pan
    /// across the jump. Only a follow cut also resets the focus and lead history.
    fn set_pose(&mut self, pose: CameraPose) {
        self.curr = pose;
        if self.cut_this_step || self.center_cut {
            self.prev = pose;
        }
        if self.cut_this_step {
            self.prev_focus_s = self.focus_s;
            self.prev_l = self.lead.l;
        }
        self.cut_this_step = false;
        self.center_cut = false;
    }

    // ------------------------------------------------------------------------------- output

    fn moving_grid(&self, zview: &ViewInfo) -> f32 {
        let n = zview.texels_per_px() as f32;
        match self.config.quantize.moving {
            MovingQuantize::WholePx => 1.0,
            MovingQuantize::SceneTexel => n,
            MovingQuantize::SubPixel => {
                if zview.texel_upscale.is_some() {
                    SUBPIXEL_GRID as f32
                } else {
                    n
                }
            }
        }
    }

    fn rest_grid(&self, zview: &ViewInfo) -> f32 {
        match self.config.quantize.rest_quantum_px {
            Some(q) => 1.0 / q,
            None => zview.texels_per_px() as f32,
        }
    }

    fn target_phase(&self) -> bool {
        self.config.interpolate
            && self.config.follow.mode == FollowMode::Lock
            && self.shots.is_empty()
    }

    /// Lock + interpolate centre for screen focus `s` and lead `l` (axes with a dead zone use
    /// `fallback` on the scene-texel grid). Returns `(centre, room_zero)`.
    fn target_phase_center(&self, s: Vec2, l: Vec2, fallback: Vec2, n: f32) -> (Vec2, [bool; 2]) {
        let f = self.config.follow;
        let mut c = Vec2::ZERO;
        let mut room0 = [false; 2];
        for a in 0..2 {
            let raw = if f.dead_zone[a] == 0.0 {
                packer_snap(s[a], n) + grid_round(l[a], n) + grid_round(f.offset[a], n)
            } else {
                grid_round(fallback[a], n)
            };
            let (v, z) = match self.limits {
                Some(lim) => lim.axis(a).clamp_snapped(raw, n),
                None => (raw, false),
            };
            c[a] = v;
            room0[a] = z;
        }
        (c, room0)
    }

    /// S10-S13: soft band, quantization, shake, pose.
    fn output(
        &mut self,
        tick: u64,
        zview: &ViewInfo,
        prefs: &CameraMotionPrefs,
        pre: Vec2,
        bypass: bool,
    ) -> CameraPose {
        let limits = if bypass { None } else { self.limits };
        let n = zview.texels_per_px() as f32;
        // S11 (with S10 inside).
        let (c, room0) = if self.target_phase() {
            self.target_phase_center(self.focus_s, self.lead.l, pre, n)
        } else {
            let g = if self.settled {
                self.rest_grid(zview)
            } else {
                self.moving_grid(zview)
            };
            let band = self.config.bounds.soft_band_px;
            let mut c = Vec2::ZERO;
            let mut room0 = [false; 2];
            for a in 0..2 {
                let (v, z) = match limits {
                    Some(lim) => {
                        let al = lim.axis(a);
                        al.quantize(al.band(pre[a], band), g)
                    }
                    None => (grid_round(pre[a], g), false),
                };
                c[a] = v;
                room0[a] = z;
            }
            (c, room0)
        };
        // Last guard after quantization: a finite centre can still overflow on the grid (for
        // example `|v| · 256 > f32::MAX` on the SubPixel grid); hold the previous centre.
        let c = if c.is_finite() { c } else { self.curr.center };
        // S12. Shake.
        let sc = self.config.shake;
        if self.cut_this_step || self.center_cut {
            self.reset_shake_hold();
        }
        if prefs.shake == ShakeLevel::Off {
            // Equivalent mutant: `Off` evaluates `raw = 0` below, and `bound_shake` (`|prev_b| <=
            // |raw|`) / the unbounded arm already write `0` to both `last_*_shake` fields.
            self.reset_shake_hold();
        }
        let raw = if prefs.shake == ShakeLevel::Off {
            IVec2::ZERO
        } else {
            self.shake
                .evaluate(tick, prefs.shake, sc.quantum_px, sc.cap_px)
        };
        let s = match limits {
            Some(lim) => {
                let (c_lo, c_hi) = self.shake_center_span(zview, c, lim);
                bound_shake(
                    raw,
                    c,
                    c_lo,
                    c_hi,
                    room0,
                    lim,
                    &sc,
                    &mut self.last_raw_shake,
                    &mut self.last_bounded_shake,
                )
            }
            None => {
                self.last_raw_shake = raw;
                self.last_bounded_shake = raw;
                raw
            }
        };
        // S13. Pose.
        let hq = finite_height(grid_round(self.hz, SUBPIXEL_GRID as f32), c.y);
        CameraPose {
            focus: self.focus3,
            look_at: Vec3::new(c.x, c.y + hq, hq),
            center: c,
            shake: s,
            shake_quantum: sc.quantum_px,
            zoom_steps: self.zoom.current,
            lead: self.lead.l,
            shot: self.shots.last().map(|st| st.shot.id),
        }
    }

    /// Interpolated pose between the last two steps at `alpha` (the extract's
    /// `Time::fixed_alpha()`). Without `interpolate` it is [`pose`](Self::pose).
    ///
    /// - Lock with no shot: the current centre when neither the focus nor the lead moved (and
    ///   either there is no dead zone or the centre did not move), else the target-phase snap of
    ///   the lerped focus (`packer_snap` on the scene texel grid), so a locked interpolated
    ///   sprite keeps its on-screen texel without 1-texel tie flicker at rest or on a stationary
    ///   axis.
    /// - Otherwise: the current centre when the centre did not move (so a camera at rest keeps
    ///   its rest snap), else the lerped centre on the moving grid, clamped per axis to the
    ///   current bounds limits exactly as the step's quantization does (no limits under a shot
    ///   with `bypass_bounds`). A frame therefore never shows outside the level, even when the
    ///   previous pose was clamped to other bounds.
    ///
    /// Per-axis interpolation is endpoint-exact and monotonic in `alpha`, so stationary
    /// half-texel coordinates never dip one ulp below a snap tie. After a cut (`Cut`, a shot
    /// that enters, exits or is revealed by cut, or a bounds cut that changed the rect)
    /// `previous == current`, so no frame pans across the jump. Shake, zoom steps and the shot
    /// come from the current pose and are never lerped. Every field is finite: a lerp or grid
    /// value that overflows falls back to the current pose's value.
    pub fn sample(&self, alpha: f32) -> CameraPose {
        if !self.config.interpolate {
            return self.curr;
        }
        let a = alpha.clamp(0.0, 1.0);
        if a.is_nan() {
            return self.curr;
        }
        let zview = self.last_zview;
        let n = zview.texels_per_px() as f32;
        let l = sample_lerp_vec2(self.prev_l, self.lead.l, a);
        let l = if l.is_finite() { l } else { self.lead.l };
        let c = if self.target_phase() {
            if self.prev_focus_s == self.focus_s
                && self.prev_l == self.lead.l
                && (self.config.follow.dead_zone == Vec2::ZERO
                    || self.prev.center == self.curr.center)
            {
                self.curr.center
            } else {
                let s = sample_lerp_vec2(self.prev_focus_s, self.focus_s, a);
                let fallback = sample_lerp_vec2(self.prev.center, self.curr.center, a);
                self.target_phase_center(s, l, fallback, n).0
            }
        } else if self.prev.center == self.curr.center {
            self.curr.center
        } else {
            let p = sample_lerp_vec2(self.prev.center, self.curr.center, a);
            let g = self.moving_grid(&zview);
            let bypass = self
                .shots
                .last()
                .is_some_and(|s| s.phase != Phase::Pending && s.shot.bypass_bounds);
            let limits = if bypass { None } else { self.limits };
            let mut c = Vec2::ZERO;
            for ax in 0..2 {
                c[ax] = match limits {
                    Some(lim) => lim.axis(ax).quantize(p[ax], g).0,
                    None => grid_round(p[ax], g),
                };
            }
            c
        };
        let c = if c.is_finite() { c } else { self.curr.center };
        let hz = sample_lerp_f32(self.prev.look_at.z, self.curr.look_at.z, a);
        let hq = finite_height(grid_round(hz, SUBPIXEL_GRID as f32), c.y);
        let focus = sample_lerp_vec3(self.prev.focus, self.curr.focus, a);
        CameraPose {
            focus: if focus.is_finite() {
                focus
            } else {
                self.curr.focus
            },
            look_at: Vec3::new(c.x, c.y + hq, hq),
            center: c,
            lead: l,
            ..self.curr
        }
    }
}

impl CameraRig {
    /// Quantized centre span `[c_lo, c_hi]` that [`sample`](Self::sample) can visit across
    /// `alpha in [0, 1]` for the step finishing at `c`.
    ///
    /// Returns `(c, c)` when `interpolate` is off, after a follow `Cut`, or after a centre cut
    /// outside [`target_phase`](Self::target_phase). Because [`sample`](Self::sample) uses the
    /// endpoint-exact monotonic `sample_lerp_f32` helper (`[min(p, q), max(p, q)]`), exact
    /// `[min, max]` endpoint spans cover every `alpha` without epsilon widening. On
    /// `target_phase`, `set_pose` resets `prev` (`prev.center = c`) on a `center_cut` without
    /// resetting `prev_focus_s` or `prev_l`, so `dead_zone == 0` axes keep their focus/lead span
    /// while `dead_zone != 0` axes start from `c`.
    fn shake_center_span(&self, zview: &ViewInfo, c: Vec2, limits: Limits) -> (Vec2, Vec2) {
        if !self.config.interpolate
            || self.cut_this_step
            || (self.center_cut && !self.target_phase())
            || !self.prev.center.is_finite()
        {
            return (c, c);
        }
        let n = zview.texels_per_px() as f32;
        if self.target_phase() {
            let f = self.config.follow;
            let mut lo = c;
            let mut hi = c;
            for a in 0..2 {
                let (lo_raw, hi_raw) = if f.dead_zone[a] == 0.0
                    && self.prev_focus_s[a].is_finite()
                    && self.prev_l[a].is_finite()
                {
                    let (s_lo, s_hi) = (
                        self.prev_focus_s[a].min(self.focus_s[a]),
                        self.prev_focus_s[a].max(self.focus_s[a]),
                    );
                    let (l_lo, l_hi) = (
                        self.prev_l[a].min(self.lead.l[a]),
                        self.prev_l[a].max(self.lead.l[a]),
                    );
                    let off = grid_round(f.offset[a], n);
                    (
                        packer_snap(s_lo, n) + grid_round(l_lo, n) + off,
                        packer_snap(s_hi, n) + grid_round(l_hi, n) + off,
                    )
                } else {
                    let p0 = if self.center_cut {
                        c[a]
                    } else {
                        self.prev.center[a]
                    };
                    let (p_lo, p_hi) = (p0.min(c[a]), p0.max(c[a]));
                    (grid_round(p_lo, n), grid_round(p_hi, n))
                };
                let c0 = limits.axis(a).clamp_snapped(lo_raw, n).0;
                let c1 = limits.axis(a).clamp_snapped(hi_raw, n).0;
                if c0.is_finite() {
                    lo[a] = lo[a].min(c0);
                }
                if c1.is_finite() {
                    hi[a] = hi[a].max(c1);
                }
            }
            (lo, hi)
        } else if self.prev.center == c {
            (c, c)
        } else {
            let g = self.moving_grid(zview);
            let mut lo = c;
            let mut hi = c;
            for a in 0..2 {
                let (p_lo, p_hi) = (self.prev.center[a].min(c[a]), self.prev.center[a].max(c[a]));
                let c0 = limits.axis(a).quantize(p_lo, g).0;
                let c1 = limits.axis(a).quantize(p_hi, g).0;
                if c0.is_finite() {
                    lo[a] = lo[a].min(c0);
                }
                if c1.is_finite() {
                    hi[a] = hi[a].max(c1);
                }
            }
            (lo, hi)
        }
    }
}

/// S12 room rule + `R-HOLD` mirror-flicker guard:
/// - The both-zero `±overrun_px` fallback is decided strictly at the step centre `c`
///   (`center_both_zero`).
/// - Otherwise `overrun_px` is ignored and `(room_lo, room_hi)` is measured from the swept span
///   `[c_lo, c_hi]`: if both span rooms are `0` while `c` has room, shake on that axis is `0` for
///   that tick; else a shake pushing into a `0`-room wall mirrors inward (`(-v).min(room_hi)` or
///   `-(v.min(room_lo))`), and every other case clamps to `[-room_lo, room_hi]`.
/// - `R-HOLD`: while the raw held sum `v` on axis `a` equals `last_raw[a]`, reuse `last_bounded[a]`
///   when `|last_bounded[a]| <= |v|`, keeping it does not leak outside `[-room_lo, room_hi]` (or
///   `[-overrun, overrun]` when `center_both_zero`), and it is not a single-tick `0` from a
///   wall-to-wall swept span (`last_bounded[a] != 0 || v == 0 || center_both_zero`).
#[allow(clippy::too_many_arguments)]
fn bound_shake(
    raw: IVec2,
    c: Vec2,
    c_lo: Vec2,
    c_hi: Vec2,
    room0: [bool; 2],
    lim: Limits,
    sc: &crate::config::ShakeConfig,
    last_raw: &mut IVec2,
    last_bounded: &mut IVec2,
) -> IVec2 {
    let mut out = IVec2::ZERO;
    let q = sc.quantum_px;
    for a in 0..2 {
        let (cen_lo, cen_hi) = if room0[a] {
            (0, 0)
        } else {
            (
                (((c[a] - lim.lo[a]) / q).floor() as i32).max(0),
                (((lim.hi[a] - c[a]) / q).floor() as i32).max(0),
            )
        };
        let center_both_zero = room0[a] || (cen_lo == 0 && cen_hi == 0);
        let (room_lo, room_hi) = if room0[a] {
            (0, 0)
        } else {
            (
                (((c_lo[a] - lim.lo[a]) / q).floor() as i32).max(0),
                (((lim.hi[a] - c_hi[a]) / q).floor() as i32).max(0),
            )
        };
        let v = raw[a];
        let prev_b = last_bounded[a];
        let prev_leaks = if center_both_zero {
            prev_b < -sc.overrun_px[a] || prev_b > sc.overrun_px[a]
        } else {
            prev_b < -room_lo || prev_b > room_hi
        };
        let can_reuse = v == last_raw[a]
            && !prev_leaks
            && prev_b.unsigned_abs() <= v.unsigned_abs()
            && (prev_b != 0 || v == 0 || center_both_zero);
        let bounded = if can_reuse {
            prev_b
        } else if center_both_zero {
            v.clamp(-sc.overrun_px[a], sc.overrun_px[a])
        } else if room_lo == 0 && room_hi == 0 {
            0
        } else if room_lo == 0 && v < 0 {
            v.saturating_neg().min(room_hi)
        } else if room_hi == 0 && v > 0 {
            -(v.min(room_lo))
        } else {
            v.clamp(-room_lo, room_hi)
        };
        last_raw[a] = v;
        last_bounded[a] = bounded;
        out[a] = bounded;
    }
    out
}

/// Whether a command stamped `at_tick` is due now, given the tick of the last step: an
/// unstamped command always is, a stamped one once a step at or after its stamp has run.
fn due_now(at_tick: Option<u64>, last_tick: Option<u64>) -> bool {
    at_tick.is_none_or(|t| last_tick.is_some_and(|l| t <= l))
}

/// Queued commands that a due immediate command does not overtake once the rig has stepped
/// (see [`CameraRig::command`]): they depend on neither the step's tick nor its view, only on
/// the preferences, which a stepped rig has.
fn applies_before_immediate(c: &CameraCommand) -> bool {
    matches!(
        c,
        CameraCommand::SetBounds { .. }
            | CameraCommand::PushShot(_)
            | CameraCommand::ReleaseShot(_)
    )
}

/// Whether a shot's zoom may apply under `prefs`: zoom steps are on, and the shot is not a
/// `PanOnly` shot shown without sweeps.
fn shot_zoom_allowed(shot: &Shot, prefs: &CameraMotionPrefs) -> bool {
    prefs.zoom && !(!prefs.sweeps && shot.reduced == ShotReduced::PanOnly)
}

/// The quantized height `hq` of a pose whose plane centre has `y`, or 0 when `hq` or the
/// look-at `y + hq` is not finite (only for heights beyond about 1.3e36 world px). Keeps
/// `center == (look_at.x, look_at.y − look_at.z)` and every pose field finite.
fn finite_height(hq: f32, y: f32) -> f32 {
    if hq.is_finite() && (y + hq).is_finite() {
        hq
    } else {
        0.0
    }
}

/// Whether a shot can be framed: its `Point` focus, its offset and the framed point
/// `(X, Y − H) + offset` are finite (`Target` and `Blend` foci are validated per tick).
fn shot_is_finite(shot: &Shot) -> bool {
    if !shot.offset.is_finite() {
        return false;
    }
    match shot.focus {
        ShotFocus::Point(p) => {
            p.is_finite() && (Vec2::new(p.x, p.y - p.z) + shot.offset).is_finite()
        }
        ShotFocus::Target(_) | ShotFocus::Blend => true,
    }
}

/// Endpoint-exact, monotonic scalar linear interpolation on `a in [0, 1]` using only ADR-0009
/// §12 arithmetic (`+ - *`, `min`, `max` and [`clamp_f`]).
///
/// `glam::Vec2::lerp` evaluates `p * (1 - a) + q * a`, which can round one ulp below `p` when
/// `p == q` (for example `320.5` at `a = 1 / 6` becomes `320.49997`, flipping [`packer_snap`]
/// by one scene texel) and can lose monotonicity across a half-texel tie when `p != q`.
fn sample_lerp_f32(p: f32, q: f32, a: f32) -> f32 {
    if p == q || a <= 0.0 {
        return p;
    }
    if a >= 1.0 {
        return q;
    }
    let d = q - p;
    let raw = if d.is_finite() {
        p + d * a
    } else {
        p * (1.0 - a) + q * a
    };
    clamp_f(raw, p.min(q), p.max(q))
}

fn sample_lerp_vec2(p: Vec2, q: Vec2, a: f32) -> Vec2 {
    Vec2::new(sample_lerp_f32(p.x, q.x, a), sample_lerp_f32(p.y, q.y, a))
}

fn sample_lerp_vec3(p: Vec3, q: Vec3, a: f32) -> Vec3 {
    Vec3::new(
        sample_lerp_f32(p.x, q.x, a),
        sample_lerp_f32(p.y, q.y, a),
        sample_lerp_f32(p.z, q.z, a),
    )
}

/// Dead zone of half extent `dz` around the follow state `x`: `x` inside, else
/// `desired ∓ dz` (exactly `desired` when `dz` is 0).
fn dead_zone(desired: f32, x: f32, dz: f32) -> f32 {
    let d = desired - x;
    if d.abs() <= dz {
        x
    } else if d > 0.0 {
        desired - dz
    } else {
        desired + dz
    }
}
