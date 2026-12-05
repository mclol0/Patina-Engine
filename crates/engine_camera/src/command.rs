//! Commands: cuts, shots, shakes, zoom, bounds, view and configuration changes.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::config::CameraRigConfig;
use crate::input::ViewInfo;
use crate::{MAX_KICK_LEN, MIN_KICK_HOLD_TICKS, MIN_RUMBLE_STEP_TICKS};

/// Identifier of a [`Shot`] (chosen by the game).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct ShotId(pub u32);

/// A command, optionally stamped with the fixed tick it applies at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StampedCommand {
    /// `None`: apply at the next step (immediate commands apply at once). `Some(t)`: apply at
    /// the first step whose tick is `>= t`.
    pub at_tick: Option<u64>,
    /// The command.
    pub command: CameraCommand,
}

impl StampedCommand {
    /// Unstamped command.
    pub fn now(command: CameraCommand) -> Self {
        Self {
            at_tick: None,
            command,
        }
    }

    /// Command stamped for `tick`.
    pub fn at(tick: u64, command: CameraCommand) -> Self {
        Self {
            at_tick: Some(tick),
            command,
        }
    }
}

/// Everything a game can ask the rig to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum CameraCommand {
    /// Teleport the follow to `focus` (X, Y, H): resets spring, lead, velocity and the
    /// interpolation history. Shots, shakes, blends and zoom are untouched. Immediate. A focus
    /// that is not finite, or whose framed point `(X, Y − H) + offset` overflows, is ignored
    /// (the current pose is still re-evaluated).
    Cut {
        /// Raw target-space focus (the follow offset is added).
        focus: Vec3,
    },
    /// Push a shot on the priority stack. Queued until the next step, but applied before a
    /// later due immediate command once the rig has stepped (a rig that has never stepped has
    /// no motion preferences yet, so it waits for the first step; see
    /// [`CameraRig::command`](crate::CameraRig::command)).
    PushShot(Shot),
    /// Release a shot (the top shot exits; another is removed; unknown ids are ignored).
    /// Queued until the next step, but applied before a later due immediate command once the
    /// rig has stepped, so a `ReleaseShot` followed by a `Cut` returns to the cut position:
    /// with an exit by cut the frame right after the `Cut` already shows the follow, not the
    /// released shot.
    ReleaseShot(ShotId),
    /// Start an authored kick.
    Kick(KickEvent),
    /// Start a decaying rumble.
    Rumble(RumbleEvent),
    /// Keep a non-decaying rumble alive for this tick (send it every tick).
    RumbleFloor {
        /// Trauma for this tick (the maximum of the tick's requests is used).
        trauma: f32,
        /// Rumble shape.
        preset: RumblePreset,
    },
    /// Request a zoom stop.
    Zoom(ZoomRequest),
    /// Return to zoom step 0.
    ZoomReset {
        /// How to walk back.
        mode: ZoomMode,
    },
    /// Replace the bounds rect `(min, max)` (`None` = unbounded). Immediate when `Cut`. A
    /// queued `Blend` is applied before a later due immediate command (before the rig's first
    /// step, a later `SetBounds { Cut }` removes it instead), so a later `SetBounds { Cut }`
    /// always wins over an earlier blend.
    SetBounds {
        /// New rect.
        rect: Option<(Vec2, Vec2)>,
        /// Cut or blend.
        transition: BoundsTransition,
    },
    /// The view changed (resize): re-clamps the current pose at once, without a cut.
    /// A step's `RigInput::view` stays authoritative for that step. Immediate.
    SetView(ViewInfo),
    /// Replace the configuration (sanitized) at the next step; recorded in replays.
    Configure(Box<CameraRigConfig>),
}

impl CameraCommand {
    /// Whether [`CameraRig::command`](crate::CameraRig::command) applies it at once when due.
    pub fn is_immediate(&self) -> bool {
        matches!(
            self,
            Self::Cut { .. }
                | Self::SetView(_)
                | Self::SetBounds {
                    transition: BoundsTransition::Cut,
                    ..
                }
        )
    }
}

/// An authored kick: per-axis sequences of whole quanta, each value held `hold_ticks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KickPreset {
    /// X sequence (truncated to [`MAX_KICK_LEN`]).
    pub x: Vec<i8>,
    /// Y sequence (truncated to [`MAX_KICK_LEN`]).
    pub y: Vec<i8>,
    /// Ticks per value (at least [`MIN_KICK_HOLD_TICKS`]).
    pub hold_ticks: u8,
}

impl Default for KickPreset {
    fn default() -> Self {
        Self {
            x: Vec::new(),
            y: Vec::new(),
            hold_ticks: MIN_KICK_HOLD_TICKS,
        }
    }
}

impl KickPreset {
    /// Sequences truncated to [`MAX_KICK_LEN`], hold at least [`MIN_KICK_HOLD_TICKS`].
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.x.truncate(MAX_KICK_LEN);
        self.y.truncate(MAX_KICK_LEN);
        self.hold_ticks = self.hold_ticks.max(MIN_KICK_HOLD_TICKS);
        self
    }

    /// Largest `|value|` of either sequence.
    pub fn peak(&self) -> i32 {
        self.x
            .iter()
            .chain(self.y.iter())
            .map(|v| i32::from(*v).abs())
            .max()
            .unwrap_or(0)
    }
}

/// A kick request.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KickEvent {
    /// The sequences.
    pub preset: KickPreset,
    /// Negate the x sequence (hit direction).
    pub mirror_x: bool,
}

/// Rumble shape: `offset = max_offset ⊙ bias ⊙ n(seed, axis, knot) · τ^exponent`, rounded at each
/// knot and held `step_ticks`; `τ` decays linearly by `decay_per_tick`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RumblePreset {
    /// Per-axis maximum offset in world px.
    pub max_offset_px: Vec2,
    /// Trauma lost per tick.
    pub decay_per_tick: f32,
    /// Per-axis weight.
    pub bias: Vec2,
    /// Ticks per knot (at least [`MIN_RUMBLE_STEP_TICKS`], a photosensitivity guard).
    pub step_ticks: u8,
    /// Integer trauma exponent (`0` = constant).
    pub exponent: u8,
}

impl Default for RumblePreset {
    fn default() -> Self {
        Self {
            max_offset_px: Vec2::ONE,
            decay_per_tick: 1.0 / 30.0,
            bias: Vec2::ONE,
            step_ticks: MIN_RUMBLE_STEP_TICKS,
            exponent: 1,
        }
    }
}

impl RumblePreset {
    /// Non-finite values replaced, `step_ticks` at least [`MIN_RUMBLE_STEP_TICKS`].
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
        self.max_offset_px = Vec2::new(fin(self.max_offset_px.x), fin(self.max_offset_px.y));
        self.bias = Vec2::new(fin(self.bias.x), fin(self.bias.y));
        self.decay_per_tick = fin(self.decay_per_tick).max(0.0);
        self.step_ticks = self.step_ticks.max(MIN_RUMBLE_STEP_TICKS);
        self
    }
}

/// A rumble request.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RumbleEvent {
    /// Shape.
    pub preset: RumblePreset,
    /// Starting trauma τ₀.
    pub trauma: f32,
    /// Noise seed (from the game, e.g. an event sequence number).
    pub seed: u64,
}

/// A zoom request.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ZoomRequest {
    /// Which allowed step.
    pub stop: ZoomStop,
    /// Cut or stepped.
    pub mode: ZoomMode,
}

/// Zoom stop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ZoomStop {
    /// The allowed `S'` nearest `S · ratio` (ties to the smaller; `ratio <= 1` is step 0).
    Ratio(f32),
    /// The n-th allowed `S'` (clamped to the allowed count; 0 = none).
    Steps(u8),
}

/// How a zoom walks to its stop.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum ZoomMode {
    /// At once.
    #[default]
    Cut,
    /// Through every allowed `S'` in order, each held `ticks_per_step`.
    Stepped {
        /// Ticks per step.
        ticks_per_step: u16,
    },
}

/// How a bounds change takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum BoundsTransition {
    /// At once (also on the current pose). A cut to a different rect resets the interpolation
    /// history, so no frame lerps from the old clamp.
    #[default]
    Cut,
    /// Lerp min and max over `ticks` (a cut under reduced motion or when either rect is `None`).
    /// It starts at the next step, unless a due immediate command arrives first: then it is
    /// applied just before that command (with the last step's preferences), so the immediate
    /// command never runs before it and is never undone by it. A rig that has never stepped
    /// has no preferences yet, so there the blend waits for the first step (with that step's
    /// preferences), and a later `SetBounds { Cut }` removes it from the queue instead.
    Blend {
        /// Blend length.
        ticks: u16,
    },
}

/// A scripted shot on the priority stack. A shot whose `Point` focus or `offset` is not finite
/// (or whose framed point overflows) is dropped at push and counted in
/// `RigStats::commands_dropped`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    /// Identifier (pushing an id that is already on the stack replaces that entry).
    pub id: ShotId,
    /// What the shot frames.
    pub focus: ShotFocus,
    /// Added to the focus (the follow offset is not).
    pub offset: Vec2,
    /// How the shot enters.
    pub enter: ShotMove,
    /// How long it holds.
    pub hold: ShotHold,
    /// How it exits (to the next shot or the live follow).
    pub exit: ShotMove,
    /// Optional zoom while the shot is the shown top: applied when it enters or is revealed
    /// again, and walked back to step 0 when it exits, is released or replaced, or is covered
    /// by a shot without a zoom (a covering shot with a zoom applies its own).
    pub zoom: Option<ZoomRequest>,
    /// Stack priority (higher is on top; equal priority stacks above).
    pub priority: u8,
    /// Reduced-motion behaviour.
    pub reduced: ShotReduced,
    /// Skip the bounds clamp (still quantized; shakes are not room-clamped).
    pub bypass_bounds: bool,
}

/// What a shot frames.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ShotFocus {
    /// A fixed lighting-space point (framed at `(X, Y − H)`).
    Point(Vec3),
    /// `RigInput::targets[i]` (the last valid point is held while it is invalid).
    Target(u16),
    /// The rig's current focus.
    Blend,
}

impl Default for ShotFocus {
    fn default() -> Self {
        Self::Point(Vec3::ZERO)
    }
}

/// How a shot moves in or out.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum ShotMove {
    /// At once. A cut resets the interpolation history: no frame pans across it.
    #[default]
    Cut,
    /// Critically damped spring with `omega` (s⁻¹); done when settled. A non-finite or
    /// non-positive `omega` moves by cut.
    Spring {
        /// ω in s⁻¹.
        omega: f32,
    },
    /// Polynomial ease over exactly `ticks`.
    Ease {
        /// Duration.
        ticks: u16,
        /// Curve.
        curve: EaseCurve,
    },
}

/// Ease curve on `t ∈ [0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EaseCurve {
    /// `t`.
    #[default]
    Linear,
    /// `1 − (1 − t)^power`.
    EaseOut {
        /// Integer power (`0` is treated as `1`, i.e. linear).
        power: u8,
    },
    /// `t² (3 − 2t)`.
    SmoothStep,
}

impl EaseCurve {
    /// Evaluates the curve (repeated multiplication only).
    pub fn eval(self, t: f32) -> f32 {
        match self {
            Self::Linear => t,
            Self::EaseOut { power } => 1.0 - crate::num::int_pow(1.0 - t, power.max(1)),
            Self::SmoothStep => t * t * (3.0 - 2.0 * t),
        }
    }
}

/// How long a shot holds once it arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShotHold {
    /// Exactly `n` ticks, including the arrival tick.
    Ticks(u32),
    /// Until [`CameraCommand::ReleaseShot`].
    #[default]
    UntilReleased,
}

/// Reduced-motion behaviour of a shot (applies when `CameraMotionPrefs::sweeps` is false).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShotReduced {
    /// As authored.
    #[default]
    Keep,
    /// As authored, without its zoom.
    PanOnly,
    /// Enter and exit by cut.
    Cut,
    /// Skip the shot.
    Drop,
}
