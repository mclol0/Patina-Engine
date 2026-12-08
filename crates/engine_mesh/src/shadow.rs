//! GPU-free stabilized directional cascaded shadow-map mathematics (`ADR-0010` Milestone `M4`).
//!
//! Eliminates directional shadow-map swimming and shimmering under both camera translation and
//! camera rotation by enforcing three invariants in `f64`:
//! 1. **World-Origin-Anchored Light Basis (`R_light`):** Built solely from the unit directional
//!    light vector `L` in right-handed Y-up space (`+Z_light = +L` toward the light source, using
//!    horizontal south `DVec3::Z` as the primary cross-product reference for `C^∞` continuity with
//!    zero noon/zenith basis pop across the `|L.z| <= 0.99` sky dome, `> 8.1°` from the horizontal
//!    due-north/south poles, with a `DVec3::Z -> DVec3::Y` reference switch across `|L.z| = 0.99`
//!    near those poles), completely independent of camera pose.
//! 2. **Pose-Invariant Frustum-Slice Bounding Sphere (`R`):** Computed analytically in camera view
//!    space from `(Projection3d, aspect, z_near_slice, z_far_slice)` and quantized upward to an
//!    exact `1/64 m` binary fraction so
//!    `world_texel_size = (2 * R) / (S - 2 * SHADOW_CASCADE_GUARD_TEXELS)` never breathes or
//!    jitters by `1 ULP` as the camera pans, tilts, or rolls. Because
//!    [`SHADOW_CASCADE_GUARD_TEXELS`] is `2.5` pre-snap and light-space XY snapping shifts the
//!    cascade centre by at most `±0.5` texels, the post-snap guard margin around the slice sphere
//!    is guaranteed to be **`>= 2.0` full shadow texels** on all four borders.
//! 3. **Light-Space Texel-Grid & Depth Quantum Snapping:** Projects the world-space slice sphere
//!    centre `C_world` (computed in `f64` via `DVec3` / `DQuat`) into `R_light`, snaps
//!    `(c_light.x, c_light.y)` to integer multiples of `world_texel_size`, and snaps `c_light.z` to
//!    `z_snap_quantum` with a fixed orthographic depth span (paired with vertex-stage upstream
//!    pancaking `clip.z = max(clip.z, 0.0)`), keeping every stationary world point locked to a
//!    constant sub-texel phase `(u mod 1, v mod 1)`.
//!
//! ### Vertex-Stage Pancaking Limitation (`clip.z = max(clip.z, 0.0)`)
//! Clamping `clip.z` per vertex in `shadow3d.wgsl` projects casters located completely upstream of
//! the cascade orthographic near plane (`clip.z < 0.0`, i.e. closer to the directional light than
//! `z_max_light`) onto `z_ndc = 0.0` so tall off-frustum occluders still cast shadows without
//! unbounded depth spans (which would degrade 24-bit `Depth24Plus` precision). Note that if a
//! single *large* caster triangle straddles `clip.z = 0.0` (one vertex `< 0.0` and another `> 0.0`),
//! clamping only the upstream vertex alters interpolated depth nonlinearly across that triangle's
//! interior. Keeping [`DirectionalShadowConfig3d::depth_padding`] (`40.0 m` default) larger than
//! individual near-scene caster triangles keeps local geometry inside `[0.0, 1.0]` un-clamped while
//! reserving pancaking for distant upstream occluders.

use engine_core::Transform;
use glam::{DQuat, DVec3, Mat4, UVec2, Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};

use super::projection::{Camera3d, Frustum3d, Projection3d};
use super::vertex::Aabb3d;

/// Maximum number of directional shadow cascades packed into the WebGL2-safe 2D shadow atlas (`2`).
pub const MAX_DIRECTIONAL_SHADOW_CASCADES: usize = 2;

/// Minimum supported square resolution `S` per directional shadow cascade (`256`).
pub const MIN_SHADOW_CASCADE_RESOLUTION: u32 = 256;

/// Maximum supported square resolution `S` per directional shadow cascade (`2,048`).
///
/// Actual per-cascade resolution is additionally clamped so
/// `cascade_resolution * cascade_count <= max_texture_dimension_2d` (for example, `1,024` per
/// cascade -> `2,048 × 1,024` for 2 cascades on a spec-minimum WebGL2 `MAX_TEXTURE_SIZE = 2,048`
/// adapter; see [`WEBGL2_SPEC_MIN_MAX_TEXTURE_DIMENSION_2D`]).
pub const MAX_SHADOW_CASCADE_RESOLUTION: u32 = 2_048;

/// Guaranteed WebGL2 / OpenGL ES 3.0 minimum `MAX_TEXTURE_SIZE` (`2,048`), matching
/// `wgpu::Limits::downlevel_webgl2_defaults().max_texture_dimension_2d`.
pub const WEBGL2_SPEC_MIN_MAX_TEXTURE_DIMENSION_2D: u32 = 2_048;

/// Pre-snap per-side guard margin in shadow texels (`2.5`) reserved around each cascade's bounding
/// sphere. After light-space XY snapping shifts the cascade origin by at most `±0.5` texels, the
/// **post-snap** guard margin is strictly **`>= 2.0` texels** on all four tile borders so `3×3`
/// (`±1` texel, `±1.5` texel bilinear footprint) `sampler_comparison` PCF taps never cross cascade
/// tile seams.
pub const SHADOW_CASCADE_GUARD_TEXELS: f32 = 2.5;

/// Guaranteed post-snap minimum guard margin in shadow texels (`2.5 - 0.5 = 2.0`).
pub const POST_SNAP_MIN_GUARD_TEXELS: f32 = 2.0;

/// Maximum finite camera / projection coordinate magnitude (`1,000,000 m`) accepted by the shadow
/// planner before rejecting extreme inputs cleanly (`None`) to prevent `f32`/`f64` precision loss.
const MAX_PLANNER_WORLD_COORD_M: f64 = 1.0e6;

/// Number of active square directional shadow cascades (`ADR-0010` Milestone `M4`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShadowCascadeCount3d {
    /// Single stabilized `S × S` square directional shadow cascade covering `[near, max_distance]`.
    One = 1,
    /// Two stabilized texel-snapped square cascades packed side-by-side (`2*S × S` atlas).
    #[default]
    Two = 2,
}

impl ShadowCascadeCount3d {
    /// Active cascade count (`1` or `2`).
    #[inline]
    pub const fn count(self) -> usize {
        match self {
            Self::One => 1,
            Self::Two => 2,
        }
    }
}

/// GPU-free configuration parameters for stabilized directional cascaded shadows (`ADR-0010` `M4`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DirectionalShadowConfig3d {
    /// Number of active square cascades (`One` or `Two`).
    pub cascades: ShadowCascadeCount3d,
    /// Requested per-cascade square resolution `S` in texels (clamped to
    /// `256..=min(2048, max_texture_dimension_2d / cascades)`, default `1024`).
    pub cascade_resolution: u32,
    /// Maximum view-space shadow distance in metres (`> near`, default `28.0`). Shadows fade
    /// smoothly to `1.0` across `[0.9 * max_distance, max_distance]` and evaluate unoccluded
    /// (`v_k = 1.0`) beyond `max_distance`.
    pub max_distance: f32,
    /// Practical split blend factor `λ ∈ [0, 1]` between uniform (`0.0`) and logarithmic (`1.0`)
    /// cascade split distances when `cascades == Two` (default `0.65`).
    pub split_lambda: f32,
    /// Upstream caster reach in metres added behind each cascade sphere along `+L` so tall
    /// out-of-frustum casters remain un-clamped inside `[0, 1]` depth (default `40.0`, clamped to
    /// `4.0..=2048.0`; casters even further upstream clamp onto `z_ndc = 0.0` via vertex-shader
    /// pancaking).
    pub depth_padding: f32,
    /// Coarse quantization quantum in metres for `c_light.z` so camera motion along the light ray
    /// never perturbs comparison depth frame-to-frame (default `4.0`, clamped to `0.25..=256.0`).
    pub z_snap_quantum: f32,
    /// Receiver world-space normal-offset bias expressed in cascade shadow texels (default `0.85`,
    /// clamped to `0.0..=8.0`).
    pub normal_bias_texels: f32,
    /// Physical world-space receiver depth bias in **metres** subtracted along the light ray before
    /// depth comparison (`default 0.015` = `15 mm`, clamped to `0.0..=1.0` m). Converted per cascade
    /// to normalized `[0, 1]` NDC depth via `receiver_depth_bias_m / depth_span_m` so raising
    /// [`Self::depth_padding`] never inflates the physical shadow detachment gap.
    pub receiver_depth_bias_m: f32,
    /// Hardware rasterizer `wgpu::DepthBiasState::constant` integer depth bias (default `2`,
    /// clamped to `0..=32`).
    pub constant_depth_bias: i32,
    /// Hardware rasterizer `wgpu::DepthBiasState::slope_scale` depth bias (default `1.75`,
    /// clamped to `0.0..=16.0`).
    pub slope_depth_bias: f32,
    /// Enables 9-tap (`3×3`) `textureSampleCompareLevel` PCF filtering (`true` default; `false`
    /// uses a single texel-snapped comparison tap).
    pub pcf_3x3: bool,
}

impl Default for DirectionalShadowConfig3d {
    fn default() -> Self {
        Self {
            cascades: ShadowCascadeCount3d::Two,
            cascade_resolution: 1_024,
            max_distance: 28.0,
            split_lambda: 0.65,
            depth_padding: 40.0,
            z_snap_quantum: 4.0,
            normal_bias_texels: 0.85,
            receiver_depth_bias_m: 0.015,
            constant_depth_bias: 2,
            slope_depth_bias: 1.75,
            pcf_3x3: true,
        }
    }
}

/// One computed, texel-snapped directional shadow cascade ready for shadow-pass rendering and
/// fragment-shader comparison lookup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StabilizedShadowCascade3d {
    /// Right-handed world-to-cascade `[0, 1]`-depth orthographic `view_proj` matrix.
    pub view_proj: Mat4,
    /// Slice near distance in camera view metres (`-z_view >= split_near`).
    pub split_near: f32,
    /// Slice far distance in camera view metres (`-z_view <= split_far`).
    pub split_far: f32,
    /// Quantized pose-invariant frustum-slice bounding-sphere radius `R` in metres.
    pub sphere_radius: f32,
    /// World-space metres spanned by a single shadow-map texel (`(2 * R) / (S - 5)`).
    pub world_texel_size: f32,
    /// Total orthographic light-space depth span `z_max_light - z_min_light` in metres (`>= 1.0`).
    pub depth_span_m: f32,
    /// Cascade-specific `[0, 1]` NDC comparison depth bias (`receiver_depth_bias_m / depth_span_m`).
    pub receiver_depth_bias_ndc: f32,
    /// Target `[x, y, width, height]` pixel viewport inside the 2D shadow atlas texture.
    pub viewport_rect: [u32; 4],
    /// `[scale_u, scale_v, offset_u, offset_v]` mapping `[0, 1]²` cascade tile UV -> atlas UV.
    pub atlas_uv_scale_offset: [f32; 4],
    /// `[u_min, v_min, u_max, v_max]` inner atlas UV clamp rect inset by `1.5` texels so `3×3` PCF
    /// `±1`-texel offsets (`±1.5`-texel hardware-bilinear footprint) never sample across the
    /// Cascade 0 / Cascade 1 seam.
    pub atlas_uv_bounds: [f32; 4],
}

impl Default for StabilizedShadowCascade3d {
    fn default() -> Self {
        Self {
            view_proj: Mat4::IDENTITY,
            split_near: 0.1,
            split_far: 1.0,
            sphere_radius: 1.0,
            world_texel_size: 1.0,
            depth_span_m: 50.0,
            receiver_depth_bias_ndc: 0.0,
            viewport_rect: [
                0,
                0,
                MIN_SHADOW_CASCADE_RESOLUTION,
                MIN_SHADOW_CASCADE_RESOLUTION,
            ],
            atlas_uv_scale_offset: [1.0, 1.0, 0.0, 0.0],
            atlas_uv_bounds: [0.0, 0.0, 1.0, 1.0],
        }
    }
}

impl StabilizedShadowCascade3d {
    /// Projects a world-space point into this cascade's local `[0, S]²` tile texel coordinates and
    /// `[0, 1]` comparison depth (`(tile_texel_xy, depth_ndc)`).
    #[inline]
    pub fn project_world_to_tile_texel(
        &self,
        world_pos: Vec3,
        cascade_resolution: u32,
    ) -> (Vec2, f32) {
        let clip = self.view_proj * Vec4::new(world_pos.x, world_pos.y, world_pos.z, 1.0);
        let inv_w = if clip.w.abs() > 1e-8 {
            1.0 / clip.w
        } else {
            1.0
        };
        let ndc = clip.truncate() * inv_w;
        let u_tile = ndc.x * 0.5 + 0.5;
        let v_tile = 0.5 - ndc.y * 0.5;
        let s = cascade_resolution.max(1) as f32;
        (Vec2::new(u_tile * s, v_tile * s), ndc.z)
    }

    /// Returns `true` when `world_pos` projects within this cascade's guaranteed post-snap inner
    /// tile bounds (`[POST_SNAP_MIN_GUARD_TEXELS, S - POST_SNAP_MIN_GUARD_TEXELS]²`, i.e.
    /// `>= 2.0` full shadow texels inside every border) and `[0, 1]` depth so all 9 taps of a
    /// `3×3` bilinear PCF kernel are valid without seam bleed.
    #[inline]
    pub fn contains_world_point_for_pcf(&self, world_pos: Vec3, cascade_resolution: u32) -> bool {
        let (texel_xy, depth) = self.project_world_to_tile_texel(world_pos, cascade_resolution);
        let guard = POST_SNAP_MIN_GUARD_TEXELS;
        let hi = (cascade_resolution.max(MIN_SHADOW_CASCADE_RESOLUTION) as f32) - guard;
        texel_xy.x >= guard
            && texel_xy.x <= hi
            && texel_xy.y >= guard
            && texel_xy.y <= hi
            && (0.0..=1.0).contains(&depth)
    }

    /// Positive-vertex (`p-vertex`) shadow-caster AABB culling test against the 5 lateral + far
    /// half-spaces of [`Self::view_proj`] (`[left, right, bottom, top, far]`, intentionally
    /// omitting `near` so upstream casters closer to the light than `z_ndc = 0.0` reach vertex-stage
    /// `clip.z = max(clip.z, 0.0)` pancaking without false CPU culling).
    pub fn intersects_aabb_shadow_caster(&self, aabb: &Aabb3d) -> bool {
        if !aabb.is_valid() {
            return false;
        }
        let frustum = Frustum3d::from_view_proj(self.view_proj);
        for &plane_idx in &[0usize, 1, 2, 3, 5] {
            let pl = &frustum.planes[plane_idx];
            let px = if pl.normal.x >= 0.0 {
                aabb.max.x
            } else {
                aabb.min.x
            };
            let py = if pl.normal.y >= 0.0 {
                aabb.max.y
            } else {
                aabb.min.y
            };
            let pz = if pl.normal.z >= 0.0 {
                aabb.max.z
            } else {
                aabb.min.z
            };
            if pl.signed_distance(Vec3::new(px, py, pz)) < 0.0 {
                return false;
            }
        }
        true
    }
}

/// Complete per-frame stabilized directional shadow plan for 1 or 2 cascades (`ADR-0010` `M4`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StabilizedDirectionalShadowPlan3d {
    /// Active cascade count (`1` or `2`).
    pub cascade_count: usize,
    /// Per-cascade square resolution `S` (`256..=2048`, respecting `max_texture_dimension_2d`).
    pub cascade_resolution: u32,
    /// Total 2D shadow atlas dimensions (`(S, S)` for 1 cascade, `(2*S, S)` for 2 cascades).
    pub atlas_size: UVec2,
    /// Sanitized unit vector **toward** the shadow-casting directional light in Y-up space.
    pub light_direction_yup: Vec3,
    /// Sanitized maximum view-space shadow distance in metres.
    pub max_distance: f32,
    /// Sanitized receiver normal-offset bias in shadow texels.
    pub normal_bias_texels: f32,
    /// Sanitized physical receiver depth bias in metres.
    pub receiver_depth_bias_m: f32,
    /// Sanitized hardware rasterizer constant depth bias (`0..=32`).
    pub constant_depth_bias: i32,
    /// Sanitized hardware rasterizer slope-scale depth bias.
    pub slope_depth_bias: f32,
    /// Whether `3×3` 9-tap PCF is enabled (`false` = single comparison tap).
    pub pcf_3x3: bool,
    /// Per-cascade matrices, texel sizes, depth biases, viewports, and atlas UV rects
    /// (`0..cascade_count` active).
    pub cascades: [StabilizedShadowCascade3d; MAX_DIRECTIONAL_SHADOW_CASCADES],
}

/// Panic-free finiteness-checked `f64` clamp (never invokes `f32::clamp` / `f64::clamp`).
#[inline]
fn checked_clamp_f64(v: f64, lo: f64, hi: f64) -> Option<f64> {
    if !(v.is_finite() && lo.is_finite() && hi.is_finite() && lo <= hi) {
        return None;
    }
    Some(if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    })
}

#[inline]
fn checked_clamp_i32(v: i32, lo: i32, hi: i32) -> Option<i32> {
    if lo > hi {
        return None;
    }
    Some(if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    })
}

/// Builds a deterministic right-handed orthonormal light basis `(x_axis, y_axis, z_axis)` in `f64`
/// anchored at world origin `(0, 0, 0)` where `z_axis = +L` points **toward** the directional light.
///
/// Uses horizontal south `DVec3::Z` (`(0, 0, 1)`) as the primary reference vector across the
/// `|L.z| <= 0.99` sky dome (`> 8.1°` from the horizontal due-north/south poles), guaranteeing
/// `C^∞` continuity with **zero noon/zenith basis pop** as a sun or moon sweeps east (`+X`) ->
/// overhead zenith (`+Y`) -> west (`-X`), and noting the `DVec3::Z -> DVec3::Y` reference switch
/// across `|L.z| = 0.99` near the due-north/south horizon poles.
///
/// For non-finite or zero-length inputs, falls back deterministically to zenith `+Y`.
#[inline]
pub fn build_world_origin_light_basis(direction_toward_light_yup: Vec3) -> (DVec3, DVec3, DVec3) {
    try_build_world_origin_light_basis(direction_toward_light_yup).unwrap_or((
        DVec3::NEG_X,
        DVec3::NEG_Z,
        DVec3::Y,
    ))
}

#[inline]
fn try_build_world_origin_light_basis(
    direction_toward_light_yup: Vec3,
) -> Option<(DVec3, DVec3, DVec3)> {
    if !direction_toward_light_yup.is_finite() {
        return None;
    }
    let raw = DVec3::new(
        f64::from(direction_toward_light_yup.x),
        f64::from(direction_toward_light_yup.y),
        f64::from(direction_toward_light_yup.z),
    );
    let len_sq = raw.length_squared();
    if !(len_sq.is_finite() && len_sq > 1.0e-12) {
        return None;
    }
    let z_axis = raw / libm::sqrt(len_sq);
    // `C^∞` continuous with zero noon/zenith pop across the `|L.z| <= 0.99` sky dome (`> 8.1°` from
    // horizontal due-N/S poles); `DVec3::Z -> DVec3::Y` reference switch across `|L.z| = 0.99`.
    let ref_vec = if z_axis.z.abs() <= 0.99 {
        DVec3::Z
    } else {
        DVec3::Y
    };
    let x_raw = ref_vec.cross(z_axis);
    let x_len_sq = x_raw.length_squared();
    if !(x_len_sq.is_finite() && x_len_sq > 1.0e-20) {
        return None;
    }
    let x_axis = x_raw / libm::sqrt(x_len_sq);
    let y_raw = z_axis.cross(x_axis);
    let y_len_sq = y_raw.length_squared();
    if !(y_len_sq.is_finite() && y_len_sq > 1.0e-20) {
        return None;
    }
    let y_axis = y_raw / libm::sqrt(y_len_sq);
    Some((x_axis, y_axis, z_axis))
}

/// Computes the exact minimal enclosing sphere `(center_view_forward_distance, radius)` in `f64`
/// for a validated symmetric camera frustum slice `[z0, z1]` (`z0 < z1`), completely independent
/// of camera world position and camera orientation.
fn frustum_slice_bounding_sphere_f64(
    projection: Projection3d,
    safe_aspect: f64,
    z0: f64,
    z1: f64,
) -> Option<(f64, f64)> {
    if !(safe_aspect.is_finite() && z0.is_finite() && z1.is_finite() && z0 < z1) {
        return None;
    }
    match projection {
        Projection3d::Perspective { fov_y_radians, .. } => {
            let fov = f64::from(fov_y_radians);
            if !(fov.is_finite() && fov > 1.0e-3 && fov < (std::f64::consts::PI - 1.0e-3)) {
                return None;
            }
            let tan_half_y = libm::tan(fov * 0.5);
            let k2 = tan_half_y * tan_half_y * (1.0 + safe_aspect * safe_aspect);
            if !k2.is_finite() {
                return None;
            }
            let c_unclamped = 0.5 * (z0 + z1) * (1.0 + k2);
            let c_z = if c_unclamped < z1 { c_unclamped } else { z1 };
            let dz = z1 - c_z;
            let r_sq = dz * dz + z1 * z1 * k2;
            if !(r_sq.is_finite() && r_sq > 0.0) {
                return None;
            }
            let r = libm::sqrt(r_sq);
            if !(c_z.is_finite() && r.is_finite() && r > 0.0) {
                return None;
            }
            Some((c_z, r))
        }
        Projection3d::Orthographic { vertical_size, .. } => {
            let v_size = f64::from(vertical_size);
            if !(v_size.is_finite() && v_size > 1.0e-3 && v_size <= MAX_PLANNER_WORLD_COORD_M) {
                return None;
            }
            let half_h = 0.5 * v_size;
            let half_w = half_h * safe_aspect;
            let half_d = 0.5 * (z1 - z0);
            let c_z = 0.5 * (z0 + z1);
            let r_sq = half_w * half_w + half_h * half_h + half_d * half_d;
            if !(r_sq.is_finite() && r_sq > 0.0) {
                return None;
            }
            let r = libm::sqrt(r_sq);
            if !(c_z.is_finite() && r.is_finite() && r > 0.0) {
                return None;
            }
            Some((c_z, r))
        }
    }
}

/// Computes stabilized, texel-snapped directional shadow cascades (`1` or `2` square tiles) under
/// the guaranteed spec-minimum WebGL2 2D texture limit
/// ([`WEBGL2_SPEC_MIN_MAX_TEXTURE_DIMENSION_2D`] = `2,048`).
///
/// Returns `None` cleanly (zero panics, zero non-finite matrices) when any camera, transform,
/// light-direction, or configuration parameter is non-finite or geometrically degenerate.
#[inline]
pub fn compute_stabilized_directional_cascades(
    camera: &Camera3d,
    camera_transform: &Transform,
    aspect: f32,
    direction_toward_light_yup: Vec3,
    config: &DirectionalShadowConfig3d,
) -> Option<StabilizedDirectionalShadowPlan3d> {
    compute_stabilized_directional_cascades_with_limit(
        camera,
        camera_transform,
        aspect,
        direction_toward_light_yup,
        config,
        WEBGL2_SPEC_MIN_MAX_TEXTURE_DIMENSION_2D,
    )
}

/// Computes stabilized, texel-snapped directional shadow cascades (`1` or `2` square tiles)
/// clamped so `atlas_width = cascade_resolution * cascade_count <= max_texture_dimension_2d` and
/// `atlas_height = cascade_resolution <= max_texture_dimension_2d`.
///
/// Returns `None` cleanly (zero panics, zero non-finite matrices) if `max_texture_dimension_2d`
/// cannot fit `MIN_SHADOW_CASCADE_RESOLUTION * cascade_count` or if any input float is non-finite,
/// degenerate, or out of bounds.
pub fn compute_stabilized_directional_cascades_with_limit(
    camera: &Camera3d,
    camera_transform: &Transform,
    aspect: f32,
    direction_toward_light_yup: Vec3,
    config: &DirectionalShadowConfig3d,
    max_texture_dimension_2d: u32,
) -> Option<StabilizedDirectionalShadowPlan3d> {
    let cascade_count = config.cascades.count();
    let count_u32 = cascade_count as u32;
    let min_required_dim = MIN_SHADOW_CASCADE_RESOLUTION.checked_mul(count_u32)?;
    if max_texture_dimension_2d < min_required_dim {
        return None;
    }
    let max_per_cascade = (max_texture_dimension_2d / count_u32).min(MAX_SHADOW_CASCADE_RESOLUTION);
    if max_per_cascade < MIN_SHADOW_CASCADE_RESOLUTION {
        return None;
    }
    let res_s = if config.cascade_resolution < MIN_SHADOW_CASCADE_RESOLUTION {
        MIN_SHADOW_CASCADE_RESOLUTION
    } else if config.cascade_resolution > max_per_cascade {
        max_per_cascade
    } else {
        config.cascade_resolution
    };
    let atlas_width = res_s.checked_mul(count_u32)?;
    let atlas_height = res_s;

    // 1. Strict upfront finiteness & range checks across all camera, transform, light, and config inputs.
    if !(aspect.is_finite() && aspect > 1.0e-4 && aspect <= 1.0e4) {
        return None;
    }
    let safe_aspect = checked_clamp_f64(f64::from(aspect), 0.05, 20.0)?;

    if !camera_transform.position.is_finite() {
        return None;
    }
    let cam_pos_d = DVec3::new(
        f64::from(camera_transform.position.x),
        f64::from(camera_transform.position.y),
        f64::from(camera_transform.position.z),
    );
    if cam_pos_d.x.abs() > MAX_PLANNER_WORLD_COORD_M
        || cam_pos_d.y.abs() > MAX_PLANNER_WORLD_COORD_M
        || cam_pos_d.z.abs() > MAX_PLANNER_WORLD_COORD_M
    {
        return None;
    }

    if !camera_transform.rotation.is_finite() {
        return None;
    }
    let raw_q = DQuat::from_xyzw(
        f64::from(camera_transform.rotation.x),
        f64::from(camera_transform.rotation.y),
        f64::from(camera_transform.rotation.z),
        f64::from(camera_transform.rotation.w),
    );
    let q_len_sq = raw_q.length_squared();
    if !(q_len_sq.is_finite() && q_len_sq > 1.0e-12) {
        return None;
    }
    let cam_rot_d = raw_q.normalize();
    if !cam_rot_d.is_finite() {
        return None;
    }

    let (x_axis, y_axis, z_axis) = try_build_world_origin_light_basis(direction_toward_light_yup)?;
    let light_dir_sanitized = Vec3::new(z_axis.x as f32, z_axis.y as f32, z_axis.z as f32);

    if !(config.max_distance.is_finite()
        && config.max_distance > 0.0
        && config.split_lambda.is_finite()
        && config.depth_padding.is_finite()
        && config.z_snap_quantum.is_finite()
        && config.normal_bias_texels.is_finite()
        && config.receiver_depth_bias_m.is_finite()
        && config.slope_depth_bias.is_finite())
    {
        return None;
    }

    let n64: f64;
    let far64: f64;
    match camera.projection {
        Projection3d::Perspective {
            fov_y_radians,
            near,
            far,
        } => {
            if !(fov_y_radians.is_finite()
                && fov_y_radians > 1.0e-3
                && fov_y_radians < (std::f32::consts::PI - 1.0e-3)
                && near.is_finite()
                && far.is_finite()
                && near > 0.0
                && near < far)
            {
                return None;
            }
            let raw_n = f64::from(near);
            let raw_f = f64::from(far);
            if raw_n > MAX_PLANNER_WORLD_COORD_M {
                return None;
            }
            n64 = if raw_n < 0.01 { 0.01 } else { raw_n };
            far64 = if raw_f > MAX_PLANNER_WORLD_COORD_M {
                MAX_PLANNER_WORLD_COORD_M
            } else {
                raw_f
            };
        }
        Projection3d::Orthographic {
            vertical_size,
            near,
            far,
        } => {
            if !(vertical_size.is_finite()
                && vertical_size > 1.0e-3
                && f64::from(vertical_size) <= MAX_PLANNER_WORLD_COORD_M
                && near.is_finite()
                && far.is_finite()
                && near < far)
            {
                return None;
            }
            let raw_n = f64::from(near);
            let raw_f = f64::from(far);
            if raw_n.abs() > MAX_PLANNER_WORLD_COORD_M {
                return None;
            }
            n64 = raw_n;
            far64 = if raw_f > MAX_PLANNER_WORLD_COORD_M {
                MAX_PLANNER_WORLD_COORD_M
            } else if raw_f < -MAX_PLANNER_WORLD_COORD_M {
                return None;
            } else {
                raw_f
            };
        }
    }

    if !(far64 > n64 && (far64 - n64) >= 1.0e-3) {
        return None;
    }

    let req_max = f64::from(config.max_distance).min(MAX_PLANNER_WORLD_COORD_M);
    let eff_max = if req_max < far64 { req_max } else { far64 };
    let span = eff_max - n64;
    if !(eff_max.is_finite() && span.is_finite() && span >= 1.0e-3) {
        return None;
    }

    let lambda = checked_clamp_f64(f64::from(config.split_lambda), 0.0, 1.0)?;
    let depth_padding = checked_clamp_f64(f64::from(config.depth_padding), 4.0, 2_048.0)?;
    let z_quantum = checked_clamp_f64(f64::from(config.z_snap_quantum), 0.25, 256.0)?;
    let normal_bias_texels =
        checked_clamp_f64(f64::from(config.normal_bias_texels), 0.0, 8.0)? as f32;
    let receiver_depth_bias_m_f64 =
        checked_clamp_f64(f64::from(config.receiver_depth_bias_m), 0.0, 1.0)?;
    let receiver_depth_bias_m = receiver_depth_bias_m_f64 as f32;
    let constant_depth_bias = checked_clamp_i32(config.constant_depth_bias, 0, 32)?;
    let slope_depth_bias = checked_clamp_f64(f64::from(config.slope_depth_bias), 0.0, 16.0)? as f32;

    let splits: [(f64, f64); MAX_DIRECTIONAL_SHADOW_CASCADES] = if cascade_count == 1 {
        [(n64, eff_max), (eff_max, eff_max)]
    } else {
        let uni = 0.5 * (n64 + eff_max);
        let log_s = if n64 > 1.0e-4 && eff_max > n64 {
            n64 * libm::sqrt(eff_max / n64)
        } else {
            uni
        };
        let margin = if 0.05 * span < 0.1 { 0.05 * span } else { 0.1 };
        let split_1 =
            checked_clamp_f64(uni + lambda * (log_s - uni), n64 + margin, eff_max - margin)?;
        [(n64, split_1), (split_1, eff_max)]
    };

    let full_texels = f64::from(res_s);
    let raw_inner = full_texels - 2.0 * f64::from(SHADOW_CASCADE_GUARD_TEXELS);
    let inner_texels = if raw_inner < 16.0 { 16.0 } else { raw_inner };

    let mut cascades = [StabilizedShadowCascade3d::default(); MAX_DIRECTIONAL_SHADOW_CASCADES];

    for (ci, &(z0, z1)) in splits.iter().enumerate().take(cascade_count) {
        let (c_view_z, r_raw) =
            frustum_slice_bounding_sphere_f64(camera.projection, safe_aspect, z0, z1)?;
        // Quantize `R` upward to an exact `1/64 m` binary fraction (`>= 0.25 m`) so floating-point
        // rounding never alters `R` or `world_texel_size` across frames.
        let r_ceil = libm::ceil(r_raw * 64.0) / 64.0;
        let r_quant = if r_ceil < 0.25 { 0.25 } else { r_ceil };
        let world_texel = (2.0 * r_quant) / inner_texels;
        let half_extent = 0.5 * full_texels * world_texel;
        if !(world_texel.is_finite()
            && world_texel > 0.0
            && half_extent.is_finite()
            && half_extent > 0.0)
        {
            return None;
        }

        // Rigid camera view-to-world transformation of `(0, 0, -c_view_z)` computed strictly in `f64`!
        let c_world: DVec3 = cam_pos_d + cam_rot_d * DVec3::new(0.0, 0.0, -c_view_z);
        if !c_world.is_finite() {
            return None;
        }

        let cx_light = x_axis.dot(c_world);
        let cy_light = y_axis.dot(c_world);
        let cz_light = z_axis.dot(c_world);

        // Snap light-space XY centre to exact integer multiples of `world_texel` and Z centre to
        // `z_quantum` so stationary world points never drift across shadow texels!
        let snapped_x = libm::floor(cx_light / world_texel + 0.5) * world_texel;
        let snapped_y = libm::floor(cy_light / world_texel + 0.5) * world_texel;
        let snapped_z = libm::floor(cz_light / z_quantum + 0.5) * z_quantum;

        let z_max_light = snapped_z + r_quant + depth_padding + z_quantum;
        let z_min_light = snapped_z - r_quant - z_quantum;
        let raw_depth_span = z_max_light - z_min_light;
        let depth_span = if raw_depth_span < 1.0 {
            1.0
        } else {
            raw_depth_span
        };
        if !(depth_span.is_finite() && depth_span >= 1.0) {
            return None;
        }

        let inv_he = 1.0 / half_extent;
        let inv_dz = 1.0 / depth_span;
        let receiver_depth_bias_ndc = (receiver_depth_bias_m_f64 * inv_dz) as f32;

        // Direct `f64`-assembled `view_proj = Ortho_WebGPU * R_light` so `R_light * P - snapped`
        // suffers zero intermediate `f32` matrix-multiply cancellation:
        //   x_clip = (x_axis · P - snapped_x) / half_extent
        //   y_clip = (y_axis · P - snapped_y) / half_extent
        //   z_clip = (z_max_light - z_axis · P) / depth_span
        let col0 = Vec4::new(
            (x_axis.x * inv_he) as f32,
            (y_axis.x * inv_he) as f32,
            (-z_axis.x * inv_dz) as f32,
            0.0,
        );
        let col1 = Vec4::new(
            (x_axis.y * inv_he) as f32,
            (y_axis.y * inv_he) as f32,
            (-z_axis.y * inv_dz) as f32,
            0.0,
        );
        let col2 = Vec4::new(
            (x_axis.z * inv_he) as f32,
            (y_axis.z * inv_he) as f32,
            (-z_axis.z * inv_dz) as f32,
            0.0,
        );
        let col3 = Vec4::new(
            (-snapped_x * inv_he) as f32,
            (-snapped_y * inv_he) as f32,
            (z_max_light * inv_dz) as f32,
            1.0,
        );
        let view_proj = Mat4::from_cols(col0, col1, col2, col3);

        let scale_u = 1.0 / (cascade_count as f32);
        let offset_u = (ci as f32) * scale_u;
        let inset_u = 1.5 / (atlas_width as f32);
        let inset_v = 1.5 / (atlas_height as f32);

        cascades[ci] = StabilizedShadowCascade3d {
            view_proj,
            split_near: z0 as f32,
            split_far: z1 as f32,
            sphere_radius: r_quant as f32,
            world_texel_size: world_texel as f32,
            depth_span_m: depth_span as f32,
            receiver_depth_bias_ndc,
            viewport_rect: [(ci as u32) * res_s, 0, res_s, res_s],
            atlas_uv_scale_offset: [scale_u, 1.0, offset_u, 0.0],
            atlas_uv_bounds: [
                offset_u + inset_u,
                inset_v,
                offset_u + scale_u - inset_u,
                1.0 - inset_v,
            ],
        };
    }

    // Populate unused slot 1 with slot 0 copy when `cascade_count == 1` so fixed-size GPU uniform
    // arrays always hold finite, well-formed matrices.
    if cascade_count == 1 {
        cascades[1] = cascades[0];
    }

    let max_dist_f32 = eff_max as f32;
    let plan = StabilizedDirectionalShadowPlan3d {
        cascade_count,
        cascade_resolution: res_s,
        atlas_size: UVec2::new(atlas_width, atlas_height),
        light_direction_yup: light_dir_sanitized,
        max_distance: max_dist_f32,
        normal_bias_texels,
        receiver_depth_bias_m,
        constant_depth_bias,
        slope_depth_bias,
        pcf_3x3: config.pcf_3x3,
        cascades,
    };

    if !is_plan_strictly_finite(&plan) {
        return None;
    }
    Some(plan)
}

fn is_plan_strictly_finite(plan: &StabilizedDirectionalShadowPlan3d) -> bool {
    if !(plan.light_direction_yup.is_finite()
        && (plan.light_direction_yup.length() - 1.0).abs() < 1.0e-3
        && plan.max_distance.is_finite()
        && plan.max_distance > 0.0
        && plan.normal_bias_texels.is_finite()
        && plan.receiver_depth_bias_m.is_finite()
        && plan.slope_depth_bias.is_finite())
    {
        return false;
    }
    for c in &plan.cascades {
        if !(c.view_proj.is_finite()
            && c.split_near.is_finite()
            && c.split_far.is_finite()
            && c.split_near < c.split_far
            && c.sphere_radius.is_finite()
            && c.sphere_radius > 0.0
            && c.world_texel_size.is_finite()
            && c.world_texel_size > 0.0
            && c.depth_span_m.is_finite()
            && c.depth_span_m >= 1.0
            && c.receiver_depth_bias_ndc.is_finite()
            && c.receiver_depth_bias_ndc >= 0.0
            && c.atlas_uv_scale_offset.iter().all(|v| v.is_finite())
            && c.atlas_uv_bounds.iter().all(|v| v.is_finite())
            && c.atlas_uv_bounds[0] < c.atlas_uv_bounds[2]
            && c.atlas_uv_bounds[1] < c.atlas_uv_bounds[3])
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;

    fn sub_texel_phase(coord: f32) -> f32 {
        coord.rem_euclid(1.0)
    }

    fn circular_phase_diff(a: f32, b: f32) -> f32 {
        let d = (a - b).abs();
        d.min(1.0 - d)
    }

    #[test]
    fn stationary_world_points_have_zero_texel_crawl_under_camera_translation_and_rotation() {
        let cam = Camera3d {
            projection: Projection3d::Perspective {
                fov_y_radians: 45.0f32.to_radians(),
                near: 0.1,
                far: 80.0,
            },
            ..Camera3d::default()
        };
        let cfg = DirectionalShadowConfig3d {
            cascades: ShadowCascadeCount3d::Two,
            cascade_resolution: 1_024,
            max_distance: 28.0,
            ..DirectionalShadowConfig3d::default()
        };
        let sun_dir = Vec3::new(0.48, 0.76, 0.44).normalize();
        let aspect = 16.0 / 9.0;

        let base_tf = Transform {
            position: Vec3::new(0.0, 2.5, 6.0),
            rotation: Quat::from_euler(glam::EulerRot::YXZ, 0.0, -0.32, 0.0),
            scale: Vec3::ONE,
        };
        let base_plan = compute_stabilized_directional_cascades_with_limit(
            &cam, &base_tf, aspect, sun_dir, &cfg, 4_096,
        )
        .expect("valid base shadow plan");

        let world_probes = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.37, 0.42, -1.83),
            Vec3::new(-2.15, 1.10, 0.75),
        ];

        let base_phases_c0: Vec<(f32, f32)> = world_probes
            .iter()
            .map(|&p| {
                let (uv_px, _) = base_plan.cascades[0]
                    .project_world_to_tile_texel(p, base_plan.cascade_resolution);
                (sub_texel_phase(uv_px.x), sub_texel_phase(uv_px.y))
            })
            .collect();
        let base_phases_c1: Vec<(f32, f32)> = world_probes
            .iter()
            .map(|&p| {
                let (uv_px, _) = base_plan.cascades[1]
                    .project_world_to_tile_texel(p, base_plan.cascade_resolution);
                (sub_texel_phase(uv_px.x), sub_texel_phase(uv_px.y))
            })
            .collect();

        // Sweep 64 sub-pixel & multi-metre camera translations COMBINED with yaw/pitch/roll rotations!
        for step in 1..=64 {
            let t = step as f32 * 0.073;
            let moved_tf = Transform {
                position: Vec3::new(
                    base_tf.position.x + (t * 1.7).sin() * 2.4 + t * 0.031,
                    base_tf.position.y + (t * 0.9).cos() * 0.85,
                    base_tf.position.z + (t * 1.3).sin() * 2.1 - t * 0.019,
                ),
                rotation: Quat::from_euler(
                    glam::EulerRot::YXZ,
                    (t * 1.1).sin() * 1.45,
                    -0.32 + (t * 0.7).cos() * 0.42,
                    (t * 0.5).sin() * 0.25,
                ),
                scale: Vec3::ONE,
            };
            let plan = compute_stabilized_directional_cascades_with_limit(
                &cam, &moved_tf, aspect, sun_dir, &cfg, 4_096,
            )
            .expect("valid moved shadow plan");

            for ci in 0..2 {
                assert_eq!(
                    plan.cascades[ci].sphere_radius.to_bits(),
                    base_plan.cascades[ci].sphere_radius.to_bits(),
                    "cascade {ci} sphere_radius drifted at step {step}"
                );
                assert_eq!(
                    plan.cascades[ci].world_texel_size.to_bits(),
                    base_plan.cascades[ci].world_texel_size.to_bits(),
                    "cascade {ci} world_texel_size drifted at step {step}"
                );
            }

            for (pi, &p) in world_probes.iter().enumerate() {
                let (px0, _) =
                    plan.cascades[0].project_world_to_tile_texel(p, plan.cascade_resolution);
                let du0 = circular_phase_diff(sub_texel_phase(px0.x), base_phases_c0[pi].0);
                let dv0 = circular_phase_diff(sub_texel_phase(px0.y), base_phases_c0[pi].1);
                assert!(
                    du0 < 1e-3 && dv0 < 1e-3,
                    "cascade 0 sub-texel phase crawled at step {step} probe {pi}: du={du0}, dv={dv0}"
                );

                let (px1, _) =
                    plan.cascades[1].project_world_to_tile_texel(p, plan.cascade_resolution);
                let du1 = circular_phase_diff(sub_texel_phase(px1.x), base_phases_c1[pi].0);
                let dv1 = circular_phase_diff(sub_texel_phase(px1.y), base_phases_c1[pi].1);
                assert!(
                    du1 < 1e-3 && dv1 < 1e-3,
                    "cascade 1 sub-texel phase crawled at step {step} probe {pi}: du={du1}, dv={dv1}"
                );
            }
        }
    }

    #[test]
    fn one_vs_two_cascades_enclose_frustum_slices_and_stay_within_webgl2_2048_and_4096_limits() {
        let cam = Camera3d {
            projection: Projection3d::Perspective {
                fov_y_radians: 50.0f32.to_radians(),
                near: 0.15,
                far: 100.0,
            },
            ..Camera3d::default()
        };
        let tf = Transform::from_xyz(3.0, 4.0, 9.0);
        let sun = Vec3::new(-0.35, 0.82, 0.45).normalize();

        // Spec-minimum WebGL2 (`MAX_TEXTURE_SIZE = 2048`):
        // - 1 cascade with requested 8192 clamps to 2048 (`2048 x 2048 <= 2048`).
        // - 2 cascades with requested 2048 clamps `S` to `1024` (`2048 x 1024 <= 2048`)!
        let one_webgl2 = compute_stabilized_directional_cascades(
            &cam,
            &tf,
            16.0 / 9.0,
            sun,
            &DirectionalShadowConfig3d {
                cascades: ShadowCascadeCount3d::One,
                cascade_resolution: 8_192,
                max_distance: 30.0,
                ..DirectionalShadowConfig3d::default()
            },
        )
        .unwrap();
        assert_eq!(one_webgl2.cascade_count, 1);
        assert_eq!(one_webgl2.cascade_resolution, 2_048);
        assert_eq!(one_webgl2.atlas_size, UVec2::new(2_048, 2_048));

        let two_webgl2 = compute_stabilized_directional_cascades(
            &cam,
            &tf,
            16.0 / 9.0,
            sun,
            &DirectionalShadowConfig3d {
                cascades: ShadowCascadeCount3d::Two,
                cascade_resolution: 2_048,
                max_distance: 30.0,
                ..DirectionalShadowConfig3d::default()
            },
        )
        .unwrap();
        assert_eq!(two_webgl2.cascade_count, 2);
        assert_eq!(two_webgl2.cascade_resolution, 1_024);
        assert_eq!(two_webgl2.atlas_size, UVec2::new(2_048, 1_024));
        assert!(
            two_webgl2.atlas_size.x <= WEBGL2_SPEC_MIN_MAX_TEXTURE_DIMENSION_2D
                && two_webgl2.atlas_size.y <= WEBGL2_SPEC_MIN_MAX_TEXTURE_DIMENSION_2D
        );

        // Adapter with `max_texture_dimension_2d = 4096` allows `2 x 2048 = 4096 x 2048`:
        let two_4k = compute_stabilized_directional_cascades_with_limit(
            &cam,
            &tf,
            16.0 / 9.0,
            sun,
            &DirectionalShadowConfig3d {
                cascades: ShadowCascadeCount3d::Two,
                cascade_resolution: 4_096,
                max_distance: 30.0,
                ..DirectionalShadowConfig3d::default()
            },
            4_096,
        )
        .unwrap();
        assert_eq!(two_4k.cascade_resolution, 2_048);
        assert_eq!(two_4k.atlas_size, UVec2::new(4_096, 2_048));
        assert!(
            two_4k.cascades[0].world_texel_size < one_webgl2.cascades[0].world_texel_size * 0.6,
            "near cascade 0 ({}) must have finer texel density than single wide cascade ({})",
            two_4k.cascades[0].world_texel_size,
            one_webgl2.cascades[0].world_texel_size
        );
        assert!(two_webgl2.cascades[0].atlas_uv_bounds[2] < 0.5);
        assert!(two_webgl2.cascades[1].atlas_uv_bounds[0] > 0.5);

        // Verify physical metre receiver depth bias invariant: increasing `depth_padding` from
        // `4.0 m` to `200.0 m` keeps `receiver_depth_bias_ndc * depth_span_m == receiver_depth_bias_m`!
        let pad_4 = compute_stabilized_directional_cascades(
            &cam,
            &tf,
            16.0 / 9.0,
            sun,
            &DirectionalShadowConfig3d {
                depth_padding: 4.0,
                receiver_depth_bias_m: 0.006,
                ..DirectionalShadowConfig3d::default()
            },
        )
        .unwrap();
        let pad_200 = compute_stabilized_directional_cascades(
            &cam,
            &tf,
            16.0 / 9.0,
            sun,
            &DirectionalShadowConfig3d {
                depth_padding: 200.0,
                receiver_depth_bias_m: 0.006,
                ..DirectionalShadowConfig3d::default()
            },
        )
        .unwrap();
        for p in [&pad_4, &pad_200] {
            for c in &p.cascades {
                let physical_m = c.receiver_depth_bias_ndc * c.depth_span_m;
                assert!(
                    (physical_m - 0.006).abs() < 1e-5,
                    "physical bias drifted from 6 mm: {physical_m} (span={})",
                    c.depth_span_m
                );
            }
        }
        assert!(
            pad_200.cascades[0].receiver_depth_bias_ndc
                < pad_4.cascades[0].receiver_depth_bias_ndc * 0.35
        );

        // Verify all 8 corners of Cascade 0 and Cascade 1 view-space frustum slices map strictly
        // inside the post-snap `[2.0, S - 2.0]` PCF guard region across arbitrary camera shifts!
        let aspect = 16.0f32 / 9.0;
        let tan_half_y = (25.0f32.to_radians()).tan();
        for shift_step in 0..16 {
            let shifted_tf = Transform::from_xyz(
                3.0 + shift_step as f32 * 0.019,
                4.0 - shift_step as f32 * 0.013,
                9.0 + shift_step as f32 * 0.023,
            );
            let shifted_plan = compute_stabilized_directional_cascades(
                &cam,
                &shifted_tf,
                aspect,
                sun,
                &DirectionalShadowConfig3d {
                    cascades: ShadowCascadeCount3d::Two,
                    cascade_resolution: 512,
                    max_distance: 30.0,
                    ..DirectionalShadowConfig3d::default()
                },
            )
            .unwrap();
            for ci in 0..2 {
                let c = &shifted_plan.cascades[ci];
                for &z_dist in &[c.split_near, c.split_far] {
                    let hy = z_dist * tan_half_y;
                    let hx = hy * aspect;
                    for sx in [-1.0f32, 1.0] {
                        for sy in [-1.0f32, 1.0] {
                            let corner_world = shifted_tf.position
                                + shifted_tf.rotation * Vec3::new(sx * hx, sy * hy, -z_dist);
                            assert!(
                                c.contains_world_point_for_pcf(
                                    corner_world,
                                    shifted_plan.cascade_resolution
                                ),
                                "cascade {ci} failed >=2.0-texel post-snap guard at corner {corner_world:?} z={z_dist}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn zenith_sun_arc_is_continuous_and_degenerate_cartesian_grid_never_panics_or_emits_nan() {
        // 1. Nit 3: East -> Zenith (+Y) -> West sun arc (`1..=179` degrees elevation in XY plane,
        //    plus slight Z seasonal tilts `0.0` and `0.25`) must have zero basis discontinuity!
        for z_tilt in [0.0f32, 0.25f32] {
            let mut prev_axes: Option<(DVec3, DVec3, DVec3)> = None;
            for deg in 1..=179 {
                let rad = (deg as f32).to_radians();
                let dir = Vec3::new(rad.cos(), rad.sin(), z_tilt).normalize();
                let (x_ax, y_ax, z_ax) = build_world_origin_light_basis(dir);
                assert!((x_ax.length() - 1.0).abs() < 1e-12);
                assert!((y_ax.length() - 1.0).abs() < 1e-12);
                assert!((z_ax.length() - 1.0).abs() < 1e-12);
                assert!(x_ax.dot(y_ax).abs() < 1e-12);
                assert!(x_ax.dot(z_ax).abs() < 1e-12);
                if let Some((px, py, _pz)) = prev_axes {
                    let dx = (x_ax - px).length();
                    let dy = (y_ax - py).length();
                    assert!(
                        dx < 0.05 && dy < 0.05,
                        "zenith sun-arc basis pop at deg={deg} z_tilt={z_tilt}: dx={dx}, dy={dy}"
                    );
                }
                prev_axes = Some((x_ax, y_ax, z_ax));
            }
        }

        // 2. Item 2: >= 4,500-combination adversarial & degenerate cartesian grid across Perspective
        //    & Orthographic, One & Two cascades, NaN, +/-inf, 0, -0, 1e-38, 2^23, 2^24, 1e30, f32::MAX!
        let weird_floats: &[f32] = &[
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
            1.0e-38,
            -1.0e-38,
            0.1,
            10.0,
            8_388_608.0,  // 2^23 (`x + 0.5 == x` in f32!)
            16_777_216.0, // 2^24
            1.0e30,
            -1.0e30,
            f32::MAX,
            f32::MIN,
        ];
        let fovs_and_sizes: &[f32] = &[
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            0.0,
            0.8,
            std::f32::consts::PI,
            std::f32::consts::TAU,
            1.0e30,
        ];
        let aspects: &[f32] = &[
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            0.0,
            1.777,
            1.0e30,
        ];

        let valid_tf = Transform::from_xyz(0.0, 2.0, 5.0);
        let valid_sun = Vec3::new(0.3, 0.8, 0.5).normalize();
        let mut tested_combinations = 0usize;
        let mut some_count = 0usize;

        for &cascades in &[ShadowCascadeCount3d::One, ShadowCascadeCount3d::Two] {
            let cfg = DirectionalShadowConfig3d {
                cascades,
                cascade_resolution: 512,
                max_distance: 28.0,
                ..DirectionalShadowConfig3d::default()
            };
            for &near in weird_floats {
                for &far in weird_floats {
                    for &param in &[0.8f32, 0.0, std::f32::consts::PI, f32::NAN, f32::INFINITY] {
                        let persp_cam = Camera3d {
                            projection: Projection3d::Perspective {
                                fov_y_radians: param,
                                near,
                                far,
                            },
                            ..Camera3d::default()
                        };
                        let ortho_cam = Camera3d {
                            projection: Projection3d::Orthographic {
                                vertical_size: param,
                                near,
                                far,
                            },
                            ..Camera3d::default()
                        };
                        for cam in [&persp_cam, &ortho_cam] {
                            tested_combinations += 1;
                            if let Some(plan) = compute_stabilized_directional_cascades(
                                cam, &valid_tf, 1.6, valid_sun, &cfg,
                            ) {
                                some_count += 1;
                                assert!(
                                    is_plan_strictly_finite(&plan),
                                    "non-finite plan returned for cam={:?}",
                                    cam.projection
                                );
                            }
                        }
                    }
                }
            }
            for &fov_or_sz in fovs_and_sizes {
                for &asp in aspects {
                    tested_combinations += 1;
                    let cam = Camera3d {
                        projection: Projection3d::Perspective {
                            fov_y_radians: fov_or_sz,
                            near: 0.1,
                            far: 50.0,
                        },
                        ..Camera3d::default()
                    };
                    if let Some(plan) = compute_stabilized_directional_cascades(
                        &cam, &valid_tf, asp, valid_sun, &cfg,
                    ) {
                        some_count += 1;
                        assert!(is_plan_strictly_finite(&plan));
                    }
                }
            }
        }

        // Also sweep degenerate transforms, light vectors, limits, and config fields:
        for bad_tf in [
            Transform::from_xyz(f32::NAN, 0.0, 0.0),
            Transform::from_xyz(f32::INFINITY, 0.0, 0.0),
            Transform::from_xyz(1.0e20, 0.0, 0.0),
            Transform {
                position: Vec3::ZERO,
                rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0),
                scale: Vec3::ONE,
            },
            Transform {
                position: Vec3::ZERO,
                rotation: Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0),
                scale: Vec3::ONE,
            },
        ] {
            assert!(
                compute_stabilized_directional_cascades(
                    &Camera3d::default(),
                    &bad_tf,
                    1.6,
                    valid_sun,
                    &DirectionalShadowConfig3d::default(),
                )
                .is_none()
            );
        }
        for bad_dir in [
            Vec3::ZERO,
            Vec3::splat(f32::NAN),
            Vec3::splat(f32::INFINITY),
        ] {
            assert!(
                compute_stabilized_directional_cascades(
                    &Camera3d::default(),
                    &valid_tf,
                    1.6,
                    bad_dir,
                    &DirectionalShadowConfig3d::default(),
                )
                .is_none()
            );
        }
        assert!(
            compute_stabilized_directional_cascades_with_limit(
                &Camera3d::default(),
                &valid_tf,
                1.6,
                valid_sun,
                &DirectionalShadowConfig3d::default(),
                256, // too small for 2 cascades (`2 * 256 = 512 > 256`) -> clean `None`!
            )
            .is_none()
        );
        assert!(tested_combinations >= 4_500 && some_count > 0);

        // Verify upstream pancaked casters 150 m toward the sun pass `intersects_aabb_shadow_caster`
        // while casters outside the XY shadow column are culled.
        let plan = compute_stabilized_directional_cascades(
            &Camera3d::default(),
            &Transform::from_xyz(0.0, 2.0, 6.0),
            16.0 / 9.0,
            Vec3::Y,
            &DirectionalShadowConfig3d::default(),
        )
        .unwrap();
        let upstream_caster = Aabb3d::new(Vec3::new(-0.5, 149.0, -0.5), Vec3::new(0.5, 151.0, 0.5));
        assert!(
            plan.cascades[0].intersects_aabb_shadow_caster(&upstream_caster),
            "upstream caster along +L must not be near-plane culled before vertex pancaking"
        );
        let far_side_caster =
            Aabb3d::new(Vec3::new(500.0, 0.0, 500.0), Vec3::new(502.0, 2.0, 502.0));
        assert!(!plan.cascades[0].intersects_aabb_shadow_caster(&far_side_caster));
    }
}
