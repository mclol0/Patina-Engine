//! Deterministic replays: a recorded stream of per-tick inputs and commands, replayed through
//! a fresh rig, reproduces the same [`CameraTrace`]. The data is generic numbers only.
//!
//! File form (`*.jsonl`, written by tools with their own JSON library): line 1 is the
//! [`ReplayHeader`], then one [`ReplayEvent`] per line. The expected trace is a sibling
//! `*.trace` file in [`CameraTrace::to_text`] form.
//!
//! How non-finite values are recorded (JSON has no NaN or infinity) is documented on the
//! public [`RecordedRig`] and [`ReplayLog`] types, because this module's own docs are not part
//! of the published API docs.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::command::{
    CameraCommand, RumbleEvent, RumblePreset, Shot, ShotFocus, ShotMove, StampedCommand,
    ZoomRequest, ZoomStop,
};
use crate::config::{
    BoundsConfig, CameraRigConfig, Engage, FocusMode, FollowConfig, FollowMode, LookaheadConfig,
    QuantizeConfig, ShakeConfig, ZoomConfig,
};
use crate::input::{CameraTarget, RigInput, RigInputRecord};
use crate::pose::CameraPose;
use crate::rig::CameraRig;
use crate::trace::CameraTrace;

/// Value of [`ReplayHeader::format`].
pub const REPLAY_FORMAT: &str = "patina-camera-replay";
/// Current [`ReplayHeader::version`].
pub const REPLAY_VERSION: u32 = 1;

/// First line of a replay file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayHeader {
    /// Always [`REPLAY_FORMAT`].
    pub format: String,
    /// Always [`REPLAY_VERSION`] for this release.
    pub version: u32,
    /// The rig configuration at creation (sanitized).
    pub config: CameraRigConfig,
}

impl ReplayHeader {
    /// Header for a rig created with `config`.
    pub fn new(config: &CameraRigConfig) -> Self {
        Self {
            format: REPLAY_FORMAT.to_owned(),
            version: REPLAY_VERSION,
            config: config.sanitized(),
        }
    }

    /// Whether this release can replay the header's format and version.
    pub fn is_supported(&self) -> bool {
        self.format == REPLAY_FORMAT && self.version == REPLAY_VERSION
    }
}

/// One recorded rig call, in call order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ReplayEvent {
    /// [`CameraRig::step`] with this input.
    Step(RigInputRecord),
    /// [`CameraRig::command`] with this command.
    Command(StampedCommand),
}

/// A whole recording.
///
/// JSON has no NaN or infinity, so only a log whose values are all finite can be written as
/// JSON lines and read back. Every log a [`RecordedRig`] records is finite (see
/// "Non-finite values" on [`RecordedRig`]); a log built by hand must hold finite values too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayLog {
    /// Format, version and initial configuration.
    pub header: ReplayHeader,
    /// Calls in order.
    pub events: Vec<ReplayEvent>,
}

impl ReplayLog {
    /// An empty log for a rig created with `config`.
    pub fn new(config: &CameraRigConfig) -> Self {
        Self {
            header: ReplayHeader::new(config),
            events: Vec::new(),
        }
    }

    /// Number of recorded steps.
    pub fn step_count(&self) -> usize {
        self.events
            .iter()
            .filter(|e| matches!(e, ReplayEvent::Step(_)))
            .count()
    }

    /// Replays the log ([`replay`]).
    pub fn replay(&self) -> CameraTrace {
        replay(&self.header.config, &self.events)
    }
}

/// Replays `events` through a fresh rig created with `config`, tracing every step.
pub fn replay(config: &CameraRigConfig, events: &[ReplayEvent]) -> CameraTrace {
    let steps = events
        .iter()
        .filter(|e| matches!(e, ReplayEvent::Step(_)))
        .count();
    let mut rig = CameraRig::new(config.clone());
    rig.enable_trace(steps);
    for e in events {
        match e {
            ReplayEvent::Step(r) => {
                rig.step(&r.as_input());
            }
            ReplayEvent::Command(c) => rig.command(c.clone()),
        }
    }
    rig.trace().cloned().unwrap_or_default()
}

/// A rig that records every `step` and `command` into a [`ReplayLog`].
///
/// # Non-finite values
///
/// JSON has no NaN or infinity (`serde_json` writes them as `null`, which does not read back
/// into an `f32`). The recorder therefore records every value the rig rejects or replaces for
/// being non-finite in a canonical finite form that the rig treats exactly the same way, so a
/// session that fed the rig NaN or infinity can still be saved as JSON lines and replays to
/// the same trace:
///
/// - an invalid target (non-finite position, screen point or weight) is recorded as a target
///   at `(0, f32::MAX, −f32::MAX)` with no screen point: still invalid, because its framed
///   point `(X, Y − H)` overflows; a non-finite velocity hint is recorded as `None`;
/// - a `Cut` with a non-finite focus is recorded with focus `(0, f32::MAX, −f32::MAX)`, which
///   the rig ignores the same way;
/// - a shot with a non-finite point or offset is recorded with that point and a zero offset
///   (dropped the same way); a non-finite spring `omega` as `0` (both move by cut); a
///   non-finite zoom ratio as `1` (both resolve to step 0);
/// - a rumble's non-finite trauma or preset values as `0` (dropped or zeroed the same way);
///   a bounds rect with a non-finite corner as `None`; a `Configure` with a non-finite value
///   as its [`sanitized`](CameraRigConfig::sanitized) form.
///
/// Finite values are recorded unchanged, so the bytes of a finite recording are the same as
/// before and version 1 files stay readable. Only diagnostics can tell the difference (for
/// example `RigStats::last_zoom` shows the recorded ratio). A [`ReplayLog`] built by hand must
/// hold finite values to be written as JSON.
#[derive(Debug, Clone)]
pub struct RecordedRig {
    rig: CameraRig,
    log: ReplayLog,
}

impl RecordedRig {
    /// A recorded rig created with `config`.
    pub fn new(config: CameraRigConfig) -> Self {
        let log = ReplayLog::new(&config);
        Self {
            rig: CameraRig::new(config),
            log,
        }
    }

    /// Records (in canonical form), then forwards to [`CameraRig::command`].
    pub fn command(&mut self, c: StampedCommand) {
        self.log.events.push(ReplayEvent::Command(StampedCommand {
            at_tick: c.at_tick,
            command: canonical_command(&c.command),
        }));
        self.rig.command(c);
    }

    /// Records (in canonical form), then forwards to [`CameraRig::step`].
    pub fn step(&mut self, input: &RigInput<'_>) -> CameraPose {
        let mut record = RigInputRecord::from_input(input);
        for t in &mut record.targets {
            *t = canonical_target(*t);
        }
        self.log.events.push(ReplayEvent::Step(record));
        self.rig.step(input)
    }

    /// Starts the rig's trace (does not affect poses, so it is not recorded).
    pub fn enable_trace(&mut self, capacity: usize) {
        self.rig.enable_trace(capacity);
    }

    /// The rig (read-only: every mutation must go through the recorder).
    pub fn rig(&self) -> &CameraRig {
        &self.rig
    }

    /// The log so far.
    pub fn log(&self) -> &ReplayLog {
        &self.log
    }

    /// The log, consuming the recorder.
    pub fn into_log(self) -> ReplayLog {
        self.log
    }
}

/// A finite lighting-space point whose framed point `(X, Y − H)` overflows to infinity. The
/// rig treats a target, cut focus or shot point at it exactly like a non-finite one (an
/// invalid target, an ignored cut, a dropped shot), and JSON can store it.
const UNFRAMEABLE: Vec3 = Vec3::new(0.0, f32::MAX, -f32::MAX);

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn finite_vec_or_zero(v: Vec2) -> Vec2 {
    Vec2::new(finite_or(v.x, 0.0), finite_or(v.y, 0.0))
}

/// The recorded form of a target. The rig reads an invalid target only through
/// `is_valid`, so every invalid target is recorded as the same finite, invalid one; a valid
/// target's non-finite velocity hint is filtered by the rig, so it is recorded as `None`.
fn canonical_target(t: CameraTarget) -> CameraTarget {
    if !t.is_valid() {
        return CameraTarget {
            position: UNFRAMEABLE,
            screen: None,
            weight: 1.0,
            velocity_hint: None,
            step_started: false,
        };
    }
    CameraTarget {
        velocity_hint: t.velocity_hint.filter(|v| v.is_finite()),
        ..t
    }
}

/// The recorded form of a command (identical when every value is finite).
fn canonical_command(c: &CameraCommand) -> CameraCommand {
    match c {
        CameraCommand::Cut { focus } if !focus.is_finite() => {
            CameraCommand::Cut { focus: UNFRAMEABLE }
        }
        CameraCommand::PushShot(shot) => CameraCommand::PushShot(canonical_shot(*shot)),
        CameraCommand::Rumble(ev) => CameraCommand::Rumble(RumbleEvent {
            preset: canonical_rumble(ev.preset),
            trauma: finite_or(ev.trauma, 0.0),
            seed: ev.seed,
        }),
        CameraCommand::RumbleFloor { trauma, preset } => CameraCommand::RumbleFloor {
            trauma: finite_or(*trauma, 0.0),
            preset: canonical_rumble(*preset),
        },
        CameraCommand::Zoom(req) => CameraCommand::Zoom(canonical_zoom(*req)),
        CameraCommand::SetBounds { rect, transition } => CameraCommand::SetBounds {
            rect: rect.filter(|(a, b)| a.is_finite() && b.is_finite()),
            transition: *transition,
        },
        CameraCommand::Configure(config) if !config_is_finite(config) => {
            CameraCommand::Configure(Box::new(config.sanitized()))
        }
        other => other.clone(),
    }
}

/// A shot with a non-finite point or offset is dropped by the rig; it is recorded with the
/// unframeable point and a zero offset, which the rig drops the same way.
fn canonical_shot(shot: Shot) -> Shot {
    let point_bad = matches!(shot.focus, ShotFocus::Point(p) if !p.is_finite());
    let (focus, offset) = if point_bad || !shot.offset.is_finite() {
        (ShotFocus::Point(UNFRAMEABLE), Vec2::ZERO)
    } else {
        (shot.focus, shot.offset)
    };
    Shot {
        focus,
        offset,
        enter: canonical_move(shot.enter),
        exit: canonical_move(shot.exit),
        zoom: shot.zoom.map(canonical_zoom),
        ..shot
    }
}

/// A spring with a non-finite `omega` moves by cut, like `omega` 0.
fn canonical_move(m: ShotMove) -> ShotMove {
    match m {
        ShotMove::Spring { omega } if !omega.is_finite() => ShotMove::Spring { omega: 0.0 },
        other => other,
    }
}

/// A non-finite zoom ratio resolves to step 0, like ratio 1.
fn canonical_zoom(req: ZoomRequest) -> ZoomRequest {
    match req.stop {
        ZoomStop::Ratio(r) if !r.is_finite() => ZoomRequest {
            stop: ZoomStop::Ratio(1.0),
            ..req
        },
        _ => req,
    }
}

/// `RumblePreset::sanitized` turns non-finite values into 0, so 0 is recorded.
fn canonical_rumble(p: RumblePreset) -> RumblePreset {
    RumblePreset {
        max_offset_px: finite_vec_or_zero(p.max_offset_px),
        decay_per_tick: finite_or(p.decay_per_tick, 0.0),
        bias: finite_vec_or_zero(p.bias),
        ..p
    }
}

/// Whether every float of `c` is finite (destructured field by field, so a new field must be
/// added here to compile).
fn config_is_finite(c: &CameraRigConfig) -> bool {
    let CameraRigConfig {
        step_secs,
        focus,
        follow,
        lookahead,
        shake,
        bounds,
        quantize,
        zoom,
        interpolate: _,
    } = c;
    let focus_ok = match focus {
        FocusMode::Primary => true,
        FocusMode::Blend {
            keep_primary_inside,
        } => keep_primary_inside.is_none_or(f32::is_finite),
    };
    let FollowConfig {
        mode,
        dead_zone,
        max_speed,
        offset,
    } = follow;
    let follow_ok = match mode {
        FollowMode::Lock => true,
        FollowMode::Spring { omega } => omega.is_finite(),
    } && dead_zone.is_finite()
        && max_speed.is_none_or(f32::is_finite)
        && offset.is_finite();
    let LookaheadConfig {
        enabled: _,
        lead_ticks,
        max_lead,
        engage,
        gap_hold_ticks: _,
        max_slew,
        omega,
        stop: _,
    } = lookahead;
    let lead_ok = lead_ticks.is_finite()
        && max_lead.is_finite()
        && max_slew.is_finite()
        && omega.is_finite()
        && match engage {
            Engage::Steps { .. } => true,
            Engage::Speed { min, ticks: _ } => min.is_finite(),
        };
    let ShakeConfig {
        quantum_px,
        cap_px: _,
        overrun_px: _,
        max_starts_per_s: _,
    } = shake;
    let BoundsConfig {
        soft_band_px,
        extents: _,
    } = bounds;
    let QuantizeConfig {
        rest_quantum_px,
        moving: _,
    } = quantize;
    let ZoomConfig {
        max_ratio,
        ticks_per_step: _,
    } = zoom;
    step_secs.is_finite()
        && focus_ok
        && follow_ok
        && lead_ok
        && quantum_px.is_finite()
        && soft_band_px.is_finite()
        && rest_quantum_px.is_none_or(f32::is_finite)
        && max_ratio.is_finite()
}
