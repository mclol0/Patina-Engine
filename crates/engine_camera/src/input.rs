//! Per-tick rig input: targets, view and motion preferences.

use glam::{UVec2, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::config::BoundsExtents;
use crate::zoom::zoomed_scale;

/// Shake strength preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ShakeLevel {
    /// No shake at all.
    Off,
    /// Kicks keep their first value at `max(1, |v|/2)` and halve the rest; rumbles are capped
    /// at one quantum. Never silently equal to `Off`.
    Low,
    /// As authored.
    #[default]
    Full,
}

/// Motion accessibility preferences, applied on every step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraMotionPrefs {
    /// Shake strength.
    pub shake: ShakeLevel,
    /// Shot sweeps (`false`: shots follow their `reduced` data).
    pub sweeps: bool,
    /// Zoom steps (`false`: requests are ignored and any zoom drops to 0).
    pub zoom: bool,
    /// Velocity lookahead (`false`: the lead is zero).
    pub lookahead: bool,
    /// Bounds blends (`false`: every bounds change is a cut).
    pub bounds_blend: bool,
}

impl CameraMotionPrefs {
    /// Everything on.
    pub const FULL: Self = Self::from_reduced_motion(false);
    /// Reduced motion: no shake, sweeps, zoom, lookahead or bounds blends.
    pub const REDUCED: Self = Self::from_reduced_motion(true);

    /// The default mapping of one reduced-motion switch.
    pub const fn from_reduced_motion(on: bool) -> Self {
        if on {
            Self {
                shake: ShakeLevel::Off,
                sweeps: false,
                zoom: false,
                lookahead: false,
                bounds_blend: false,
            }
        } else {
            Self {
                shake: ShakeLevel::Full,
                sweeps: true,
                zoom: true,
                lookahead: true,
                bounds_blend: true,
            }
        }
    }
}

impl Default for CameraMotionPrefs {
    fn default() -> Self {
        Self::FULL
    }
}

/// The view the rig frames, in the renderer's terms (see `engine_render::camera_view_info`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewInfo {
    /// Logical view size `W × H` in world px at camera zoom 1.
    pub logical_size: UVec2,
    /// Composite scale `S` (physical px per logical px).
    pub scale: u32,
    /// Render density `D` (scene texels per world px at camera zoom 1).
    pub scene_density: u32,
    /// Whole-number `Camera2d.zoom`.
    pub camera_zoom: u32,
    /// `S / D` when it is a whole number on the integer path, else `None`.
    pub texel_upscale: Option<u32>,
    /// Whether the layout is the fractional small-window fallback.
    pub fractional: bool,
}

impl Default for ViewInfo {
    fn default() -> Self {
        Self {
            logical_size: UVec2::new(640, 360),
            scale: 1,
            scene_density: 1,
            camera_zoom: 1,
            texel_upscale: Some(1),
            fractional: false,
        }
    }
}

impl ViewInfo {
    /// Scene texels per world px, `n = camera_zoom · D`.
    pub fn texels_per_px(&self) -> u32 {
        self.camera_zoom
            .max(1)
            .saturating_mul(self.scene_density.max(1))
    }

    /// Scene size in texels, `N = logical · D`.
    pub fn scene_size(&self) -> UVec2 {
        self.logical_size.max(UVec2::ONE) * self.scene_density.max(1)
    }

    /// One physical pixel in world px, `1 / (camera_zoom · S)`: the settle epsilon.
    pub fn physical_px(&self) -> f32 {
        1.0 / (self.camera_zoom.max(1).saturating_mul(self.scale.max(1))) as f32
    }

    /// The view after `steps` integer composite-scale steps (`S' = D·(S/D + steps)`): the
    /// logical size becomes `ceil(logical · S / S')`, the texel upscale `S'/D`. Identity for
    /// 0 steps, a fractional layout or overflow. Mirrors `ViewportLayout::zoomed`.
    #[must_use]
    pub fn zoomed(&self, steps: u32) -> Self {
        if steps == 0 || self.fractional {
            return *self;
        }
        let s = self.scale.max(1);
        let d = self.scene_density.max(1);
        let Some(s2) = zoomed_scale(s, d, steps) else {
            return *self;
        };
        let logical = self.logical_size.max(UVec2::ONE);
        let s2_64 = u64::from(s2);
        let shrink = |l: u32| (u64::from(l) * u64::from(s)).div_ceil(s2_64).max(1) as u32;
        let logical = UVec2::new(shrink(logical.x), shrink(logical.y));
        Self {
            logical_size: logical,
            scale: s2,
            scene_density: self.scene_density,
            camera_zoom: self.camera_zoom,
            texel_upscale: Some(s2 / d),
            fractional: false,
        }
    }

    /// Half extents `(lo, hi)` of the view around its centre in world px: the view spans
    /// `[c − lo, c + hi]`.
    /// - `Exact`: `lo = floor(N/2)/n`, `hi = N/n − lo` (where the scene view places its edges).
    /// - `Symmetric`: `lo = hi = (N/n)/2`.
    pub fn half_extents(&self, extents: BoundsExtents) -> (Vec2, Vec2) {
        let big_n = self.scene_size();
        let n = self.texels_per_px() as f32;
        match extents {
            BoundsExtents::Exact => {
                let lo = Vec2::new(((big_n.x / 2) as f32) / n, ((big_n.y / 2) as f32) / n);
                let hi = Vec2::new((big_n.x as f32) / n - lo.x, (big_n.y as f32) / n - lo.y);
                (lo, hi)
            }
            BoundsExtents::Symmetric => {
                let w = Vec2::new((big_n.x as f32) / n, (big_n.y as f32) / n);
                let half = Vec2::new(w.x * 0.5, w.y * 0.5);
                (half, half)
            }
        }
    }

    /// View width and height in world px, `N / n`.
    pub fn world_size(&self) -> Vec2 {
        let big_n = self.scene_size();
        let n = self.texels_per_px() as f32;
        Vec2::new((big_n.x as f32) / n, (big_n.y as f32) / n)
    }

    /// Every zero replaced by 1 (`texel_upscale: Some(0)` becomes `None`).
    #[must_use]
    pub fn sanitized(&self) -> Self {
        Self {
            logical_size: self.logical_size.max(UVec2::ONE),
            scale: self.scale.max(1),
            scene_density: self.scene_density.max(1),
            camera_zoom: self.camera_zoom.max(1),
            texel_upscale: self.texel_upscale.filter(|t| *t > 0),
            fractional: self.fractional,
        }
    }
}

/// One camera target for one tick.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraTarget {
    /// Lighting-space position (X, Y, H) in world px (ADR-0008).
    pub position: Vec3,
    /// Screen-plane point used for framing; `None` uses the oblique projection `(X, Y − H)`.
    pub screen: Option<Vec2>,
    /// Blend weight (`FocusMode::Blend`).
    pub weight: f32,
    /// Velocity in world px **per tick** (e.g. `(to − from) / step_ticks`); `None` uses the
    /// per-tick change of the screen point.
    pub velocity_hint: Option<Vec2>,
    /// `true` only on the tick a discrete step (grid move) starts.
    pub step_started: bool,
}

impl Default for CameraTarget {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            screen: None,
            weight: 1.0,
            velocity_hint: None,
            step_started: false,
        }
    }
}

impl CameraTarget {
    /// A target on the ground plane at `p` (`H = 0`, screen point `p`).
    pub fn at_plane(p: Vec2) -> Self {
        Self {
            position: p.extend(0.0),
            screen: Some(p),
            ..Self::default()
        }
    }

    /// The framing point: `screen`, or `(X, Y − H)`.
    pub fn screen_point(&self) -> Vec2 {
        self.screen.unwrap_or(Vec2::new(
            self.position.x,
            self.position.y - self.position.z,
        ))
    }

    /// Whether position, screen point and weight are all finite.
    pub fn is_valid(&self) -> bool {
        self.position.is_finite() && self.screen_point().is_finite() && self.weight.is_finite()
    }
}

/// Everything the rig reads for one fixed tick.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct RigInput<'a> {
    /// Fixed tick index (strictly increasing; `Time::fixed_tick_count` or a game tick).
    pub tick: u64,
    /// Targets; `targets[0]` is the primary.
    pub targets: &'a [CameraTarget],
    /// The view being framed.
    pub view: ViewInfo,
    /// Motion preferences for this tick.
    pub prefs: CameraMotionPrefs,
}

/// Owned form of [`RigInput`] (replays and recordings).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RigInputRecord {
    /// Fixed tick index.
    pub tick: u64,
    /// Targets.
    pub targets: Vec<CameraTarget>,
    /// View.
    pub view: ViewInfo,
    /// Preferences.
    pub prefs: CameraMotionPrefs,
}

impl RigInputRecord {
    /// Copies `input` exactly, non-finite values included. ([`RecordedRig`](crate::RecordedRig)
    /// then records invalid targets in a canonical finite form, so its logs can be written as
    /// JSON; see the replay module docs.)
    pub fn from_input(input: &RigInput<'_>) -> Self {
        Self {
            tick: input.tick,
            targets: input.targets.to_vec(),
            view: input.view,
            prefs: input.prefs,
        }
    }

    /// Borrows the record as a [`RigInput`].
    pub fn as_input(&self) -> RigInput<'_> {
        RigInput {
            tick: self.tick,
            targets: &self.targets,
            view: self.view,
            prefs: self.prefs,
        }
    }
}
