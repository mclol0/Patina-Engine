//! 3D mesh vertex format, WebGL2-safe instancing layout, bounding volumes, MikkTSpace tangent
//! generation, mirrored-winding detection, and [`MeshAsset`] (`ADR-0010` Milestone `M1`).

use std::f64::consts::TAU as TAU_F64;

use bytemuck::{Pod, Zeroable};
use engine_assets::{Asset, Handle};
use engine_core::Color;
use glam::{Mat3, Mat4, Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::material::{StandardMaterial3d, srgb_color_to_linear_rgba};

/// Returns `true` when `world_matrix` reverses 3D triangle orientation (odd number of negative
/// scale / reflection axes: `det(M_3x3) < 0.0`).
///
/// Per `ADR-0010` §3.2, mirrored instances batch into a `FrontFace::Cw` pipeline variant while
/// multiplying `tangent.w` by `-1.0` in the vertex stage.
#[inline]
pub fn is_mirrored_winding(world_matrix: Mat4) -> bool {
    Mat3::from_mat4(world_matrix).determinant() < 0.0
}

/// 64-byte cache-line-aligned 3D vertex (`@location(0)..@location(4)`).
///
/// Uses right-handed glTF 2.0 Y-up coordinates (`+X` east/right, `+Y` up, `+Z` south/toward
/// viewer) in metres (`1.0 == 1.0 m`) and counter-clockwise (`FrontFace::Ccw`) triangle winding.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct Vertex3d {
    /// Local-space position in metres (`1.0 == 1 m`).
    pub position: [f32; 3],
    /// Unit surface normal in local space.
    pub normal: [f32; 3],
    /// Primary texture coordinates (`[0, 1]`, top-left `(0, 0)` per glTF 2.0).
    pub uv0: [f32; 2],
    /// MikkTSpace unit tangent `.xyz` and bitangent handedness sign `.w` (`±1.0`:
    /// `B = cross(N, T.xyz) * T.w`, pointing along glTF normal-map `+Y` green-up `−∂P/∂v`).
    pub tangent: [f32; 4],
    /// Linear RGBA per-vertex colour multiplier (`[1.0; 4]` when untinted).
    pub color0: [f32; 4],
}

impl Vertex3d {
    /// Vertex stride in bytes (`64`).
    pub const STRIDE: u64 = std::mem::size_of::<Self>() as u64;
    /// Byte offset of `position` (`@location(0)`, `Float32x3`).
    pub const OFFSET_POSITION: u64 = 0;
    /// Byte offset of `normal` (`@location(1)`, `Float32x3`).
    pub const OFFSET_NORMAL: u64 = 12;
    /// Byte offset of `uv0` (`@location(2)`, `Float32x2`).
    pub const OFFSET_UV0: u64 = 24;
    /// Byte offset of `tangent` (`@location(3)`, `Float32x4`).
    pub const OFFSET_TANGENT: u64 = 32;
    /// Byte offset of `color0` (`@location(4)`, `Float32x4`).
    pub const OFFSET_COLOR0: u64 = 48;

    /// Constructs a vertex with white `color0` (`[1.0; 4]`).
    #[inline]
    pub const fn new(
        position: [f32; 3],
        normal: [f32; 3],
        uv0: [f32; 2],
        tangent: [f32; 4],
    ) -> Self {
        Self {
            position,
            normal,
            uv0,
            tangent,
            color0: [1.0, 1.0, 1.0, 1.0],
        }
    }

    /// Convenience accessor returning `self.position`.
    #[inline]
    pub const fn pos(&self) -> [f32; 3] {
        self.position
    }
}

impl Default for Vertex3d {
    fn default() -> Self {
        Self::new([0.0; 3], [0.0, 1.0, 0.0], [0.0; 2], [1.0, 0.0, 0.0, 1.0])
    }
}

/// 128-byte WebGL2-safe per-instance GPU payload (`@location(5)..@location(12)`).
///
/// Total vertex + instance attributes = `5 + 8 = 13 <= 16` (`WebGL2` `MAX_VERTEX_ATTRIBS` minimum)
/// without requiring storage buffers (`var<storage>`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct MeshInstanceGpu {
    /// Column 0 of the world model matrix.
    pub model_col0: [f32; 4],
    /// Column 1 of the world model matrix.
    pub model_col1: [f32; 4],
    /// Column 2 of the world model matrix.
    pub model_col2: [f32; 4],
    /// Column 3 of the world model matrix (`.xyz` = world translation).
    pub model_col3: [f32; 4],
    /// `.xyz` = column 0 of inverse-transpose 3×3 normal matrix; `.w` = determinant sign (`±1.0`).
    pub normal_col0: [f32; 4],
    /// `.xyz` = column 1 of inverse-transpose 3×3 normal matrix; `.w` = directional shadow-receiver
    /// opt-out flag (`0.0` = receive directional shadows, `1.0` = opt out / force `v_k = 1.0` when
    /// [`Mesh3d::receive_shadows`] is `false`).
    pub normal_col1: [f32; 4],
    /// `.xyz` = column 2 of inverse-transpose 3×3 normal matrix; `.w` = reserved (`0.0`).
    pub normal_col2: [f32; 4],
    /// Per-instance linear RGBA tint multiplier.
    pub tint_rgba: [f32; 4],
}

impl MeshInstanceGpu {
    /// Instance stride in bytes (`128`).
    pub const STRIDE: u64 = std::mem::size_of::<Self>() as u64;

    /// Builds a GPU instance record from a world model matrix and sRGB tint colour, computing the
    /// exact cofactor/inverse-transpose normal matrix and encoding `sign(det(M_3x3))` in
    /// `normal_col0[3]` so non-uniformly scaled or mirrored nodes shade accurately.
    pub fn from_world_matrix(world: Mat4, tint_srgb: Color) -> Self {
        let m3 = Mat3::from_mat4(world);
        let det = m3.determinant();
        let det_sign = if det < 0.0 { -1.0 } else { 1.0 };
        let normal_mat = if det.abs() > 1e-12 {
            m3.inverse().transpose()
        } else {
            Mat3::IDENTITY
        };
        Self {
            model_col0: world.x_axis.to_array(),
            model_col1: world.y_axis.to_array(),
            model_col2: world.z_axis.to_array(),
            model_col3: world.w_axis.to_array(),
            normal_col0: [
                normal_mat.x_axis.x,
                normal_mat.x_axis.y,
                normal_mat.x_axis.z,
                det_sign,
            ],
            normal_col1: [
                normal_mat.y_axis.x,
                normal_mat.y_axis.y,
                normal_mat.y_axis.z,
                0.0,
            ],
            normal_col2: [
                normal_mat.z_axis.x,
                normal_mat.z_axis.y,
                normal_mat.z_axis.z,
                0.0,
            ],
            tint_rgba: srgb_color_to_linear_rgba(tint_srgb),
        }
    }
}

/// Triangle index buffer supporting automatic 16-bit compaction when vertex indices fit `< 65_535`.
///
/// Note `0xFFFF` is excluded from `U16` compaction because WebGL2 reserves `0xFFFF` as the
/// primitive-restart sentinel index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexBuffer3d {
    /// Compact 16-bit indices (`max_index < 65_535`).
    U16(Vec<u16>),
    /// Full 32-bit indices (`WebGL2` `OES_element_index_uint` / WebGPU native).
    U32(Vec<u32>),
}

impl IndexBuffer3d {
    /// Compacts `indices` into [`Self::U16`] when every index is `< u16::MAX` (`65_535`),
    /// otherwise stores [`Self::U32`].
    pub fn from_u32_auto(indices: Vec<u32>) -> Self {
        let max_idx = indices.iter().copied().max().unwrap_or(0);
        if max_idx < u32::from(u16::MAX) {
            Self::U16(indices.into_iter().map(|i| i as u16).collect())
        } else {
            Self::U32(indices)
        }
    }

    /// Number of indices in the buffer.
    #[inline]
    pub fn len(&self) -> usize {
        match self {
            Self::U16(v) => v.len(),
            Self::U32(v) => v.len(),
        }
    }

    /// Returns `true` when the index buffer is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of complete triangles (`self.len() / 3`).
    #[inline]
    pub fn triangle_count(&self) -> usize {
        self.len() / 3
    }

    /// Returns `true` when backed by `u16` indices.
    #[inline]
    pub fn is_u16(&self) -> bool {
        matches!(self, Self::U16(_))
    }

    /// Reads index `i` widened to `u32`.
    #[inline]
    pub fn get_u32(&self, i: usize) -> Option<u32> {
        match self {
            Self::U16(v) => v.get(i).copied().map(u32::from),
            Self::U32(v) => v.get(i).copied(),
        }
    }

    /// Collects all indices widened to `u32`.
    pub fn to_u32_vec(&self) -> Vec<u32> {
        match self {
            Self::U16(v) => v.iter().copied().map(u32::from).collect(),
            Self::U32(v) => v.clone(),
        }
    }

    /// Raw little-endian byte slice suitable for GPU upload.
    #[inline]
    pub fn raw_bytes(&self) -> &[u8] {
        match self {
            Self::U16(v) => bytemuck::cast_slice(v),
            Self::U32(v) => bytemuck::cast_slice(v),
        }
    }
}

/// 3D axis-aligned bounding box in metres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Aabb3d {
    /// Minimum corner (`<= max` for non-empty bounds).
    pub min: Vec3,
    /// Maximum corner (`>= min` for non-empty bounds).
    pub max: Vec3,
}

impl Aabb3d {
    /// Inverted empty sentinel AABB ready for point accumulation.
    pub const EMPTY: Self = Self {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };

    /// Constructs an AABB from explicit `min` and `max` corners.
    #[inline]
    pub const fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    /// Computes the tight AABB enclosing `points` (or zero AABB at origin if empty).
    pub fn from_points<I: IntoIterator<Item = Vec3>>(points: I) -> Self {
        let mut acc = Self::EMPTY;
        for p in points {
            acc.min = acc.min.min(p);
            acc.max = acc.max.max(p);
        }
        if acc.is_valid() {
            acc
        } else {
            Self::new(Vec3::ZERO, Vec3::ZERO)
        }
    }

    /// Returns `true` when `min <= max` on all axes and all components are finite.
    #[inline]
    pub fn is_valid(&self) -> bool {
        self.min.is_finite()
            && self.max.is_finite()
            && self.min.x <= self.max.x
            && self.min.y <= self.max.y
            && self.min.z <= self.max.z
    }

    /// Geometric centre `(min + max) * 0.5`.
    #[inline]
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    /// Non-negative half-extents `(max - min) * 0.5`.
    #[inline]
    pub fn half_extents(&self) -> Vec3 {
        ((self.max - self.min) * 0.5).max(Vec3::ZERO)
    }

    /// Full extents `max - min`.
    #[inline]
    pub fn size(&self) -> Vec3 {
        (self.max - self.min).max(Vec3::ZERO)
    }

    /// Returns the union AABB enclosing both `self` and `other`.
    pub fn union(self, other: Self) -> Self {
        if !self.is_valid() {
            return other;
        }
        if !other.is_valid() {
            return self;
        }
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// Transforms this local AABB by an affine `world` matrix using Arvo's `center + |M| * half`
    /// formulation (exact for affine matrices without evaluating all 8 corners).
    pub fn transformed(&self, world: Mat4) -> Self {
        if !self.is_valid() {
            return Self::new(Vec3::ZERO, Vec3::ZERO);
        }
        let center_ws = world.transform_point3(self.center());
        let h = self.half_extents();
        let abs_x = world.x_axis.truncate().abs();
        let abs_y = world.y_axis.truncate().abs();
        let abs_z = world.z_axis.truncate().abs();
        let half_ws = abs_x * h.x + abs_y * h.y + abs_z * h.z;
        Self {
            min: center_ws - half_ws,
            max: center_ws + half_ws,
        }
    }

    /// Bounding sphere enclosing this AABB.
    #[inline]
    pub fn bounding_sphere(&self) -> BoundingSphere3d {
        if !self.is_valid() {
            return BoundingSphere3d {
                center: Vec3::ZERO,
                radius: 0.0,
            };
        }
        BoundingSphere3d {
            center: self.center(),
            radius: self.half_extents().length(),
        }
    }
}

impl Default for Aabb3d {
    fn default() -> Self {
        Self::new(Vec3::ZERO, Vec3::ZERO)
    }
}

/// 3D bounding sphere (`center`, `radius >= 0`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct BoundingSphere3d {
    /// Sphere centre in metres.
    pub center: Vec3,
    /// Sphere radius in metres.
    pub radius: f32,
}

impl BoundingSphere3d {
    /// Transforms this local sphere by `world` (conservatively scaling `radius` by the largest
    /// basis-axis scale factor of the upper-left 3×3 matrix).
    pub fn transformed(&self, world: Mat4) -> Self {
        let sx = world.x_axis.truncate().length();
        let sy = world.y_axis.truncate().length();
        let sz = world.z_axis.truncate().length();
        let max_scale = sx.max(sy).max(sz);
        Self {
            center: world.transform_point3(self.center),
            radius: (self.radius * max_scale).max(0.0),
        }
    }
}

/// Contiguous indexed triangle range inside a [`MeshAsset`] bound to one material slot.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SubMesh3d {
    /// Starting index in [`MeshAsset::indices`].
    pub first_index: u32,
    /// Number of indices (`multiple of 3`).
    pub index_count: u32,
    /// Base vertex offset added to each index (`0` when submeshes share one merged vertex buffer).
    pub base_vertex: i32,
    /// Index into [`Mesh3d::materials`].
    pub material_slot: usize,
    /// Tight local-space AABB of this submesh's referenced vertices.
    pub aabb: Aabb3d,
}

/// Structural validation errors on a [`MeshAsset`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum MeshValidationError {
    /// Mesh has zero vertices or fewer than 3 indices.
    #[error("mesh must contain at least 3 vertices and 3 indices")]
    EmptyGeometry,
    /// Index count is not divisible by 3.
    #[error("triangle index count ({0}) must be a multiple of 3")]
    NonTriangleIndexCount(usize),
    /// A submesh range extends past the index buffer.
    #[error("submesh [{first}..{end}) exceeds index buffer length {len}")]
    SubMeshOutOfBounds {
        /// Submesh start index.
        first: u32,
        /// Submesh exclusive end index.
        end: u64,
        /// Total index buffer length.
        len: usize,
    },
    /// Referenced vertex index exceeds `vertices.len()`.
    #[error(
        "vertex index {index} (with base_vertex {base_vertex}) out of bounds for {vertex_count} vertices"
    )]
    VertexIndexOutOfBounds {
        /// Raw index value.
        index: u32,
        /// Submesh base vertex offset.
        base_vertex: i32,
        /// Total vertex count.
        vertex_count: usize,
    },
    /// Non-finite vertex attribute encountered.
    #[error("vertex {0} contains non-finite attribute values")]
    NonFiniteVertex(usize),
}

/// Indexed 3D triangle mesh asset managed by [`engine_assets::AssetServer`].
#[derive(Debug, Clone)]
pub struct MeshAsset {
    /// Interleaved 64-byte vertex buffer.
    pub vertices: Vec<Vertex3d>,
    /// Triangle index buffer (`FrontFace::Ccw`).
    pub indices: IndexBuffer3d,
    /// Submesh draw ranges (at least one for a valid mesh).
    pub submeshes: Vec<SubMesh3d>,
    /// Local-space AABB enclosing all vertices.
    pub aabb: Aabb3d,
    /// Tight bounding sphere around `aabb.center()`.
    pub bounding_sphere: BoundingSphere3d,
    /// Optional debug / asset label.
    pub label: Option<String>,
}

impl Asset for MeshAsset {}

impl MeshAsset {
    /// Constructs a single-submesh [`MeshAsset`] from raw vertices and `u32` triangle indices,
    /// automatically compacting indices to `u16` when `< 65_535` and computing tight bounds.
    pub fn from_triangles(
        vertices: Vec<Vertex3d>,
        indices_u32: Vec<u32>,
        label: Option<String>,
    ) -> Self {
        let aabb = Aabb3d::from_points(vertices.iter().map(|v| Vec3::from_array(v.position)));
        let center = aabb.center();
        let max_dist_sq = vertices
            .iter()
            .map(|v| (Vec3::from_array(v.position) - center).length_squared())
            .fold(0.0f32, f32::max);
        let bounding_sphere = BoundingSphere3d {
            center,
            radius: libm::sqrtf(max_dist_sq),
        };
        let index_count = indices_u32.len() as u32;
        let indices = IndexBuffer3d::from_u32_auto(indices_u32);
        let submeshes = vec![SubMesh3d {
            first_index: 0,
            index_count,
            base_vertex: 0,
            material_slot: 0,
            aabb,
        }];
        Self {
            vertices,
            indices,
            submeshes,
            aabb,
            bounding_sphere,
            label,
        }
    }

    /// Constructs a multi-submesh [`MeshAsset`] from merged vertices, `u32` indices, and explicit
    /// [`SubMesh3d`] ranges.
    pub fn from_submeshes(
        vertices: Vec<Vertex3d>,
        indices_u32: Vec<u32>,
        submeshes: Vec<SubMesh3d>,
        label: Option<String>,
    ) -> Self {
        let aabb = Aabb3d::from_points(vertices.iter().map(|v| Vec3::from_array(v.position)));
        let center = aabb.center();
        let max_dist_sq = vertices
            .iter()
            .map(|v| (Vec3::from_array(v.position) - center).length_squared())
            .fold(0.0f32, f32::max);
        let bounding_sphere = BoundingSphere3d {
            center,
            radius: libm::sqrtf(max_dist_sq),
        };
        let indices = IndexBuffer3d::from_u32_auto(indices_u32);
        Self {
            vertices,
            indices,
            submeshes,
            aabb,
            bounding_sphere,
            label,
        }
    }

    /// Validates finite attributes, triangle index divisibility, and submesh/vertex bounds.
    pub fn validate(&self) -> Result<(), MeshValidationError> {
        if self.vertices.len() < 3 || self.indices.len() < 3 || self.submeshes.is_empty() {
            return Err(MeshValidationError::EmptyGeometry);
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(MeshValidationError::NonTriangleIndexCount(
                self.indices.len(),
            ));
        }
        for (vi, v) in self.vertices.iter().enumerate() {
            let finite = Vec3::from_array(v.position).is_finite()
                && Vec3::from_array(v.normal).is_finite()
                && Vec2::from_array(v.uv0).is_finite()
                && Vec4::from_array(v.tangent).is_finite()
                && Vec4::from_array(v.color0).is_finite();
            if !finite {
                return Err(MeshValidationError::NonFiniteVertex(vi));
            }
        }
        let total_indices = self.indices.len();
        let vertex_count = self.vertices.len();
        for sm in &self.submeshes {
            if !sm.index_count.is_multiple_of(3) {
                return Err(MeshValidationError::NonTriangleIndexCount(
                    sm.index_count as usize,
                ));
            }
            let end = u64::from(sm.first_index) + u64::from(sm.index_count);
            if end > total_indices as u64 {
                return Err(MeshValidationError::SubMeshOutOfBounds {
                    first: sm.first_index,
                    end,
                    len: total_indices,
                });
            }
            for k in sm.first_index..(sm.first_index + sm.index_count) {
                let raw = self.indices.get_u32(k as usize).unwrap_or(u32::MAX);
                let resolved = i64::from(raw) + i64::from(sm.base_vertex);
                if resolved < 0 || (resolved as usize) >= vertex_count {
                    return Err(MeshValidationError::VertexIndexOutOfBounds {
                        index: raw,
                        base_vertex: sm.base_vertex,
                        vertex_count,
                    });
                }
            }
        }
        Ok(())
    }
}

/// ECS component attaching a [`MeshAsset`] and per-submesh [`StandardMaterial3d`] handles to an
/// entity whose [`engine_core::Transform`] is authored in right-handed Y-up metres.
#[derive(Debug, Clone)]
pub struct Mesh3d {
    /// Handle to the geometry [`MeshAsset`].
    pub mesh: Handle<MeshAsset>,
    /// Material handles indexed by [`SubMesh3d::material_slot`].
    pub materials: Vec<Handle<StandardMaterial3d>>,
    /// Renders into directional shadow maps when `true` (`M4`).
    pub cast_shadows: bool,
    /// Samples directional shadow maps when `true` (`M4`).
    pub receive_shadows: bool,
    /// Per-entity sRGB tint multiplied onto material base colour.
    pub tint: Color,
}

impl Mesh3d {
    /// Creates a single-material shadow-casting and shadow-receiving 3D mesh component.
    pub fn single(mesh: Handle<MeshAsset>, material: Handle<StandardMaterial3d>) -> Self {
        Self {
            mesh,
            materials: vec![material],
            cast_shadows: true,
            receive_shadows: true,
            tint: Color::WHITE,
        }
    }
}

/// Computes area-weighted smooth vertex normals in right-handed Y-up space (`FrontFace::Ccw`).
pub fn compute_smooth_normals(vertices: &mut [Vertex3d], indices_u32: &[u32]) {
    let mut accum = vec![Vec3::ZERO; vertices.len()];
    for tri in indices_u32.as_chunks::<3>().0 {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= vertices.len() || i1 >= vertices.len() || i2 >= vertices.len() {
            continue;
        }
        let p0 = Vec3::from_array(vertices[i0].position);
        let p1 = Vec3::from_array(vertices[i1].position);
        let p2 = Vec3::from_array(vertices[i2].position);
        let area_normal = (p1 - p0).cross(p2 - p0);
        accum[i0] += area_normal;
        accum[i1] += area_normal;
        accum[i2] += area_normal;
    }
    for (v, n) in vertices.iter_mut().zip(accum) {
        v.normal = n.try_normalize().unwrap_or(Vec3::Y).to_array();
    }
}

#[inline]
fn canonical_bits(x: f32) -> u32 {
    if x == 0.0 {
        0.0f32.to_bits()
    } else {
        x.to_bits()
    }
}

#[inline]
fn vertex_weld_attr_bits(v: &Vertex3d) -> [u32; 8] {
    [
        canonical_bits(v.position[0]),
        canonical_bits(v.position[1]),
        canonical_bits(v.position[2]),
        canonical_bits(v.normal[0]),
        canonical_bits(v.normal[1]),
        canonical_bits(v.normal[2]),
        canonical_bits(v.uv0[0]),
        canonical_bits(v.uv0[1]),
    ]
}

#[inline]
fn reduce_welded_run_u32(run: &[u32], accum_pos: &mut [[Vec3; 2]], accum_neg: &mut [[Vec3; 2]]) {
    if !accum_pos.is_empty() {
        let mut t_sum = Vec3::ZERO;
        let mut b_sum = Vec3::ZERO;
        for &idx in run {
            let entry = accum_pos[idx as usize];
            t_sum += entry[0];
            b_sum += entry[1];
        }
        for &idx in run {
            accum_pos[idx as usize] = [t_sum, b_sum];
        }
    }
    if !accum_neg.is_empty() {
        let mut t_sum = Vec3::ZERO;
        let mut b_sum = Vec3::ZERO;
        for &idx in run {
            let entry = accum_neg[idx as usize];
            t_sum += entry[0];
            b_sum += entry[1];
        }
        for &idx in run {
            accum_neg[idx as usize] = [t_sum, b_sum];
        }
    }
}

#[inline]
fn reduce_welded_run_usize(
    run: &[usize],
    accum_pos: &mut [[Vec3; 2]],
    accum_neg: &mut [[Vec3; 2]],
) {
    if !accum_pos.is_empty() {
        let mut t_sum = Vec3::ZERO;
        let mut b_sum = Vec3::ZERO;
        for &idx in run {
            let entry = accum_pos[idx];
            t_sum += entry[0];
            b_sum += entry[1];
        }
        for &idx in run {
            accum_pos[idx] = [t_sum, b_sum];
        }
    }
    if !accum_neg.is_empty() {
        let mut t_sum = Vec3::ZERO;
        let mut b_sum = Vec3::ZERO;
        for &idx in run {
            let entry = accum_neg[idx];
            t_sum += entry[0];
            b_sum += entry[1];
        }
        for &idx in run {
            accum_neg[idx] = [t_sum, b_sum];
        }
    }
}

#[inline]
fn interior_corner_angle(edge_a: Vec3, edge_b: Vec3) -> f32 {
    let Some(a) = edge_a.try_normalize() else {
        return 0.0;
    };
    let Some(b) = edge_b.try_normalize() else {
        return 0.0;
    };
    libm::acosf(a.dot(b).clamp(-1.0, 1.0))
}

#[inline]
fn orthonormal_fallback_tangent(n: Vec3) -> Vec3 {
    let helper = if n.y.abs() < 0.999 { Vec3::Y } else { Vec3::X };
    helper.cross(n).try_normalize().unwrap_or(Vec3::X)
}

/// Generates **MikkTSpace-convention** tangent frames (`|T.xyz| == 1`, `N · T.xyz == 0`,
/// `T.w ∈ {-1.0, +1.0}`) for right-handed Y-up `FrontFace::Ccw` triangle meshes with glTF 2.0
/// top-left UV coordinates (`ADR-0010` §2.2 & §3.2).
///
/// Follows Mikkelsen's MikkTSpace specification adapted to glTF 2.0 (`s = uv.x`, `t = 1.0 - uv.y`
/// so `+t = −∂P/∂v` aligns with glTF §3.9.3 `+Y`-up normal-map green channel):
/// 1. Evaluates first-order triangle derivatives `(∂P/∂s, ∂P/∂t)`.
/// 2. Accumulates angle-weighted normal-plane projections into lazy orientation-split `O(V)`
///    buffers (`accum_pos` / `accum_neg`: `24 B × V` per active UV orientation, `first_orient`:
///    `1 B × V`) and welds duplicate seam vertices sharing identical `(position, normal, uv0)` and
///    UV handedness sign via in-place `sort_unstable_by` over a compact `order: Vec<u32>`
///    (`4 B × V`, storing zero `36 B` keys and zero `HashMap` buckets — `27.66 MiB` transient peak
///    at `1,000,000` vertices with consistent UV orientation and `50.55 MiB` worst case when a
///    single primitive mixes `+1` and `-1` UV orientations across every vertex).
/// 3. Orthonormalizes via Gram-Schmidt with `T.w = +1.0` when `(N × T) · B >= 0`
///    (`B = cross(N, T.xyz) * T.w`).
pub fn compute_mikktspace_tangents(vertices: &mut [Vertex3d], indices_u32: &[u32]) {
    let n_verts = vertices.len();
    if n_verts == 0 {
        return;
    }

    // `first_orient[vi]`: 0 = untouched, 1 = positive UV det, 2 = negative UV det.
    let mut first_orient: Vec<u8> = vec![0u8; n_verts];
    // Lazily allocated so consistent-UV meshes (either all `+` or all `-`) allocate only one
    // `24 B × V` accumulator (`22.89 MiB` at `V = 1,000,000`), and mixed-UV meshes cap at two
    // (`45.78 MiB` at `V = 1,000,000`) with zero `HashMap` bucket / rehash overhead.
    let mut accum_pos: Vec<[Vec3; 2]> = Vec::new();
    let mut accum_neg: Vec<[Vec3; 2]> = Vec::new();

    for tri in indices_u32.as_chunks::<3>().0 {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= n_verts || i1 >= n_verts || i2 >= n_verts {
            continue;
        }
        let p0 = Vec3::from_array(vertices[i0].position);
        let p1 = Vec3::from_array(vertices[i1].position);
        let p2 = Vec3::from_array(vertices[i2].position);

        let uv0 = Vec2::from_array(vertices[i0].uv0);
        let uv1 = Vec2::from_array(vertices[i1].uv0);
        let uv2 = Vec2::from_array(vertices[i2].uv0);

        let dp1 = p1 - p0;
        let dp2 = p2 - p0;
        // glTF top-left UV -> MikkTSpace bottom-left (s = u, t = 1 - v):
        // dt1 = (1 - uv1.y) - (1 - uv0.y) = uv0.y - uv1.y.
        let ds1 = uv1.x - uv0.x;
        let ds2 = uv2.x - uv0.x;
        let dt1 = uv0.y - uv1.y;
        let dt2 = uv0.y - uv2.y;

        let det = ds1 * dt2 - dt1 * ds2;
        if det.abs() <= 1e-20 {
            continue;
        }
        let orient_positive = det >= 0.0;
        let sign = if orient_positive { 1.0 } else { -1.0 };
        let t_face = (dp1 * dt2 - dp2 * dt1) * sign;
        let b_face = (dp2 * ds1 - dp1 * ds2) * sign;

        let corners = [(i0, p2, p0, p1), (i1, p0, p1, p2), (i2, p1, p2, p0)];
        for (vi, p_prev, p_curr, p_next) in corners {
            let v = &vertices[vi];
            let n = Vec3::from_array(v.normal)
                .try_normalize()
                .unwrap_or(Vec3::Y);
            let alpha = interior_corner_angle(p_prev - p_curr, p_next - p_curr);
            if alpha <= 0.0 {
                continue;
            }
            let t_proj = (t_face - n * n.dot(t_face)).normalize_or_zero();
            let b_proj = (b_face - n * n.dot(b_face)).normalize_or_zero();

            if orient_positive {
                if accum_pos.is_empty() {
                    accum_pos.resize(n_verts, [Vec3::ZERO; 2]);
                }
                accum_pos[vi][0] += t_proj * alpha;
                accum_pos[vi][1] += b_proj * alpha;
                if first_orient[vi] == 0 {
                    first_orient[vi] = 1;
                }
            } else {
                if accum_neg.is_empty() {
                    accum_neg.resize(n_verts, [Vec3::ZERO; 2]);
                }
                accum_neg[vi][0] += t_proj * alpha;
                accum_neg[vi][1] += b_proj * alpha;
                if first_orient[vi] == 0 {
                    first_orient[vi] = 2;
                }
            }
        }
    }

    // Weld duplicate seam vertices sharing identical canonical `(position, normal, uv0)` bits
    // within each UV orientation class via in-place `sort_unstable_by` (`4 B × V` index array).
    if (!accum_pos.is_empty() || !accum_neg.is_empty()) && n_verts > 1 {
        if let Ok(n_u32) = u32::try_from(n_verts) {
            let mut order: Vec<u32> = (0..n_u32).collect();
            order.sort_unstable_by(|&a, &b| {
                vertex_weld_attr_bits(&vertices[a as usize])
                    .cmp(&vertex_weld_attr_bits(&vertices[b as usize]))
                    .then_with(|| a.cmp(&b))
            });
            let mut run_start = 0usize;
            while run_start < n_verts {
                let key = vertex_weld_attr_bits(&vertices[order[run_start] as usize]);
                let mut run_end = run_start + 1;
                while run_end < n_verts
                    && vertex_weld_attr_bits(&vertices[order[run_end] as usize]) == key
                {
                    run_end += 1;
                }
                if run_end - run_start > 1 {
                    reduce_welded_run_u32(
                        &order[run_start..run_end],
                        &mut accum_pos,
                        &mut accum_neg,
                    );
                }
                run_start = run_end;
            }
        } else {
            let mut order: Vec<usize> = (0..n_verts).collect();
            order.sort_unstable_by(|&a, &b| {
                vertex_weld_attr_bits(&vertices[a])
                    .cmp(&vertex_weld_attr_bits(&vertices[b]))
                    .then_with(|| a.cmp(&b))
            });
            let mut run_start = 0usize;
            while run_start < n_verts {
                let key = vertex_weld_attr_bits(&vertices[order[run_start]]);
                let mut run_end = run_start + 1;
                while run_end < n_verts && vertex_weld_attr_bits(&vertices[order[run_end]]) == key {
                    run_end += 1;
                }
                if run_end - run_start > 1 {
                    reduce_welded_run_usize(
                        &order[run_start..run_end],
                        &mut accum_pos,
                        &mut accum_neg,
                    );
                }
                run_start = run_end;
            }
        }
    }

    for (vi, v) in vertices.iter_mut().enumerate() {
        let n = Vec3::from_array(v.normal)
            .try_normalize()
            .unwrap_or(Vec3::Y);
        v.normal = n.to_array();
        let [t_sum, b_sum] = match first_orient[vi] {
            1 => accum_pos[vi],
            2 => accum_neg[vi],
            _ => [Vec3::ZERO; 2],
        };
        let ortho_t = (t_sum - n * n.dot(t_sum))
            .try_normalize()
            .unwrap_or_else(|| orthonormal_fallback_tangent(n));
        let w = if b_sum.length_squared() > 1e-16 && n.cross(ortho_t).dot(b_sum) < 0.0 {
            -1.0
        } else {
            1.0
        };
        v.tangent = [ortho_t.x, ortho_t.y, ortho_t.z, w];
    }
}

/// Deterministic `(sin, cos)` helper on `2π * k / n` evaluated in `f64` via `libm::sincos` so
/// seam endpoints (`k == 0` and `k == n`) wrap identically across all platforms and `wasm32`.
#[inline]
pub(crate) fn circle_sin_cos(k: u32, n: u32) -> (f32, f32) {
    let wrapped = if n > 0 { k % n } else { 0 };
    let angle = TAU_F64 * (f64::from(wrapped) / f64::from(n.max(1)));
    let (s, c) = libm::sincos(angle);
    (s as f32, c as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    #[test]
    fn vertex_and_instance_layouts_match_adr0010_sizes_and_offsets() {
        assert_eq!(std::mem::size_of::<Vertex3d>(), 64);
        assert_eq!(Vertex3d::STRIDE, 64);
        assert_eq!(
            std::mem::offset_of!(Vertex3d, position) as u64,
            Vertex3d::OFFSET_POSITION
        );
        assert_eq!(
            std::mem::offset_of!(Vertex3d, normal) as u64,
            Vertex3d::OFFSET_NORMAL
        );
        assert_eq!(
            std::mem::offset_of!(Vertex3d, uv0) as u64,
            Vertex3d::OFFSET_UV0
        );
        assert_eq!(
            std::mem::offset_of!(Vertex3d, tangent) as u64,
            Vertex3d::OFFSET_TANGENT
        );
        assert_eq!(
            std::mem::offset_of!(Vertex3d, color0) as u64,
            Vertex3d::OFFSET_COLOR0
        );

        assert_eq!(std::mem::size_of::<MeshInstanceGpu>(), 128);
        assert_eq!(MeshInstanceGpu::STRIDE, 128);
    }

    #[test]
    fn index_buffer_auto_compacts_below_webgl2_restart_sentinel() {
        let small = IndexBuffer3d::from_u32_auto(vec![0, 1, 65_534]);
        assert!(small.is_u16());
        assert_eq!(small.raw_bytes().len(), 6);

        // 65_535 == 0xFFFF is WebGL2's primitive restart sentinel -> must promote to U32!
        let restart_edge = IndexBuffer3d::from_u32_auto(vec![0, 1, 65_535]);
        assert!(!restart_edge.is_u16());
        assert_eq!(restart_edge.raw_bytes().len(), 12);
    }

    #[test]
    fn is_mirrored_winding_detects_odd_negative_scales() {
        let rot = Quat::from_axis_angle(Vec3::new(0.3, 0.8, -0.5).normalize(), 1.1);
        let unmirrored =
            Mat4::from_scale_rotation_translation(Vec3::new(2.0, 3.0, 0.5), rot, Vec3::ONE);
        assert!(!is_mirrored_winding(unmirrored));

        let double_neg =
            Mat4::from_scale_rotation_translation(Vec3::new(-2.0, -3.0, 0.5), rot, Vec3::ONE);
        assert!(!is_mirrored_winding(double_neg));

        let single_neg =
            Mat4::from_scale_rotation_translation(Vec3::new(-2.0, 3.0, 0.5), rot, Vec3::ONE);
        assert!(is_mirrored_winding(single_neg));
        let inst = MeshInstanceGpu::from_world_matrix(single_neg, Color::WHITE);
        assert_eq!(inst.normal_col0[3], -1.0);

        let triple_neg =
            Mat4::from_scale_rotation_translation(Vec3::new(-2.0, -3.0, -0.5), rot, Vec3::ONE);
        assert!(is_mirrored_winding(triple_neg));
    }

    #[test]
    fn aabb_arvo_transform_matches_exact_eight_corner_envelope() {
        let local = Aabb3d::new(Vec3::new(-1.5, 0.25, -3.0), Vec3::new(2.5, 4.0, 1.0));
        let m = Mat4::from_scale_rotation_translation(
            Vec3::new(2.0, -0.5, 1.25),
            Quat::from_euler(glam::EulerRot::YXZ, 0.7, -0.4, 0.25),
            Vec3::new(10.0, -3.0, 5.0),
        );
        let arvo = local.transformed(m);

        let corners = [
            Vec3::new(local.min.x, local.min.y, local.min.z),
            Vec3::new(local.max.x, local.min.y, local.min.z),
            Vec3::new(local.min.x, local.max.y, local.min.z),
            Vec3::new(local.max.x, local.max.y, local.min.z),
            Vec3::new(local.min.x, local.min.y, local.max.z),
            Vec3::new(local.max.x, local.min.y, local.max.z),
            Vec3::new(local.min.x, local.max.y, local.max.z),
            Vec3::new(local.max.x, local.max.y, local.max.z),
        ];
        let exact = Aabb3d::from_points(corners.into_iter().map(|c| m.transform_point3(c)));
        assert!((arvo.min - exact.min).abs().max_element() < 1e-5);
        assert!((arvo.max - exact.max).abs().max_element() < 1e-5);
    }

    #[test]
    fn mikktspace_tangents_match_gltf_green_up_and_preserve_mirrored_uv_seams() {
        // Unmirrored +Z quad: top-left (-1,+1,0) uv=(0,0), bottom-right (+1,-1,0) uv=(1,1).
        let mut verts = vec![
            Vertex3d::new([-1.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0], [0.0; 4]),
            Vertex3d::new([1.0, -1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0], [0.0; 4]),
            Vertex3d::new([1.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0], [0.0; 4]),
            Vertex3d::new([-1.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0], [0.0; 4]),
        ];
        let idx = [0u32, 1, 2, 0, 2, 3];
        compute_mikktspace_tangents(&mut verts, &idx);
        for v in &verts {
            let t = Vec3::from_slice(&v.tangent[0..3]);
            let n = Vec3::from_array(v.normal);
            assert!((t - Vec3::X).length() < 1e-5, "T={t:?}");
            assert_eq!(v.tangent[3], 1.0);
            let b = n.cross(t) * v.tangent[3];
            assert!(
                (b - Vec3::Y).length() < 1e-5,
                "B={b:?} must point +Y (glTF green-up)"
            );
        }

        // Horizontally mirrored UV chart on +Z quad (u=1 on left, u=0 on right):
        // T points -X, cross(+Z, -X) = -Y, so T.w MUST flip to -1.0 so B = (-Y)*(-1) = +Y!
        let mut mirrored = vec![
            Vertex3d::new([-1.0, -1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0], [0.0; 4]),
            Vertex3d::new([1.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0], [0.0; 4]),
            Vertex3d::new([1.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0], [0.0; 4]),
            Vertex3d::new([-1.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0], [0.0; 4]),
        ];
        compute_mikktspace_tangents(&mut mirrored, &idx);
        for v in &mirrored {
            let t = Vec3::from_slice(&v.tangent[0..3]);
            let n = Vec3::from_array(v.normal);
            assert!((t - Vec3::NEG_X).length() < 1e-5, "T={t:?}");
            assert_eq!(v.tangent[3], -1.0);
            let b = n.cross(t) * v.tangent[3];
            assert!(
                (b - Vec3::Y).length() < 1e-5,
                "B={b:?} must still point +Y!"
            );
        }
    }

    #[test]
    fn mikktspace_weld_by_sort_welds_same_handed_seams_and_isolates_mirrored_or_mixed_seams() {
        // 1. Two unindexed triangles sharing a duplicate seam vertex with `-0.0` vs `+0.0` coords
        //    and rotated UVs (both positive UV det): weld-by-sort must merge their tangent frames.
        let n = [0.0, 0.0, 1.0];
        let mut same_handed = vec![
            // Tri 0: T0 along +X
            Vertex3d::new([0.0, 0.0, 0.0], n, [0.5, 0.5], [0.0; 4]),
            Vertex3d::new([1.0, 0.0, 0.0], n, [1.0, 0.5], [0.0; 4]),
            Vertex3d::new([0.0, 1.0, 0.0], n, [0.5, 0.0], [0.0; 4]),
            // Tri 1: duplicate seam vertex at (-0.0, +0.0, -0.0) with rotated UV chart (T1 along +Y)
            Vertex3d::new([-0.0, 0.0, -0.0], n, [0.5, 0.5], [0.0; 4]),
            Vertex3d::new([1.0, 0.0, 0.0], n, [0.5, 1.0], [0.0; 4]),
            Vertex3d::new([0.0, 1.0, 0.0], n, [1.0, 0.5], [0.0; 4]),
        ];
        compute_mikktspace_tangents(&mut same_handed, &[0, 1, 2, 3, 4, 5]);
        assert_eq!(
            same_handed[0].tangent, same_handed[3].tangent,
            "duplicate seam vertices with identical canonical (pos, nrm, uv) & handedness must weld"
        );
        let welded_t = Vec3::from_slice(&same_handed[0].tangent[0..3]);
        let expected_diag = Vec3::new(1.0, 1.0, 0.0).normalize();
        assert!(
            (welded_t - expected_diag).length() < 1e-5,
            "expected averaged diagonal tangent {expected_diag:?}, got {welded_t:?}"
        );

        // 2. Duplicate seam vertices across a mirrored UV symmetry plane (`+1` vs `-1` UV det)
        //    must NEVER cancel each other (`T_left = +X, w = +1` vs `T_right = -X, w = -1`).
        let mut sym_seam = vec![
            // Left chart (+det):
            Vertex3d::new([0.0, 0.0, 0.0], n, [0.5, 1.0], [0.0; 4]),
            Vertex3d::new([1.0, 0.0, 0.0], n, [1.0, 1.0], [0.0; 4]),
            Vertex3d::new([0.0, 1.0, 0.0], n, [0.5, 0.0], [0.0; 4]),
            // Right mirrored chart (-det) sharing identical seam vertex `(0,0,0), uv=(0.5,1.0)`:
            Vertex3d::new([0.0, 0.0, 0.0], n, [0.5, 1.0], [0.0; 4]),
            Vertex3d::new([0.0, 1.0, 0.0], n, [0.5, 0.0], [0.0; 4]),
            Vertex3d::new([-1.0, 0.0, 0.0], n, [1.0, 1.0], [0.0; 4]),
        ];
        compute_mikktspace_tangents(&mut sym_seam, &[0, 1, 2, 3, 4, 5]);
        assert_eq!(sym_seam[0].tangent[3], 1.0);
        assert_eq!(sym_seam[3].tangent[3], -1.0);
        assert!((Vec3::from_slice(&sym_seam[0].tangent[0..3]) - Vec3::X).length() < 1e-5);
        assert!((Vec3::from_slice(&sym_seam[3].tangent[0..3]) - Vec3::NEG_X).length() < 1e-5);

        // 3. Single shared vertex referenced by BOTH `+det` and `-det` triangles stays finite & unit.
        let mut shared_mixed = vec![
            Vertex3d::new([0.0, 0.0, 0.0], n, [0.5, 1.0], [0.0; 4]),
            Vertex3d::new([1.0, 0.0, 0.0], n, [1.0, 1.0], [0.0; 4]),
            Vertex3d::new([0.0, 1.0, 0.0], n, [0.5, 0.0], [0.0; 4]),
            Vertex3d::new([-1.0, 0.0, 0.0], n, [1.0, 1.0], [0.0; 4]),
        ];
        compute_mikktspace_tangents(&mut shared_mixed, &[0, 1, 2, 0, 2, 3]);
        for v in &shared_mixed {
            let t = Vec3::from_slice(&v.tangent[0..3]);
            let vn = Vec3::from_array(v.normal);
            assert!((t.length() - 1.0).abs() < 1e-5);
            assert!(t.dot(vn).abs() < 1e-5);
            assert!(v.tangent[3] == 1.0 || v.tangent[3] == -1.0);
        }
    }
}
