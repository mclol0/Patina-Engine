//! Dual-tier GPU compute + CPU fallback frustum culling for `engine_gpu_3d`.
//!
//! - On `Tier1WebGpuCore+` (with `has_compute && has_storage_buffers && has_indirect_draw`):
//!   dispatches [`FRUSTUM_CULL_COMPUTE_WGSL`] (`@compute @workgroup_size(64)`) to write
//!   [`IndirectBatch3d`] (`128 x DrawIndexedIndirectArgs`: 64 Forward+ + 64 CelOutline)
//!   directly into a GPU `STORAGE | INDIRECT` buffer consumed by `draw_indexed_indirect`.
//! - On `Tier0WebGl2Compat`: executes the bit-exact CPU reference [`cull_objects_cpu`] and
//!   skips invisible objects directly without indirect draw calls.

use bytemuck::{Pod, Zeroable};
use engine_gpu::DrawIndexedIndirectArgs;
use glam::{Mat4, Vec3, Vec4};

/// Maximum cullable draw items matching [`crate::MAX_OBJECTS_3D`].
pub const MAX_CULL_OBJECTS_3D: u32 = 64;

/// Six inward-facing unit camera frustum planes extracted from a `[0, 1]` Z `view_proj` matrix.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct FrustumPlanes3d {
    /// Normalized planes `[nx, ny, nz, d]` where `dot(n, p) + d >= 0` is inside the frustum.
    pub planes: [[f32; 4]; 6],
}

impl FrustumPlanes3d {
    /// Extracts normalized Gribb-Hartmann frustum planes from a camera-relative `proj * view`
    /// matrix using WebGPU `[0, 1]` clip-space depth.
    #[must_use]
    pub fn from_view_proj(vp: Mat4) -> Self {
        let r0 = vp.row(0);
        let r1 = vp.row(1);
        let r2 = vp.row(2);
        let r3 = vp.row(3);

        let raw = [
            r3 + r0, // Left:   x + w >= 0
            r3 - r0, // Right:  w - x >= 0
            r3 + r1, // Bottom: y + w >= 0
            r3 - r1, // Top:    w - y >= 0
            r2,      // Near:   z >= 0 (WebGPU [0, 1] depth)
            r3 - r2, // Far:    w - z >= 0
        ];
        let mut planes = [[0.0f32; 4]; 6];
        for (dst, p) in planes.iter_mut().zip(raw.iter()) {
            let n_len = Vec3::new(p.x, p.y, p.z).length();
            let norm = if n_len > 1e-6 {
                *p / n_len
            } else {
                Vec4::new(0.0, 1.0, 0.0, 0.0)
            };
            *dst = norm.to_array();
        }
        Self { planes }
    }

    /// Tests whether a camera-relative bounding sphere `(center, radius)` intersects this frustum.
    #[must_use]
    pub fn sphere_visible(&self, center: [f32; 3], radius: f32) -> bool {
        let r = radius.max(0.0);
        for p in &self.planes {
            let signed_dist = p[0] * center[0] + p[1] * center[1] + p[2] * center[2] + p[3];
            if signed_dist < -r {
                return false;
            }
        }
        true
    }
}

/// Per-frame frustum culling uniform (`112` bytes).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct FrustumCullUniform3d {
    /// Six normalized frustum planes (`[nx, ny, nz, d]`).
    pub planes: [[f32; 4]; 6],
    /// Number of active submitted items (`<= 64`).
    pub item_count: u32,
    /// Explicit alignment padding.
    pub _pad0: u32,
    /// Explicit alignment padding.
    pub _pad1: u32,
    /// Explicit alignment padding.
    pub _pad2: u32,
}

/// Per-object bounding sphere and indirect draw metadata (`32` bytes).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct CullObjectGpu3d {
    /// `xyz` = camera-relative bounding sphere center, `w` = conservative world-space radius.
    pub sphere_center_radius: [f32; 4],
    /// Mesh triangle index count for `DrawIndexedIndirectArgs::index_count`.
    pub index_count: u32,
    /// `1` if this object also draws in `CelOutline3dFeature`, `0` otherwise.
    pub has_outline: u32,
    /// Explicit alignment padding.
    pub _pad0: u32,
    /// Explicit alignment padding.
    pub _pad1: u32,
}

/// Fixed-capacity object cull metadata table (`64 * 32 = 2,048` bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct CullObjectTable3d {
    /// Per-draw object bounding spheres and index counts.
    pub items: [CullObjectGpu3d; 64],
}

impl Default for CullObjectTable3d {
    fn default() -> Self {
        Self {
            items: [CullObjectGpu3d::default(); 64],
        }
    }
}

/// Output indirect draw arguments written by GPU `@compute` frustum culling (or CPU fallback).
///
/// Layout: `forward[0..64]` at byte offsets `0..1280` (20 bytes each), followed by
/// `outline[0..64]` at byte offsets `1280..2560` (`2,560` bytes total).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Pod, Zeroable)]
pub struct IndirectBatch3d {
    /// Forward+ opaque indirect draw arguments (1 slot per object `0..64`).
    pub forward: [DrawIndexedIndirectArgs; 64],
    /// Cel inverted-hull outline indirect draw arguments (1 slot per object `0..64`).
    pub outline: [DrawIndexedIndirectArgs; 64],
}

impl Default for IndirectBatch3d {
    fn default() -> Self {
        Self {
            forward: [DrawIndexedIndirectArgs::default(); 64],
            outline: [DrawIndexedIndirectArgs::default(); 64],
        }
    }
}

impl IndirectBatch3d {
    /// Byte offset (`u64`) of Forward+ indirect draw slot `item_index` (`item_index * 20`).
    #[must_use]
    pub const fn forward_offset_bytes(item_index: u32) -> u64 {
        (item_index as u64) * 20
    }

    /// Byte offset (`u64`) of CelOutline indirect draw slot `item_index` (`(64 + item_index) * 20`).
    #[must_use]
    pub const fn outline_offset_bytes(item_index: u32) -> u64 {
        ((MAX_CULL_OBJECTS_3D + item_index) as u64) * 20
    }

    /// Counts how many items in `0..active_count` survived frustum culling (`instance_count > 0`).
    #[must_use]
    pub fn visible_forward_count(&self, active_count: usize) -> u32 {
        let cap = active_count.min(self.forward.len());
        u32::try_from(
            self.forward[..cap]
                .iter()
                .filter(|args| args.instance_count > 0)
                .count(),
        )
        .unwrap_or(0)
    }
}

const _: () = {
    assert!(std::mem::size_of::<FrustumCullUniform3d>() == 112);
    assert!(std::mem::size_of::<CullObjectGpu3d>() == 32);
    assert!(std::mem::size_of::<CullObjectTable3d>() == 2048);
    assert!(std::mem::size_of::<IndirectBatch3d>() == 2560);
};

/// Transforms a local-space mesh bounding sphere `(center, radius)` by `model` (with extra margin
/// for skinned meshes whose bone animation can bend beyond the rest-pose bounding sphere).
#[must_use]
pub fn world_bounding_sphere_from_model(
    local_center: [f32; 3],
    local_radius: f32,
    model: Mat4,
    is_skinned: bool,
) -> [f32; 4] {
    let world_center = model.transform_point3(Vec3::from_array(local_center));
    let sx = model.x_axis.truncate().length();
    let sy = model.y_axis.truncate().length();
    let sz = model.z_axis.truncate().length();
    let max_scale = sx.max(sy).max(sz);
    // Skinned meshes can sway/bend around their joints; add a conservative 1.35x radius safety margin.
    let margin = if is_skinned { 1.35 } else { 1.02 };
    let world_radius = local_radius.max(0.01) * max_scale * margin;
    [world_center.x, world_center.y, world_center.z, world_radius]
}

/// Bit-exact CPU reference frustum culling matching [`FRUSTUM_CULL_COMPUTE_WGSL`].
#[must_use]
pub fn cull_objects_cpu(
    frustum: &FrustumPlanes3d,
    table: &CullObjectTable3d,
    item_count: u32,
) -> IndirectBatch3d {
    let mut out = IndirectBatch3d::default();
    let active = usize::try_from(item_count.min(MAX_CULL_OBJECTS_3D)).unwrap_or(0);
    for idx in 0..active {
        let obj = table.items[idx];
        let center = [
            obj.sphere_center_radius[0],
            obj.sphere_center_radius[1],
            obj.sphere_center_radius[2],
        ];
        let radius = obj.sphere_center_radius[3];
        let visible = frustum.sphere_visible(center, radius);
        let fwd_instances = u32::from(visible);
        let out_instances = u32::from(visible && obj.has_outline != 0);
        out.forward[idx] = DrawIndexedIndirectArgs {
            index_count: obj.index_count,
            instance_count: fwd_instances,
            first_index: 0,
            base_vertex: 0,
            first_instance: 0,
        };
        out.outline[idx] = DrawIndexedIndirectArgs {
            index_count: obj.index_count,
            instance_count: out_instances,
            first_index: 0,
            base_vertex: 0,
            first_instance: 0,
        };
    }
    out
}

/// `Tier1WebGpuCore+` `@compute` frustum culling shader writing [`IndirectBatch3d`]
/// (`128 x DrawIndexedIndirectArgs`) directly for `draw_indexed_indirect`.
pub const FRUSTUM_CULL_COMPUTE_WGSL: &str = r#"
struct FrustumCullUniform3d {
    planes: array<vec4<f32>, 6>,
    item_count: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

struct CullObjectGpu3d {
    sphere_center_radius: vec4<f32>,
    index_count: u32,
    has_outline: u32,
    _pad0: u32,
    _pad1: u32,
};

struct CullObjectTable3d {
    items: array<CullObjectGpu3d, 64>,
};

struct DrawIndexedIndirectArgsGpu {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};

struct IndirectBatch3d {
    forward: array<DrawIndexedIndirectArgsGpu, 64>,
    outline: array<DrawIndexedIndirectArgsGpu, 64>,
};

@group(0) @binding(0) var<uniform> cull_u: FrustumCullUniform3d;
@group(0) @binding(1) var<uniform> cull_objects: CullObjectTable3d;
@group(0) @binding(2) var<storage, read_write> indirect: IndirectBatch3d;

@compute @workgroup_size(64, 1, 1)
fn cs_frustum_cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if (idx >= 64u) {
        return;
    }

    var fwd_args: DrawIndexedIndirectArgsGpu;
    fwd_args.index_count = 0u;
    fwd_args.instance_count = 0u;
    fwd_args.first_index = 0u;
    fwd_args.base_vertex = 0;
    fwd_args.first_instance = 0u;

    var out_args = fwd_args;

    if (idx < cull_u.item_count) {
        let obj = cull_objects.items[idx];
        let c = obj.sphere_center_radius.xyz;
        let r = max(obj.sphere_center_radius.w, 0.0);
        var visible = true;
        for (var p: u32 = 0u; p < 6u; p = p + 1u) {
            let pl = cull_u.planes[p];
            let dist = dot(pl.xyz, c) + pl.w;
            if (dist < -r) {
                visible = false;
            }
        }
        fwd_args.index_count = obj.index_count;
        fwd_args.instance_count = select(0u, 1u, visible);
        out_args.index_count = obj.index_count;
        out_args.instance_count = select(0u, 1u, visible && obj.has_outline != 0u);
    }

    indirect.forward[idx] = fwd_args;
    indirect.outline[idx] = out_args;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera3d::Camera3d;

    #[test]
    fn frustum_culling_accepts_center_and_rejects_behind_left_right_and_beyond_far() {
        let cam = Camera3d {
            position_world: [0.0, 2.0, 6.0],
            target_world: [0.0, 0.5, 0.0],
            up: [0.0, 1.0, 0.0],
            fov_y_radians: 45.0_f32.to_radians(),
            near: 0.2,
            far: 40.0,
        };
        let vp = cam.view_proj_camera_relative(16.0 / 9.0);
        let frustum = FrustumPlanes3d::from_view_proj(vp);

        let mut table = CullObjectTable3d::default();
        // 0: center target (camera-relative ~ (0, -1.5, -6)) -> visible, with outline
        let center_rel = cam.relative_position([0.0, 0.5, 0.0]);
        table.items[0] = CullObjectGpu3d {
            sphere_center_radius: [center_rel.x, center_rel.y, center_rel.z, 1.0],
            index_count: 36,
            has_outline: 1,
            _pad0: 0,
            _pad1: 0,
        };
        // 1: behind camera (+Z world) -> culled!
        let behind_rel = cam.relative_position([0.0, 2.0, 12.0]);
        table.items[1] = CullObjectGpu3d {
            sphere_center_radius: [behind_rel.x, behind_rel.y, behind_rel.z, 1.0],
            index_count: 36,
            has_outline: 1,
            _pad0: 0,
            _pad1: 0,
        };
        // 2: far off to the right (+25 m X) -> culled!
        let right_rel = cam.relative_position([25.0, 1.0, 0.0]);
        table.items[2] = CullObjectGpu3d {
            sphere_center_radius: [right_rel.x, right_rel.y, right_rel.z, 1.0],
            index_count: 72,
            has_outline: 0,
            _pad0: 0,
            _pad1: 0,
        };
        // 3: beyond far plane (-60 m Z) -> culled!
        let far_rel = cam.relative_position([0.0, 0.5, -60.0]);
        table.items[3] = CullObjectGpu3d {
            sphere_center_radius: [far_rel.x, far_rel.y, far_rel.z, 1.0],
            index_count: 48,
            has_outline: 0,
            _pad0: 0,
            _pad1: 0,
        };

        let batch = cull_objects_cpu(&frustum, &table, 4);
        assert_eq!(batch.forward[0].instance_count, 1);
        assert_eq!(batch.outline[0].instance_count, 1);
        assert_eq!(batch.forward[0].index_count, 36);

        assert_eq!(batch.forward[1].instance_count, 0);
        assert_eq!(batch.outline[1].instance_count, 0);
        assert_eq!(batch.forward[2].instance_count, 0);
        assert_eq!(batch.forward[3].instance_count, 0);
        assert_eq!(batch.visible_forward_count(4), 1);
    }
}
