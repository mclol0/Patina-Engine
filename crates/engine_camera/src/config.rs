//! Rig configuration: authored data, sanitized on entry (ADR-0009 §2).

use glam::{IVec2, Vec2};
use serde::{Deserialize, Serialize};

use crate::MAX_STARTS_PER_S_CAP;

/// The whole rig configuration. Units: world px, 60 Hz ticks (`step_secs`), ω in s⁻¹,
/// `max_speed` in px/s, lead velocities in px/tick, shake values in whole quanta.
///
/// [`CameraRig::new`](crate::CameraRig::new), [`CameraRig::set_config`](crate::CameraRig::set_config)
/// and [`CameraCommand::Configure`](crate::CameraCommand::Configure) always store the
/// [`sanitized`](Self::sanitized) form; a rig read back with serde sanitizes its configuration
/// on its first command or step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraRigConfig {
    /// Fixed step `h` in seconds. The ECS adapter keeps it equal to `Time::fixed_delta_secs()`.
    pub step_secs: f32,
    /// How the focus point is chosen from the targets.
    pub focus: FocusMode,
    /// Follow (Lock or critically damped spring), dead zone, speed cap and offset.
    pub follow: FollowConfig,
    /// Velocity lookahead (off by default).
    pub lookahead: LookaheadConfig,
    /// Shake quantum, caps, overrun and rate limit.
    pub shake: ShakeConfig,
    /// Soft band and extents of the bounds clamp.
    pub bounds: BoundsConfig,
    /// Rest snap and moving quantization.
    pub quantize: QuantizeConfig,
    /// Integer zoom-step limits.
    pub zoom: ZoomConfig,
    /// Whether [`CameraRig::sample`](crate::CameraRig::sample) interpolates between fixed steps.
    ///
    /// When `true`, step-pose shake is room-limited over the swept centre span across
    /// `alpha ∈ [0, 1]` rather than the step centre alone (except after a follow `Cut`, or a
    /// centre cut outside target phase), so step traces can differ from `false`.
    pub interpolate: bool,
}

impl Default for CameraRigConfig {
    fn default() -> Self {
        Self {
            step_secs: 1.0 / 60.0,
            focus: FocusMode::default(),
            follow: FollowConfig::default(),
            lookahead: LookaheadConfig::default(),
            shake: ShakeConfig::default(),
            bounds: BoundsConfig::default(),
            quantize: QuantizeConfig::default(),
            zoom: ZoomConfig::default(),
            interpolate: false,
        }
    }
}

impl CameraRigConfig {
    /// Classic hard lock: `Lock`, dead zone 0, no lead, `Symmetric` extents, `WholePx` moving
    /// quantization, rest quantum 1 px, no interpolation. With no bounds the centre is
    /// `round(target + offset)`; with bounds it is the clamp-then-round of a symmetric
    /// half-view clamp (centre on levels no larger than the view).
    pub fn hard_lock() -> Self {
        Self {
            follow: FollowConfig {
                mode: FollowMode::Lock,
                dead_zone: Vec2::ZERO,
                ..FollowConfig::default()
            },
            lookahead: LookaheadConfig::disabled(),
            bounds: BoundsConfig {
                soft_band_px: 0.0,
                extents: BoundsExtents::Symmetric,
            },
            quantize: QuantizeConfig {
                rest_quantum_px: Some(1.0),
                moving: MovingQuantize::WholePx,
            },
            interpolate: false,
            ..Self::default()
        }
    }

    /// Lock for games whose sprites are interpolated: `Exact` extents, rest quantum one scene
    /// texel, `SubPixel` moving quantization, interpolation on (the target-phase snap keeps the
    /// locked sprite still on screen; step-pose shake is room-limited over the swept centre span
    /// across `alpha ∈ [0, 1]` except after a follow `Cut`, or a centre cut outside target phase,
    /// so traces can differ from `interpolate: false`).
    pub fn interpolated_lock() -> Self {
        Self {
            follow: FollowConfig {
                mode: FollowMode::Lock,
                ..FollowConfig::default()
            },
            bounds: BoundsConfig {
                soft_band_px: 0.0,
                extents: BoundsExtents::Exact,
            },
            quantize: QuantizeConfig {
                rest_quantum_px: None,
                moving: MovingQuantize::SubPixel,
            },
            interpolate: true,
            ..Self::default()
        }
    }

    /// Every non-finite or out-of-range value replaced by its default or nearest legal value.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        let mut c = self.clone();
        c.step_secs = pos_or(c.step_secs, d.step_secs);
        c.focus = match c.focus {
            FocusMode::Primary => FocusMode::Primary,
            FocusMode::Blend {
                keep_primary_inside,
            } => FocusMode::Blend {
                keep_primary_inside: keep_primary_inside.filter(|f| f.is_finite() && *f >= 0.0),
            },
        };
        c.follow.mode = match c.follow.mode {
            FollowMode::Spring { omega } if omega.is_finite() && omega > 0.0 => {
                FollowMode::Spring { omega }
            }
            _ => FollowMode::Lock,
        };
        c.follow.dead_zone = nonneg_vec(c.follow.dead_zone);
        c.follow.max_speed = c.follow.max_speed.filter(|v| v.is_finite() && *v > 0.0);
        c.follow.offset = finite_vec(c.follow.offset);
        let la = &mut c.lookahead;
        let dla = LookaheadConfig::default();
        la.lead_ticks = nonneg_or(la.lead_ticks, dla.lead_ticks);
        la.max_lead = nonneg_vec(la.max_lead);
        la.max_slew = pos_or(la.max_slew, dla.max_slew);
        la.omega = pos_or(la.omega, dla.omega);
        la.engage = match la.engage {
            Engage::Steps {
                count,
                window_ticks,
            } => Engage::Steps {
                count: count.max(1),
                window_ticks,
            },
            Engage::Speed { min, ticks } => Engage::Speed {
                min: nonneg_or(min, 0.0),
                ticks,
            },
        };
        let s = &mut c.shake;
        // Clamped after rounding: `q · 256` overflows to infinity for `q` beyond about 1.3e36,
        // and an infinite quantum would make `CameraPose::position` NaN.
        s.quantum_px = if s.quantum_px.is_finite() {
            ((s.quantum_px * 256.0).round() / 256.0)
                .clamp(MIN_SHAKE_QUANTUM_PX, MAX_SHAKE_QUANTUM_PX)
        } else {
            1.0
        };
        s.cap_px = s.cap_px.max(IVec2::ZERO);
        s.overrun_px = s.overrun_px.max(IVec2::ZERO);
        s.max_starts_per_s = s.max_starts_per_s.clamp(1, MAX_STARTS_PER_S_CAP);
        c.bounds.soft_band_px = nonneg_or(c.bounds.soft_band_px, 0.0);
        c.quantize.rest_quantum_px = c
            .quantize
            .rest_quantum_px
            .filter(|q| q.is_finite() && *q > 0.0)
            .map(|q| q.clamp(MIN_REST_QUANTUM_PX, MAX_REST_QUANTUM_PX));
        c.zoom.max_ratio = if c.zoom.max_ratio.is_finite() {
            c.zoom.max_ratio.clamp(1.0, 8.0)
        } else {
            1.0
        };
        c.zoom.ticks_per_step = c.zoom.ticks_per_step.max(1);
        c
    }
}

/// Smallest rest quantum (the `SubPixel` grid), so the rest grid `1 / q` stays finite.
const MIN_REST_QUANTUM_PX: f32 = 1.0 / 256.0;
/// Largest rest quantum.
const MAX_REST_QUANTUM_PX: f32 = 64.0;
/// Smallest shake quantum (the `SubPixel` grid).
const MIN_SHAKE_QUANTUM_PX: f32 = 1.0 / 256.0;
/// Largest shake quantum: `shake · quantum` stays finite for every `i32` shake.
const MAX_SHAKE_QUANTUM_PX: f32 = 64.0;

fn pos_or(v: f32, default: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { default }
}

fn nonneg_or(v: f32, default: f32) -> f32 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        default
    }
}

fn nonneg_vec(v: Vec2) -> Vec2 {
    Vec2::new(nonneg_or(v.x, 0.0), nonneg_or(v.y, 0.0))
}

fn finite_vec(v: Vec2) -> Vec2 {
    Vec2::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
    )
}

/// How the focus point is chosen from [`RigInput::targets`](crate::RigInput::targets).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum FocusMode {
    /// The first target (`targets[0]`) when it is valid; otherwise the last focus is held.
    #[default]
    Primary,
    /// Weighted mean of the valid targets' screen points (weights `> 0`, slice order). With
    /// `keep_primary_inside: Some(f)`, the focus stays within `f` half-views of the primary.
    Blend {
        /// Fraction of the half view the primary target must stay within.
        keep_primary_inside: Option<f32>,
    },
}

/// Follow behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FollowConfig {
    /// Lock (exact) or critically damped spring.
    pub mode: FollowMode,
    /// Per-axis dead-zone half extent in world px (`0` = none).
    pub dead_zone: Vec2,
    /// Spring speed cap in px/s per axis (`None` = uncapped; ignored by Lock).
    pub max_speed: Option<f32>,
    /// Added to the focus (world px), e.g. `(0, -16)` to frame above a foot pivot.
    pub offset: Vec2,
}

impl Default for FollowConfig {
    fn default() -> Self {
        Self {
            mode: FollowMode::Lock,
            dead_zone: Vec2::ZERO,
            max_speed: None,
            offset: Vec2::ZERO,
        }
    }
}

/// Follow mode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum FollowMode {
    /// The camera equals the (dead-zoned) target exactly every tick.
    #[default]
    Lock,
    /// Exact critically damped spring with angular frequency `omega` (s⁻¹).
    Spring {
        /// Angular frequency ω in s⁻¹ (settles to 1.1 % in `6.6 / ω` seconds).
        omega: f32,
    },
}

/// Velocity lookahead ("lead"). Disabled by default; games may keep it dark.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookaheadConfig {
    /// Master switch.
    pub enabled: bool,
    /// Lead target `L* = v [px/tick] · lead_ticks`, clamped to `max_lead`.
    pub lead_ticks: f32,
    /// Per-axis lead limit in world px.
    pub max_lead: Vec2,
    /// When the lead engages.
    pub engage: Engage,
    /// Ticks a velocity is held across pauses between steps.
    pub gap_hold_ticks: u16,
    /// Largest lead change per tick (px/tick).
    pub max_slew: f32,
    /// Lead spring ω in s⁻¹.
    pub omega: f32,
    /// What the lead does when the target stops.
    pub stop: StopPolicy,
}

impl Default for LookaheadConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            lead_ticks: 12.0,
            max_lead: Vec2::ZERO,
            engage: Engage::default(),
            gap_hold_ticks: 30,
            max_slew: 1.0,
            omega: 6.0,
            stop: StopPolicy::default(),
        }
    }
}

impl LookaheadConfig {
    /// The default configuration with the lead switched off.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }
}

/// When the lead engages.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Engage {
    /// After `count` step starts in the same direction, each within `window_ticks` of the
    /// previous motion (grid games). A single step never engages.
    Steps {
        /// Chained same-direction steps needed.
        count: u8,
        /// Largest pause between the previous motion and the next step start.
        window_ticks: u16,
    },
    /// After `ticks` consecutive ticks at a speed of at least `min` px/tick (continuous movers).
    Speed {
        /// Minimum speed in px/tick.
        min: f32,
        /// Consecutive ticks needed.
        ticks: u16,
    },
}

impl Default for Engage {
    fn default() -> Self {
        Self::Steps {
            count: 2,
            window_ticks: 8,
        }
    }
}

/// What the lead does after the target stops.
///
/// Both hold the lead while stopped for their delay. They differ in how an unengaged lead
/// returns to zero (after the delay, on a direction change, or on an unchained step).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum StopPolicy {
    /// Hold the lead; release it linearly at the slew limit (`max_slew` per tick) after
    /// `release_after_ticks`, or at once on a direction change.
    Hold {
        /// Ticks the lead is held after a stop.
        release_after_ticks: u16,
    },
    /// Hold for `delay_ticks`, then ease the lead back to zero on the lead spring (`omega`,
    /// still capped at `max_slew` per tick): it starts and ends slowly.
    Release {
        /// Ticks before the release starts.
        delay_ticks: u16,
    },
}

impl Default for StopPolicy {
    fn default() -> Self {
        Self::Hold {
            release_after_ticks: 120,
        }
    }
}

/// Shake limits. Values are whole quanta.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShakeConfig {
    /// World px per shake unit (sanitized to a multiple of 1/256 in `[1/256, 64]`).
    pub quantum_px: f32,
    /// Per-axis cap of the summed shake, in quanta.
    pub cap_px: IVec2,
    /// How far (quanta) a shake may push the view past the bounds clamp limit on an axis when
    /// the quantized step centre has zero whole-quantum room on both sides (ignored when at least
    /// one side has room).
    pub overrun_px: IVec2,
    /// New shake sources allowed per second (1..=8); extra requests merge.
    pub max_starts_per_s: u8,
}

impl Default for ShakeConfig {
    fn default() -> Self {
        Self {
            quantum_px: 1.0,
            cap_px: IVec2::splat(4),
            overrun_px: IVec2::ZERO,
            max_starts_per_s: 3,
        }
    }
}

/// Bounds behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BoundsConfig {
    /// Finite soft band width in world px (`0` = hard clamp only).
    pub soft_band_px: f32,
    /// Half-extent rule of the clamp.
    pub extents: BoundsExtents,
}

/// Half-extent rule of the bounds clamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BoundsExtents {
    /// `h_lo = floor(N/2)/n`, `h_hi = N/n − h_lo`: exactly where the scene view's edges land,
    /// with the limits rounded inward to the quantization grid. No outside pixel shows.
    #[default]
    Exact,
    /// `centre ± W/2` without inward rounding: clamp, then round (classic hard-lock clamp).
    Symmetric,
}

/// Output quantization.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QuantizeConfig {
    /// Rest quantum in world px (`None` = one scene texel, `1/n`; sanitized to `[1/256, 64]`).
    pub rest_quantum_px: Option<f32>,
    /// Grid used while the camera moves.
    pub moving: MovingQuantize,
}

/// Grid used while the camera moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MovingQuantize {
    /// 1/256 world px (forced to `SceneTexel` when the view has no exact texel upscale).
    #[default]
    SubPixel,
    /// Whole scene texels (`1/n` world px).
    SceneTexel,
    /// Whole world px.
    WholePx,
}

/// Integer zoom-step limits (C2 A: integer composite scales `S'` with `D | S'`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoomConfig {
    /// Largest `S' / S` (sanitized to `[1, 8]`).
    pub max_ratio: f32,
    /// Default ticks per step of a stepped zoom.
    pub ticks_per_step: u16,
}

impl Default for ZoomConfig {
    fn default() -> Self {
        Self {
            max_ratio: 1.5,
            ticks_per_step: 3,
        }
    }
}

impl ZoomConfig {
    /// No zoom step is ever allowed (`max_ratio` 1).
    pub fn disabled() -> Self {
        Self {
            max_ratio: 1.0,
            ..Self::default()
        }
    }
}
