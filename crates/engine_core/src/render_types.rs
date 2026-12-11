//! Lightweight GPU-free render-facing components and viewport contracts shared across
//! simulation, gameplay, and `engine_render` (`engine-seams-v1` seam `(c)`).

use glam::UVec2;
use serde::{Deserialize, Serialize};

use crate::color::Color;

/// Visibility toggle on an entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visibility {
    /// Whether this entity is drawn.
    pub visible: bool,
}

impl Visibility {
    /// Visible entity.
    pub const VISIBLE: Self = Self { visible: true };
    /// Hidden entity.
    pub const HIDDEN: Self = Self { visible: false };
}

impl Default for Visibility {
    fn default() -> Self {
        Self::VISIBLE
    }
}

/// Propagated visibility taking ancestor `Visibility` into account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InheritedVisibility(pub bool);

impl Default for InheritedVisibility {
    fn default() -> Self {
        Self(true)
    }
}

/// Coarse 2D / 2.5D render pass layer (lower layers render behind higher layers).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct RenderLayer(pub i16);

impl RenderLayer {
    /// Distant parallax / sky backdrop (`-20`).
    pub const PARALLAX_BG: Self = Self(-20);
    /// Ground tile layers (`-10`).
    pub const GROUND: Self = Self(-10);
    /// Main Y-sorted actors, props, and tall grass (`0`).
    pub const ACTORS: Self = Self(0);
    /// Overhead tree canopies / bridge roofs (`10`).
    pub const OVERHEAD: Self = Self(10);
    /// Weather / screen-space world VFX (`20`).
    pub const VFX: Self = Self(20);
}

/// Top-down 2.5D depth and Y-sorting parameters for an entity.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct YSort {
    /// Local Y offset from `Transform.position.y` to the sprite's ground contact foot pivot.
    pub foot_offset_y: f32,
    /// Discrete or continuous bridge/ledge elevation tier (higher elevation sorts above lower).
    pub elevation: f32,
    /// Tie-breaker bias within identical `(elevation, foot_y)` (e.g., grass overlay `+1` over feet).
    pub z_bias: i16,
}

impl YSort {
    /// Computes a deterministic, strictly monotonic 64-bit sort key combining `RenderLayer`,
    /// `elevation`, `world_y + foot_offset_y`, and `z_bias` with zero bit overlap and exact
    /// negative-before-positive ordering (`#155`).
    ///
    /// Bit layout (unsigned 64-bit biased, then mapped to signed `i64` via `^ 0x8000_0000_0000_0000`):
    /// - `[63..52]` (12 bits): `layer` clamped to `-2048..=2047`
    /// - `[51..36]` (16 bits): `elevation * 16.0` clamped to `-32_768..=32_767`
    /// - `[35..8]`  (28 bits): `(world_y + foot_offset_y) * 16.0` clamped to `-134_217_728..=134_217_727` (`±8.38M px`)
    /// - `[7..0]`   (8 bits):  `z_bias` clamped to `-128..=127`
    #[inline]
    pub fn sort_key(&self, layer: RenderLayer, world_y: f32) -> i64 {
        let l = (i32::from(layer.0).clamp(-2048, 2047) + 2048) as u64;
        let e = (((self.elevation * 16.0).round() as i64).clamp(-32_768, 32_767) + 32_768) as u64;
        let y = ((((world_y + self.foot_offset_y) * 16.0).round() as i64)
            .clamp(-134_217_728, 134_217_727)
            + 134_217_728) as u64;
        let b = (i32::from(self.z_bias).clamp(-128, 127) + 128) as u64;

        let packed = (l << 52) | (e << 36) | (y << 8) | b;
        (packed ^ 0x8000_0000_0000_0000) as i64
    }
}

/// Highest valid hardware stencil mask channel index (`0..=7`, one bit per channel).
pub const MAX_MASK_CHANNEL: u8 = 7;

/// Groups an entity and its `Parent` descendants (or entities sharing a non-zero `group_id`)
/// into one atomic 2D draw block so outside sprites can never interleave between members.
///
/// Outside the group, all members sort together at the group's `(layer, elevation, foot_y, order)`;
/// inside the group, members sort by their own `(RenderLayer, YSort, world_y)` in deterministic
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SortingGroup {
    /// Outer render layer where the group is placed.
    pub layer: RenderLayer,
    /// Outer tie-breaking order among groups and sprites sharing `(layer, elevation, foot_y)`.
    pub order: i16,
    /// Shared scene group identifier (`0` scopes to this entity and its `Parent` descendants;
    /// non-zero groups all entities carrying the same `group_id`).
    pub group_id: u32,
    /// When `true` (default), all members inherit the group root/anchor's `(elevation, foot_y)`
    /// for outer sorting so outside actors cannot split the group. When `false`, members still
    /// share `layer` and `order` override while keeping their individual `foot_y`.
    pub sort_at_root: bool,
}

impl Default for SortingGroup {
    fn default() -> Self {
        Self {
            layer: RenderLayer::ACTORS,
            order: 0,
            group_id: 0,
            sort_at_root: true,
        }
    }
}

impl SortingGroup {
    /// Creates a hierarchy-scoped sorting group at `layer` and `order` (`sort_at_root = true`).
    pub const fn new(layer: RenderLayer, order: i16) -> Self {
        Self {
            layer,
            order,
            group_id: 0,
            sort_at_root: true,
        }
    }

    /// Creates a shared-ID sorting group for flat scene entities carrying `group_id`.
    pub const fn shared(group_id: u32, layer: RenderLayer, order: i16) -> Self {
        Self {
            layer,
            order,
            group_id,
            sort_at_root: true,
        }
    }

    /// Builder: controls whether outer Y-sorting pins all members to the group root/anchor.
    #[must_use]
    pub const fn with_sort_at_root(mut self, sort_at_root: bool) -> Self {
        self.sort_at_root = sort_at_root;
        self
    }
}

/// Marks a `Sprite` entity as a 2D hardware stencil mask cutout on one of the 8 independent
/// mask channels (`0..=7`).
///
/// Any texel of the entity's sprite whose alpha (or palette slot alpha) is strictly greater than
/// `alpha_cutoff` writes its channel bit (`1 << channel`) to the scene stencil buffer before
/// sprites draw. By default (`draw_sprite = false`), the mask sprite itself writes stencil only
/// and does not paint visible color pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteMask {
    /// Minimum texel alpha (exclusive) required to mark a pixel as inside the mask (`0.0..=1.0`).
    pub alpha_cutoff: f32,
    /// Independent mask bit channel (`0..=7`; clamped to `MAX_MASK_CHANNEL`).
    pub channel: u8,
    /// Whether this mask writes to the stencil buffer.
    pub enabled: bool,
    /// When `false` (default), the entity writes stencil only; when `true`, its sprite also
    /// renders color normally.
    pub draw_sprite: bool,
}

impl Default for SpriteMask {
    fn default() -> Self {
        Self {
            alpha_cutoff: 0.5,
            channel: 0,
            enabled: true,
            draw_sprite: false,
        }
    }
}

impl SpriteMask {
    /// Creates an enabled stencil-only mask on `channel` with `alpha_cutoff = 0.5`.
    pub const fn new(channel: u8) -> Self {
        Self {
            alpha_cutoff: 0.5,
            channel: if channel > MAX_MASK_CHANNEL {
                MAX_MASK_CHANNEL
            } else {
                channel
            },
            enabled: true,
            draw_sprite: false,
        }
    }

    /// Builder: sets the alpha threshold in `0.0..=1.0`.
    #[must_use]
    pub const fn with_alpha_cutoff(mut self, cutoff: f32) -> Self {
        self.alpha_cutoff = cutoff;
        self
    }

    /// Builder: sets whether the mask's own sprite is also drawn to the colour buffer.
    #[must_use]
    pub const fn with_draw_sprite(mut self, draw_sprite: bool) -> Self {
        self.draw_sprite = draw_sprite;
        self
    }

    /// Clamped hardware stencil channel (`0..=7`).
    pub const fn clamped_channel(&self) -> u8 {
        if self.channel > MAX_MASK_CHANNEL {
            MAX_MASK_CHANNEL
        } else {
            self.channel
        }
    }

    /// Clamped alpha cutoff in `0.0..=1.0` (NaN maps to `0.5`).
    pub fn clamped_alpha_cutoff(&self) -> f32 {
        if self.alpha_cutoff.is_finite() {
            self.alpha_cutoff.clamp(0.0, 1.0)
        } else {
            0.5
        }
    }
}

/// How a 2D sprite interacts with active [`SpriteMask`] cutouts on its chosen mask channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskInteraction {
    /// Ignore sprite masks (default).
    #[default]
    None,
    /// Draw only pixels covered by an active [`SpriteMask`] on the matching channel.
    VisibleInsideMask,
    /// Draw only pixels outside every active [`SpriteMask`] on the matching channel.
    VisibleOutsideMask,
}

/// Per-sprite (or inherited from an ancestor [`SortingGroup`]) stencil mask interaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteMaskInteraction {
    /// Inside/outside/none stencil test mode.
    pub mode: MaskInteraction,
    /// Independent mask bit channel (`0..=7`; clamped to `MAX_MASK_CHANNEL`).
    pub channel: u8,
}

impl SpriteMaskInteraction {
    /// Unmasked default interaction.
    pub const NONE: Self = Self {
        mode: MaskInteraction::None,
        channel: 0,
    };

    /// Visible only inside masks writing `channel`.
    pub const fn visible_inside(channel: u8) -> Self {
        Self {
            mode: MaskInteraction::VisibleInsideMask,
            channel: if channel > MAX_MASK_CHANNEL {
                MAX_MASK_CHANNEL
            } else {
                channel
            },
        }
    }

    /// Visible only outside masks writing `channel`.
    pub const fn visible_outside(channel: u8) -> Self {
        Self {
            mode: MaskInteraction::VisibleOutsideMask,
            channel: if channel > MAX_MASK_CHANNEL {
                MAX_MASK_CHANNEL
            } else {
                channel
            },
        }
    }

    /// Clamped hardware stencil channel (`0..=7`).
    pub const fn clamped_channel(&self) -> u8 {
        if self.channel > MAX_MASK_CHANNEL {
            MAX_MASK_CHANNEL
        } else {
            self.channel
        }
    }

    /// True when the sprite must be tested against the stencil buffer.
    pub const fn is_masked(&self) -> bool {
        !matches!(self.mode, MaskInteraction::None)
    }
}

/// Whole-number pixel-art scaling modes for the low-resolution internal render target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ScalingMode {
    /// Largest integer scale that fits inside the window, adding black/tinted pillarbox or letterbox bars.
    #[default]
    Letterbox,
    /// Integer scale matching `Letterbox`, expanding the internal canvas dimensions to fill 100% of the window.
    Expand,
    /// Smallest integer scale covering the window, cropping symmetric edges outside the central safe area.
    IntegerCrop,
}

/// Configurable pixel-perfect viewport settings stored in `Resources` (never hard-coded).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewportConfig {
    /// Base internal pixel-art resolution (default `640×360` per `art-2p5d-4k` v2; configurable).
    pub internal_size: UVec2,
    /// Integer upscale strategy (`Letterbox`, `Expand`, or `IntegerCrop`).
    pub scaling_mode: ScalingMode,
    /// Optional explicit integer UI scale; when `None`, computed automatically as an integer factor.
    pub ui_scale: Option<u32>,
    /// Background clear / letterbox bar colour.
    pub clear_color: Color,
    /// Global accessibility switch: freezes look motion (sway, palette cycling, fog drift) and UI
    /// pulsing. Camera shake and screen flashes (planned, T-137 P1 / P3) must honour it too.
    pub reduced_motion: bool,
    /// Optional minimum logical view `(W_min, H_min)` used to choose integer scale `s` in
    /// `Expand` mode (`s = min(phys_w / W_min, phys_h / H_min)`). When `None`, `internal_size`
    /// is used.
    #[serde(default)]
    pub min_view_size: Option<UVec2>,
    /// Optional maximum logical view `(W_max, H_max)` capping `Expand` mode; physical pixels
    /// beyond `logical_size * scale_factor` receive centred `clear_color` bars.
    #[serde(default)]
    pub max_view_size: Option<UVec2>,
    /// Optional minimum integer scale threshold (`>= 2`): when computed integer scale `s` falls
    /// below this value (small browser windows), `compute_viewport` renders `internal_size` and
    /// fits the largest aspect-preserving aperture in `physical_size` for sharp-bilinear upscale
    /// (`scale_factor = 1`, keeping integer UI scale independent).
    #[serde(default)]
    pub sharp_upscale_below_scale: Option<u32>,
    /// Opt-in internal scene sample density per logical world pixel (`1` by default; `2` renders
    /// a `2×` `SceneTarget` such as `1280×720` for a `640×360` logical view while preserving
    /// logical coordinates, physics, camera framing, and independent UI scale).
    #[serde(default = "default_scene_density")]
    pub scene_density: u32,
}

const fn default_scene_density() -> u32 {
    1
}

impl Default for ViewportConfig {
    fn default() -> Self {
        Self {
            internal_size: UVec2::new(640, 360),
            scaling_mode: ScalingMode::Letterbox,
            ui_scale: None,
            clear_color: Color::from_rgba8(18, 22, 32, 255),
            reduced_motion: false,
            min_view_size: None,
            max_view_size: None,
            sharp_upscale_below_scale: None,
            scene_density: 1,
        }
    }
}

/// Fits `base_w × base_h` as large as possible inside `phys_w × phys_h` preserving aspect ratio.
fn fit_aspect_aperture(base_w: u32, base_h: u32, phys_w: u32, phys_h: u32) -> (UVec2, glam::IVec2) {
    let lhs = u64::from(phys_w) * u64::from(base_h);
    let rhs = u64::from(phys_h) * u64::from(base_w);
    let (dst_w, dst_h) = if lhs == rhs {
        (phys_w, phys_h)
    } else if lhs < rhs {
        let h = ((lhs + u64::from(base_w) / 2) / u64::from(base_w))
            .max(1)
            .min(u64::from(phys_h)) as u32;
        (phys_w, h)
    } else {
        let w = ((rhs + u64::from(base_h) / 2) / u64::from(base_h))
            .max(1)
            .min(u64::from(phys_w)) as u32;
        (w, phys_h)
    };
    let ox = (phys_w as i32 - dst_w as i32) / 2;
    let oy = (phys_h as i32 - dst_h as i32) / 2;
    (UVec2::new(dst_w, dst_h), glam::IVec2::new(ox, oy))
}

/// Plain-value integer (or sharp-fractional fallback) viewport placement returned by
/// [`ViewportConfig::compute_viewport`].
///
/// # Plain value — not an ECS resource
///
/// `ComputedViewport` is **not** an ECS resource: no engine plugin or system ever inserts it into
/// [`crate::Resources`], so `resources.get::<ComputedViewport>()` is always `None`. It also omits
/// `scene_density` (as well as sub-pixel camera phase and integer zoom state), so it cannot
/// reproduce the renderer's view origin or picking geometry on its own.
///
/// Callers converting window or capture coordinates to logical/world space — or matching the
/// renderer's actual aperture placement — should call `engine::render::ViewportLayout::compute`
/// with [`ViewportConfig`] and the live window or capture physical size as the press-time or
/// frame-time source of truth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputedViewport {
    /// Logical internal target resolution to render (`internal_size` for `Letterbox`/`IntegerCrop`
    /// or sharp-fractional fallback, expanded integer-divided resolution for `Expand`).
    pub logical_size: UVec2,
    /// Whole-number upscale multiplier (`>= 1`). Equals `1` during fractional sharp upscale so
    /// independent UI layers keep a crisp `1×` pixel grid.
    pub scale_factor: u32,
    /// Destination pixel origin `(x, y)` on the physical surface (may be negative in `IntegerCrop`).
    pub dst_origin_px: glam::IVec2,
    /// Destination aperture size in physical pixels (`logical_size * scale_factor` for integer
    /// modes, or fitted aspect-preserving size when `sharp_upscale_below_scale` triggers).
    pub dst_size_px: UVec2,
}

impl ViewportConfig {
    /// Computes basic scaling and aperture placement for `physical_size` as a plain
    /// [`ComputedViewport`] value.
    ///
    /// The returned [`ComputedViewport`] is never inserted into [`crate::Resources`], and omits
    /// `scene_density`; prefer `engine::render::ViewportLayout::compute` whenever matching
    /// renderer placement or input picking.
    pub fn compute_viewport(&self, physical_size: UVec2) -> ComputedViewport {
        let base_w = self.internal_size.x.max(1);
        let base_h = self.internal_size.y.max(1);
        let phys_w = physical_size.x.max(1);
        let phys_h = physical_size.y.max(1);

        match self.scaling_mode {
            ScalingMode::Letterbox => {
                let raw_scale = (phys_w / base_w).min(phys_h / base_h);
                if self
                    .sharp_upscale_below_scale
                    .is_some_and(|min_s| raw_scale < min_s)
                {
                    let (dst_size_px, dst_origin_px) =
                        fit_aspect_aperture(base_w, base_h, phys_w, phys_h);
                    return ComputedViewport {
                        logical_size: UVec2::new(base_w, base_h),
                        scale_factor: 1,
                        dst_origin_px,
                        dst_size_px,
                    };
                }
                let scale = raw_scale.max(1);
                let dst_w = base_w * scale;
                let dst_h = base_h * scale;
                let ox = (phys_w as i32 - dst_w as i32) / 2;
                let oy = (phys_h as i32 - dst_h as i32) / 2;
                ComputedViewport {
                    logical_size: UVec2::new(base_w, base_h),
                    scale_factor: scale,
                    dst_origin_px: glam::IVec2::new(ox, oy),
                    dst_size_px: UVec2::new(dst_w, dst_h),
                }
            }
            ScalingMode::Expand => {
                let min_v = self.min_view_size.map(|v| v.max(UVec2::ONE));
                let raw_scale = match min_v {
                    Some(mv) => (phys_w / mv.x).min(phys_h / mv.y),
                    None => (phys_w / base_w).min(phys_h / base_h),
                };
                if self
                    .sharp_upscale_below_scale
                    .is_some_and(|min_s| raw_scale < min_s)
                {
                    let (dst_size_px, dst_origin_px) =
                        fit_aspect_aperture(base_w, base_h, phys_w, phys_h);
                    return ComputedViewport {
                        logical_size: UVec2::new(base_w, base_h),
                        scale_factor: 1,
                        dst_origin_px,
                        dst_size_px,
                    };
                }
                let scale = raw_scale.max(1);
                let (exp_w, exp_h) = if min_v.is_some() || self.max_view_size.is_some() {
                    let lo = min_v.unwrap_or(UVec2::new(base_w, base_h));
                    let hi = self
                        .max_view_size
                        .map_or(UVec2::splat(u32::MAX), |v| v.max(lo));
                    (
                        phys_w.div_ceil(scale).clamp(lo.x, hi.x),
                        phys_h.div_ceil(scale).clamp(lo.y, hi.y),
                    )
                } else {
                    (
                        phys_w.div_ceil(scale).max(base_w),
                        phys_h.div_ceil(scale).max(base_h),
                    )
                };
                let dst_w = exp_w * scale;
                let dst_h = exp_h * scale;
                let ox = (phys_w as i32 - dst_w as i32) / 2;
                let oy = (phys_h as i32 - dst_h as i32) / 2;
                ComputedViewport {
                    logical_size: UVec2::new(exp_w, exp_h),
                    scale_factor: scale,
                    dst_origin_px: glam::IVec2::new(ox, oy),
                    dst_size_px: UVec2::new(dst_w, dst_h),
                }
            }
            ScalingMode::IntegerCrop => {
                let scale_x = phys_w.div_ceil(base_w);
                let scale_y = phys_h.div_ceil(base_h);
                let scale = scale_x.max(scale_y).max(1);
                let dst_w = base_w * scale;
                let dst_h = base_h * scale;
                let ox = (phys_w as i32 - dst_w as i32) / 2;
                let oy = (phys_h as i32 - dst_h as i32) / 2;
                ComputedViewport {
                    logical_size: UVec2::new(base_w, base_h),
                    scale_factor: scale,
                    dst_origin_px: glam::IVec2::new(ox, oy),
                    dst_size_px: UVec2::new(dst_w, dst_h),
                }
            }
        }
    }
}

/// Independent player preferences shared by the camera, screen effects and retained UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct EffectPreferences {
    pub shake: bool,
    pub flash: bool,
    pub zoom: bool,
    pub pulse: bool,
}
impl Default for EffectPreferences {
    fn default() -> Self {
        Self {
            shake: true,
            flash: true,
            zoom: true,
            pulse: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_modes_compute_exact_integer_scales() {
        let mut cfg = ViewportConfig {
            internal_size: UVec2::new(480, 270),
            ..ViewportConfig::default()
        };

        // 1080p exact 4x fit:
        let vp_1080 = cfg.compute_viewport(UVec2::new(1920, 1080));
        assert_eq!(vp_1080.scale_factor, 4);
        assert_eq!(vp_1080.dst_origin_px, glam::IVec2::ZERO);

        // Steam Deck 1280x800 in Letterbox -> 2x (960x540 centered):
        let vp_deck_lb = cfg.compute_viewport(UVec2::new(1280, 800));
        assert_eq!(vp_deck_lb.scale_factor, 2);
        assert_eq!(vp_deck_lb.dst_size_px, UVec2::new(960, 540));

        // Steam Deck 1280x800 in Expand -> 2x scale, logical 640x400 filling 1280x800!
        cfg.scaling_mode = ScalingMode::Expand;
        let vp_deck_exp = cfg.compute_viewport(UVec2::new(1280, 800));
        assert_eq!(vp_deck_exp.scale_factor, 2);
        assert_eq!(vp_deck_exp.logical_size, UVec2::new(640, 400));

        // Steam Deck 1280x800 in IntegerCrop -> 3x (1440x810 symmetrically cropped):
        cfg.scaling_mode = ScalingMode::IntegerCrop;
        let vp_deck_crop = cfg.compute_viewport(UVec2::new(1280, 800));
        assert_eq!(vp_deck_crop.scale_factor, 3);
        assert_eq!(vp_deck_crop.dst_origin_px, glam::IVec2::new(-80, -5));

        // Default ViewportConfig is 640x360 (x6 at 4K 3840x2160):
        let def_cfg = ViewportConfig::default();
        assert_eq!(def_cfg.internal_size, UVec2::new(640, 360));
        let vp_4k = def_cfg.compute_viewport(UVec2::new(3840, 2160));
        assert_eq!(vp_4k.scale_factor, 6);
        assert_eq!(vp_4k.dst_origin_px, glam::IVec2::ZERO);
    }

    #[test]
    fn bounded_expand_and_sharp_fractional_fallback_match_view_sizing_contract() {
        let cfg = ViewportConfig {
            internal_size: UVec2::new(640, 360),
            scaling_mode: ScalingMode::Expand,
            min_view_size: Some(UVec2::new(568, 320)),
            max_view_size: Some(UVec2::new(880, 400)),
            sharp_upscale_below_scale: Some(2),
            ..ViewportConfig::default()
        };

        // 960x540 small browser window: s = 1 < 2 -> 640x360 sharp fractional upscale to full 960x540!
        let vp_960 = cfg.compute_viewport(UVec2::new(960, 540));
        assert_eq!(vp_960.logical_size, UVec2::new(640, 360));
        assert_eq!(vp_960.scale_factor, 1);
        assert_eq!(vp_960.dst_size_px, UVec2::new(960, 540));
        assert_eq!(vp_960.dst_origin_px, glam::IVec2::ZERO);

        // 1024x600 small browser window: s = 1 < 2 -> 1.6x (1024x576) with 12 px bars top & bottom.
        let vp_1024 = cfg.compute_viewport(UVec2::new(1024, 600));
        assert_eq!(vp_1024.logical_size, UVec2::new(640, 360));
        assert_eq!(vp_1024.scale_factor, 1);
        assert_eq!(vp_1024.dst_size_px, UVec2::new(1024, 576));
        assert_eq!(vp_1024.dst_origin_px, glam::IVec2::new(0, 12));

        // 1280x720 -> exact 2x (640x360 -> 1280x720).
        let vp_720 = cfg.compute_viewport(UVec2::new(1280, 720));
        assert_eq!(vp_720.scale_factor, 2);
        assert_eq!(vp_720.logical_size, UVec2::new(640, 360));
        assert_eq!(vp_720.dst_size_px, UVec2::new(1280, 720));
        assert_eq!(vp_720.dst_origin_px, glam::IVec2::ZERO);

        // Steam Deck 1280x800 -> 2x (640x400 -> 1280x800).
        let vp_deck = cfg.compute_viewport(UVec2::new(1280, 800));
        assert_eq!(vp_deck.scale_factor, 2);
        assert_eq!(vp_deck.logical_size, UVec2::new(640, 400));
        assert_eq!(vp_deck.dst_size_px, UVec2::new(1280, 800));
        assert_eq!(vp_deck.dst_origin_px, glam::IVec2::ZERO);

        // 1600x900 -> 2x capped at 800x400 (1600x800 with 50 px bars top & bottom).
        let vp_900 = cfg.compute_viewport(UVec2::new(1600, 900));
        assert_eq!(vp_900.scale_factor, 2);
        assert_eq!(vp_900.logical_size, UVec2::new(800, 400));
        assert_eq!(vp_900.dst_size_px, UVec2::new(1600, 800));
        assert_eq!(vp_900.dst_origin_px, glam::IVec2::new(0, 50));

        // 1903x937 maximized 1080p browser window -> 2x capped at 880x400 (1760x800 with bars).
        let vp_web1080 = cfg.compute_viewport(UVec2::new(1903, 937));
        assert_eq!(vp_web1080.scale_factor, 2);
        assert_eq!(vp_web1080.logical_size, UVec2::new(880, 400));
        assert_eq!(vp_web1080.dst_size_px, UVec2::new(1760, 800));
        assert_eq!(vp_web1080.dst_origin_px, glam::IVec2::new(71, 68));

        // 1920x1080 -> 3x (640x360 -> 1920x1080).
        let vp_1080 = cfg.compute_viewport(UVec2::new(1920, 1080));
        assert_eq!(vp_1080.scale_factor, 3);
        assert_eq!(vp_1080.logical_size, UVec2::new(640, 360));
        assert_eq!(vp_1080.dst_size_px, UVec2::new(1920, 1080));
        assert_eq!(vp_1080.dst_origin_px, glam::IVec2::ZERO);
    }

    #[test]
    fn ysort_orders_negative_and_positive_coordinates_and_biases_without_overlap() {
        let ys = YSort::default();
        let k_neg_far = ys.sort_key(RenderLayer::ACTORS, -512.0);
        let k_neg_near = ys.sort_key(RenderLayer::ACTORS, -0.5);
        let k_zero = ys.sort_key(RenderLayer::ACTORS, 0.0);
        let k_pos = ys.sort_key(RenderLayer::ACTORS, 0.5);
        let k_pos_far = ys.sort_key(RenderLayer::ACTORS, 512.0);
        assert!(k_neg_far < k_neg_near);
        assert!(k_neg_near < k_zero);
        assert!(k_zero < k_pos);
        assert!(k_pos < k_pos_far);

        let low_bias = YSort {
            z_bias: -64,
            ..YSort::default()
        };
        let high_bias = YSort {
            z_bias: 64,
            ..YSort::default()
        };
        assert!(
            low_bias.sort_key(RenderLayer::ACTORS, -10.0)
                < high_bias.sort_key(RenderLayer::ACTORS, -10.0)
        );

        let lower_elev = YSort {
            elevation: -1.0,
            ..YSort::default()
        };
        let upper_elev = YSort {
            elevation: 1.0,
            ..YSort::default()
        };
        assert!(
            lower_elev.sort_key(RenderLayer::ACTORS, 999.0)
                < upper_elev.sort_key(RenderLayer::ACTORS, -999.0)
        );
    }

    #[test]
    fn sorting_group_and_sprite_mask_round_trip_with_fixed_width_clamping() {
        let group = SortingGroup::shared(42, RenderLayer::OVERHEAD, -3).with_sort_at_root(false);
        let group_json = serde_json::to_string(&group).unwrap();
        assert_eq!(
            serde_json::from_str::<SortingGroup>(&group_json).unwrap(),
            group
        );

        let mask = SpriteMask::new(9)
            .with_alpha_cutoff(0.25)
            .with_draw_sprite(true);
        assert_eq!(mask.clamped_channel(), MAX_MASK_CHANNEL);
        assert_eq!(mask.clamped_alpha_cutoff(), 0.25);
        let mask_json = serde_json::to_string(&mask).unwrap();
        assert_eq!(
            serde_json::from_str::<SpriteMask>(&mask_json).unwrap(),
            mask
        );

        let inside = SpriteMaskInteraction::visible_inside(3);
        assert!(inside.is_masked());
        assert_eq!(inside.clamped_channel(), 3);
        let inside_json = serde_json::to_string(&inside).unwrap();
        assert!(inside_json.contains("visible_inside_mask"));
        assert_eq!(
            serde_json::from_str::<SpriteMaskInteraction>(&inside_json).unwrap(),
            inside
        );
        assert!(!SpriteMaskInteraction::NONE.is_masked());
    }
}
