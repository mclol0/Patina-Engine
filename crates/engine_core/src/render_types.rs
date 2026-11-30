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
    /// Global accessibility switch suppressing camera shake and rapid white screen flashes.
    pub reduced_motion: bool,
}

impl Default for ViewportConfig {
    fn default() -> Self {
        Self {
            internal_size: UVec2::new(640, 360),
            scaling_mode: ScalingMode::Letterbox,
            ui_scale: None,
            clear_color: Color::from_rgba8(18, 22, 32, 255),
            reduced_motion: false,
        }
    }
}

/// Computed integer viewport placement for a given physical window size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputedViewport {
    /// Logical internal target resolution to render (`internal_size` for `Letterbox`/`IntegerCrop`,
    /// expanded integer-divided resolution for `Expand`).
    pub logical_size: UVec2,
    /// Whole-number upscale multiplier (`>= 1`).
    pub scale_factor: u32,
    /// Destination pixel origin `(x, y)` on the physical surface (may be negative in `IntegerCrop`).
    pub dst_origin_px: glam::IVec2,
    /// Destination scaled size `(logical_size * scale_factor)` in physical pixels.
    pub dst_size_px: UVec2,
}

impl ViewportConfig {
    /// Computes exact integer scaling and viewport placement for `physical_size`.
    pub fn compute_viewport(&self, physical_size: UVec2) -> ComputedViewport {
        let base_w = self.internal_size.x.max(1);
        let base_h = self.internal_size.y.max(1);
        let phys_w = physical_size.x.max(1);
        let phys_h = physical_size.y.max(1);

        match self.scaling_mode {
            ScalingMode::Letterbox => {
                let scale = (phys_w / base_w).min(phys_h / base_h).max(1);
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
                let scale = (phys_w / base_w).min(phys_h / base_h).max(1);
                let exp_w = phys_w.div_ceil(scale).max(base_w);
                let exp_h = phys_h.div_ceil(scale).max(base_h);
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
}
