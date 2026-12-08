//! GPU-free stabilized directional cascaded shadow-map mathematics (`ADR-0010` Milestone `M4`).
//!
//! Eliminates directional shadow-map swimming and shimmering under both camera translation and
//! camera rotation by enforcing three invariants in `f64`:
//! 1. **World-Origin-Anchored Light Basis (`R_light`):** Built solely from the unit directional
//!    light vector `L` in right-handed Y-up space (`+Z_light = +L` toward the light source, with
//!    deterministic zenith fallback when `|L.y| > 0.99`), completely independent of camera pose.
//! 2. **Pose-Invariant Frustum-Slice Bounding Sphere (`R`):** Computed analytically in camera view
//!    space from `(Projection3d, aspect, z_near_slice, z_far_slice)` and quantized upward to an
//!    exact `1/64 m` binary fraction so `world_texel_size = (2 * R) / (S - 2 * GUARD)` never
//!    breathes or jitters by `1 ULP` as the camera pans, tilts, or rolls.
//! 3. **Light-Space Texel-Grid & Depth Quantum Snapping:** Projects the world-space slice sphere
//!    centre `C_world` into `R_light`, snaps `(c_light.x, c_light.y)` to integer multiples of
//!    `world_texel_size`, and snaps `c_light.z` to `z_snap_quantum` with a fixed orthographic depth
//!    span (paired with vertex-stage upstream pancaking `clip.z = max(clip.z, 0.0)`), keeping every
//!    stationary world point locked to a constant sub-texel phase `(u mod 1, v mod 1)`.

use engine_core::Transform;
use glam::{DVec3, Mat4, Quat, UVec2, Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};

use super::projection::{Camera3d, Frustum3d, Projection3d};
use super::vertex::Aabb3d;

/// Maximum number of directional shadow cascades packed into the WebGL2-safe 2D shadow atlas (`2`).
pub const MAX_DIRECTIONAL_SHADOW_CASCADES: usize = 2;

/// Minimum supported square resolution `S` per directional shadow cascade (`256`).
pub const MIN_SHADOW_CASCADE_RESOLUTION: u32 = 256;

/// Maximum supported square resolution `S` per directional shadow cascade (`2,048`, ensuring a
/// 2-cascade `2*S × S` horizontal atlas stays `<= 4,096 × 2,048`, within WebGL2's guaranteed
/// `MAX_TEXTURE_SIZE >= 4,096`).
pub const MAX_SHADOW_CASCADE_RESOLUTION: u32 = 2_048;

/// Per-side guard margin in shadow texels (`2`) reserved around each cascade's bounding sphere so
/// `3×3` (`±1` texel) bilinear `sampler_comparison` PCF taps never cross cascade tile seams.
pub const SHADOW_CASCADE_GUARD_TEXELS: u32 = 2;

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
    /// Per-cascade square resolution `S` in texels (clamped to `256..=2048`, default `1024`).
    pub cascade_resolution: u32,
    /// Maximum view-space shadow distance in metres (`> near`, default `28.0`). Fragments beyond
    /// `max_distance` evaluate unoccluded (`v_k = 1.0`).
    pub max_distance: f32,
    /// Practical split blend factor `λ ∈ [0, 1]` between uniform (`0.0`) and logarithmic (`1.0`)
    /// cascade split distances when `cascades == Two` (default `0.65`).
    pub split_lambda: f32,
    /// Upstream caster reach in metres added behind each cascade sphere along `+L` so tall
    /// out-of-frustum casters project shadows cleanly into the view frustum (default `40.0`;
    /// casters even further upstream clamp onto `z_ndc = 0.0` via vertex-shader pancaking).
    pub depth_padding: f32,
    /// Coarse quantization quantum in metres for `c_light.z` so camera motion along the light ray
    /// never perturbs comparison depth frame-to-frame (default `4.0`).
    pub z_snap_quantum: f32,
    /// Receiver world-space normal-offset bias expressed in cascade shadow texels (default `0.85`).
    pub normal_bias_texels: f32,
    /// Receiver normalized `[0, 1]` comparison depth bias subtracted from `depth_ref` (default `0.0012`).
    pub receiver_depth_bias: f32,
    /// Hardware rasterizer `wgpu::DepthBiasState::constant` integer depth bias (default `2`).
    pub constant_depth_bias: i32,
    /// Hardware rasterizer `wgpu::DepthBiasState::slope_scale` depth bias (default `1.75`).
    pub slope_depth_bias: f32,
    /// Enables 9-tap (`3×3`) `textureSampleCompareLevel` PCF filtering (`true` default; `false`
    /// uses a single hardware bilinear comparison tap).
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
            receiver_depth_bias: 0.0012,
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
    /// World-space metres spanned by a single shadow-map texel (`(2 * R) / (S - 4)`).
    pub world_texel_size: f32,
    /// Target `[x, y, width, height]` pixel viewport inside the 2D shadow atlas texture.
    pub viewport_rect: [u32; 4],
    /// `[scale_u, scale_v, offset_u, offset_v]` mapping `[0, 1]²` cascade tile UV -> atlas UV.
    pub atlas_uv_scale_offset: [f32; 4],
    /// `[u_min, v_min, u_max, v_max]` inner atlas UV clamp rect inset by `1.5` texels so `3×3` PCF
    /// `±1`-texel offsets never sample across the Cascade 0 / Cascade 1 seam.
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

    /// Returns `true` when `world_pos` projects strictly within this cascade's safe inner tile
    /// bounds (`[guard, S - guard]²`) so all 9 taps of a `3×3` PCF kernel are valid.
    #[inline]
    pub fn contains_world_point_for_pcf(&self, world_pos: Vec3, cascade_resolution: u32) -> bool {
        let (texel_xy, depth) = self.project_world_to_tile_texel(world_pos, cascade_resolution);
        let guard = SHADOW_CASCADE_GUARD_TEXELS as f32;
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
    /// Per-cascade square resolution `S` (`256..=2048`).
    pub cascade_resolution: u32,
    /// Total 2D shadow atlas dimensions (`(S, S)` for 1 cascade, `(2*S, S)` for 2 cascades).
    pub atlas_size: UVec2,
    /// Sanitized unit vector **toward** the shadow-casting directional light in Y-up space.
    pub light_direction_yup: Vec3,
    /// Sanitized maximum view-space shadow distance in metres.
    pub max_distance: f32,
    /// Sanitized receiver normal-offset bias in shadow texels.
    pub normal_bias_texels: f32,
    /// Sanitized receiver comparison depth bias in `[0, 1]` NDC depth units.
    pub receiver_depth_bias: f32,
    /// Sanitized hardware rasterizer constant depth bias.
    pub constant_depth_bias: i32,
    /// Sanitized hardware rasterizer slope-scale depth bias.
    pub slope_depth_bias: f32,
    /// Whether `3×3` 9-tap PCF is enabled (`false` = single comparison tap).
    pub pcf_3x3: bool,
    /// Per-cascade matrices, texel sizes, viewports, and atlas UV rects (`0..cascade_count` active).
    pub cascades: [StabilizedShadowCascade3d; MAX_DIRECTIONAL_SHADOW_CASCADES],
}

#[inline]
fn sanitize_f32(val: f32, fallback: f32, min_val: f32, max_val: f32) -> f32 {
    if val.is_finite() {
        val.clamp(min_val, max_val)
    } else {
        fallback.clamp(min_val, max_val)
    }
}

/// Builds a deterministic right-handed orthonormal light basis `(x_axis, y_axis, z_axis)` in `f64`
/// anchored at world origin `(0, 0, 0)` where `z_axis = +L` points **toward** the directional light.
#[inline]
pub fn build_world_origin_light_basis(direction_toward_light_yup: Vec3) -> (DVec3, DVec3, DVec3) {
    let raw = if direction_toward_light_yup.is_finite() {
        DVec3::new(
            f64::from(direction_toward_light_yup.x),
            f64::from(direction_toward_light_yup.y),
            f64::from(direction_toward_light_yup.z),
        )
    } else {
        DVec3::Y
    };
    let len_sq = raw.length_squared();
    let z_axis = if len_sq > 1e-12 {
        raw / libm::sqrt(len_sq)
    } else {
        DVec3::Y
    };
    // Deterministic world reference up vector with singularity-free zenith fallback when `|L.y| > 0.99`.
    let ref_up = if z_axis.y.abs() <= 0.99 {
        DVec3::Y
    } else {
        DVec3::NEG_Z
    };
    let x_raw = ref_up.cross(z_axis);
    let x_axis = x_raw / libm::sqrt(x_raw.length_squared().max(1e-24));
    let y_raw = z_axis.cross(x_axis);
    let y_axis = y_raw / libm::sqrt(y_raw.length_squared().max(1e-24));
    (x_axis, y_axis, z_axis)
}

/// Computes the exact minimal enclosing sphere `(center_view_forward_distance, radius)` in `f64`
/// for a symmetric camera frustum slice `[z0, z1]` (`z0 < z1`), completely independent of camera
/// world position and camera orientation.
fn frustum_slice_bounding_sphere_f64(
    projection: Projection3d,
    safe_aspect: f64,
    z0: f64,
    z1: f64,
) -> (f64, f64) {
    match projection {
        Projection3d::Perspective { fov_y_radians, .. } => {
            let fov = if fov_y_radians.is_finite() {
                f64::from(fov_y_radians).clamp(0.01, std::f64::consts::PI - 0.01)
            } else {
                f64::from(50.0f32.to_radians())
            };
            let tan_half_y = libm::tan(fov * 0.5);
            let k2 = tan_half_y * tan_half_y * (1.0 + safe_aspect * safe_aspect);
            let c_unclamped = 0.5 * (z0 + z1) * (1.0 + k2);
            let c_z = c_unclamped.min(z1);
            let dz = z1 - c_z;
            let r = libm::sqrt(dz * dz + z1 * z1 * k2);
            (c_z, r)
        }
        Projection3d::Orthographic { vertical_size, .. } => {
            let v_size = if vertical_size.is_finite() {
                f64::from(vertical_size.abs()).max(1e-3)
            } else {
                10.0
            };
            let half_h = 0.5 * v_size;
            let half_w = half_h * safe_aspect;
            let half_d = 0.5 * (z1 - z0).max(1e-3);
            let c_z = 0.5 * (z0 + z1);
            let r = libm::sqrt(half_w * half_w + half_h * half_h + half_d * half_d);
            (c_z, r)
        }
    }
}

/// Computes stabilized, texel-snapped directional shadow cascades (`1` or `2` square tiles) for
/// `camera` at `camera_transform` and `direction_toward_light_yup` (`ADR-0010` Milestone `M4`).
pub fn compute_stabilized_directional_cascades(
    camera: &Camera3d,
    camera_transform: &Transform,
    aspect: f32,
    direction_toward_light_yup: Vec3,
    config: &DirectionalShadowConfig3d,
) -> StabilizedDirectionalShadowPlan3d {
    let cascade_count = config.cascades.count();
    let res_s = config
        .cascade_resolution
        .clamp(MIN_SHADOW_CASCADE_RESOLUTION, MAX_SHADOW_CASCADE_RESOLUTION);
    let atlas_width = res_s * (cascade_count as u32);
    let atlas_height = res_s;

    let safe_aspect = if aspect.is_finite() && aspect > 1e-4 {
        f64::from(aspect.clamp(0.05, 20.0))
    } else {
        1.0
    };

    let (proj_near, proj_far) = camera.projection.near_far();
    let near = if matches!(camera.projection, Projection3d::Perspective { .. }) {
        proj_near.max(0.01)
    } else {
        proj_near
    };
    let far = proj_far.max(near + 0.5);
    let max_dist = sanitize_f32(config.max_distance, 28.0, near + 0.5, far);
    let lambda = sanitize_f32(config.split_lambda, 0.65, 0.0, 1.0);
    let depth_padding = f64::from(sanitize_f32(config.depth_padding, 40.0, 4.0, 2_048.0));
    let z_quantum = f64::from(sanitize_f32(config.z_snap_quantum, 4.0, 0.25, 256.0));
    let normal_bias_texels = sanitize_f32(config.normal_bias_texels, 0.85, 0.0, 8.0);
    let receiver_depth_bias = sanitize_f32(config.receiver_depth_bias, 0.0012, 0.0, 0.05);
    let constant_depth_bias = config.constant_depth_bias.clamp(0, 32);
    let slope_depth_bias = sanitize_f32(config.slope_depth_bias, 1.75, 0.0, 16.0);

    let (x_axis, y_axis, z_axis) = build_world_origin_light_basis(direction_toward_light_yup);
    let light_dir_sanitized = Vec3::new(z_axis.x as f32, z_axis.y as f32, z_axis.z as f32);

    let cam_pos = if camera_transform.position.is_finite() {
        camera_transform.position
    } else {
        Vec3::ZERO
    };
    let cam_rot = if camera_transform.rotation.is_finite()
        && camera_transform.rotation.length_squared() > 1e-8
    {
        camera_transform.rotation.normalize()
    } else {
        Quat::IDENTITY
    };

    // Compute practical split distances in `f64` for 1 or 2 cascades.
    let n64 = f64::from(near);
    let m64 = f64::from(max_dist);
    let splits: [(f64, f64); MAX_DIRECTIONAL_SHADOW_CASCADES] = if cascade_count == 1 {
        [(n64, m64), (m64, m64)]
    } else {
        let uni = 0.5 * (n64 + m64);
        let log_s = if n64 > 1e-4 && m64 > n64 {
            n64 * libm::sqrt(m64 / n64)
        } else {
            uni
        };
        let split_1 = (uni + f64::from(lambda) * (log_s - uni)).clamp(n64 + 0.1, m64 - 0.1);
        [(n64, split_1), (split_1, m64)]
    };

    let inner_texels = f64::from(
        res_s
            .saturating_sub(2 * SHADOW_CASCADE_GUARD_TEXELS)
            .max(16),
    );
    let full_texels = f64::from(res_s);

    let mut cascades = [StabilizedShadowCascade3d::default(); MAX_DIRECTIONAL_SHADOW_CASCADES];

    for (ci, &(z0, z1)) in splits.iter().enumerate().take(cascade_count) {
        let (c_view_z, r_raw) =
            frustum_slice_bounding_sphere_f64(camera.projection, safe_aspect, z0, z1);
        // Quantize `R` upward to an exact `1/64 m` binary fraction (>= 0.25 m) so floating-point
        // rounding never alters `R` or `world_texel_size` across frames.
        let r_quant = (libm::ceil(r_raw * 64.0) / 64.0).max(0.25);
        let world_texel = (2.0 * r_quant) / inner_texels;
        let half_extent = 0.5 * full_texels * world_texel;

        // Rigid camera view-to-world transformation of `(0, 0, -c_view_z)` (matching `Camera3d::view_matrix`).
        let c_world_v3 = cam_pos + cam_rot * Vec3::new(0.0, 0.0, -(c_view_z as f32));
        let c_world = DVec3::new(
            f64::from(c_world_v3.x),
            f64::from(c_world_v3.y),
            f64::from(c_world_v3.z),
        );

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
        let depth_span = (z_max_light - z_min_light).max(1.0);

        let inv_he = 1.0 / half_extent;
        let inv_dz = 1.0 / depth_span;

        // Direct `f64`-assembled `view_proj = Ortho_WebGPU * R_light` so `R_light * P - snapped`
        // suffers zero intermediate `f32` matrix-multiply cancellation far from the world origin!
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

    StabilizedDirectionalShadowPlan3d {
        cascade_count,
        cascade_resolution: res_s,
        atlas_size: UVec2::new(atlas_width, atlas_height),
        light_direction_yup: light_dir_sanitized,
        max_distance: max_dist,
        normal_bias_texels,
        receiver_depth_bias,
        constant_depth_bias,
        slope_depth_bias,
        pcf_3x3: config.pcf_3x3,
        cascades,
    }
}

#[cfg(test)]
mod tests {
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
        let base_plan =
            compute_stabilized_directional_cascades(&cam, &base_tf, aspect, sun_dir, &cfg);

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
            let plan =
                compute_stabilized_directional_cascades(&cam, &moved_tf, aspect, sun_dir, &cfg);

            for ci in 0..2 {
                // `sphere_radius` and `world_texel_size` MUST be bit-for-bit invariant!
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
    fn one_vs_two_cascades_enclose_frustum_slices_and_stay_within_webgl2_4096_atlas() {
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

        let one = compute_stabilized_directional_cascades(
            &cam,
            &tf,
            16.0 / 9.0,
            sun,
            &DirectionalShadowConfig3d {
                cascades: ShadowCascadeCount3d::One,
                cascade_resolution: 8_192, // clamped to 2048!
                max_distance: 30.0,
                ..DirectionalShadowConfig3d::default()
            },
        );
        assert_eq!(one.cascade_count, 1);
        assert_eq!(one.cascade_resolution, 2_048);
        assert_eq!(one.atlas_size, UVec2::new(2_048, 2_048));

        let two = compute_stabilized_directional_cascades(
            &cam,
            &tf,
            16.0 / 9.0,
            sun,
            &DirectionalShadowConfig3d {
                cascades: ShadowCascadeCount3d::Two,
                cascade_resolution: 4_096, // clamped to 2048 -> 4096x2048 atlas <= WebGL2 4096!
                max_distance: 30.0,
                ..DirectionalShadowConfig3d::default()
            },
        );
        assert_eq!(two.cascade_count, 2);
        assert_eq!(two.atlas_size, UVec2::new(4_096, 2_048));
        assert!(two.atlas_size.x <= 4_096 && two.atlas_size.y <= 4_096);
        assert!(
            two.cascades[0].world_texel_size < one.cascades[0].world_texel_size * 0.6,
            "near cascade 0 ({}) must have finer texel density than single wide cascade ({})",
            two.cascades[0].world_texel_size,
            one.cascades[0].world_texel_size
        );
        assert!(two.cascades[0].atlas_uv_bounds[2] < 0.5);
        assert!(two.cascades[1].atlas_uv_bounds[0] > 0.5);

        // Verify all 8 corners of Cascade 0 and Cascade 1 view-space frustum slices map inside the
        // safe inner `[2, S - 2]` PCF region!
        let aspect = 16.0f32 / 9.0;
        let tan_half_y = (25.0f32.to_radians()).tan();
        for ci in 0..2 {
            let c = &two.cascades[ci];
            for &z_dist in &[c.split_near, c.split_far] {
                let hy = z_dist * tan_half_y;
                let hx = hy * aspect;
                for sx in [-1.0f32, 1.0] {
                    for sy in [-1.0f32, 1.0] {
                        let corner_world =
                            tf.position + tf.rotation * Vec3::new(sx * hx, sy * hy, -z_dist);
                        assert!(
                            c.contains_world_point_for_pcf(corner_world, two.cascade_resolution),
                            "cascade {ci} failed to enclose frustum corner {corner_world:?} at z={z_dist}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn zenith_sun_orthographic_camera_and_nan_configs_never_produce_non_finite_matrices() {
        let ortho_cam = Camera3d {
            projection: Projection3d::Orthographic {
                vertical_size: 14.0,
                near: -10.0,
                far: 50.0,
            },
            ..Camera3d::default()
        };
        let bad_tf = Transform {
            position: Vec3::new(f32::NAN, 2.0, -3.0),
            rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0),
            scale: Vec3::ZERO,
        };
        let bad_cfg = DirectionalShadowConfig3d {
            cascades: ShadowCascadeCount3d::Two,
            cascade_resolution: 3,
            max_distance: f32::NAN,
            split_lambda: f32::INFINITY,
            depth_padding: -99.0,
            z_snap_quantum: 0.0,
            normal_bias_texels: f32::NAN,
            receiver_depth_bias: f32::NEG_INFINITY,
            constant_depth_bias: -50,
            slope_depth_bias: f32::NAN,
            pcf_3x3: true,
        };

        for dir in [
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::ZERO,
            Vec3::splat(f32::NAN),
            Vec3::new(0.0, 0.9999, 0.001),
        ] {
            let plan = compute_stabilized_directional_cascades(
                &ortho_cam,
                &bad_tf,
                f32::NAN,
                dir,
                &bad_cfg,
            );
            assert_eq!(plan.cascade_resolution, MIN_SHADOW_CASCADE_RESOLUTION);
            assert!(plan.light_direction_yup.is_finite());
            assert!((plan.light_direction_yup.length() - 1.0).abs() < 1e-4);
            for c in &plan.cascades {
                assert!(c.view_proj.is_finite(), "non-finite matrix for dir={dir:?}");
                assert!(c.world_texel_size.is_finite() && c.world_texel_size > 0.0);
            }
        }

        // Verify upstream pancaked casters 150 m toward the sun pass `intersects_aabb_shadow_caster`
        // while casters outside the XY shadow column are culled.
        let sun = Vec3::new(0.0, 1.0, 0.0);
        let plan = compute_stabilized_directional_cascades(
            &Camera3d::default(),
            &Transform::from_xyz(0.0, 2.0, 6.0),
            16.0 / 9.0,
            sun,
            &DirectionalShadowConfig3d::default(),
        );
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
