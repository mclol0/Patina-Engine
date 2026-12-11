//! Deterministic procedural 3D meshes with outward CCW winding and exact unit normals.

use bytemuck::{Pod, Zeroable};
use engine_gpu::{VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode};

/// Packed 32-byte 3D mesh vertex (`position`, `normal`, `uv`).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Vertex3d {
    /// Local-space 3D position (`@location(0)`).
    pub position: [f32; 3],
    /// Outward unit surface normal (`@location(1)`).
    pub normal: [f32; 3],
    /// Texture coordinates (`@location(2)`).
    pub uv: [f32; 2],
}

const _: () = {
    assert!(std::mem::size_of::<Vertex3d>() == 32);
};

impl Vertex3d {
    /// Returns the `engine_gpu` vertex buffer layout for [`Vertex3d`].
    #[must_use]
    pub fn layout() -> VertexBufferLayout {
        VertexBufferLayout {
            array_stride: 32,
            step_mode: VertexStepMode::Vertex,
            attributes: vec![
                VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: VertexFormat::Float32x3,
                },
                VertexAttribute {
                    offset: 12,
                    shader_location: 1,
                    format: VertexFormat::Float32x3,
                },
                VertexAttribute {
                    offset: 24,
                    shader_location: 2,
                    format: VertexFormat::Float32x2,
                },
            ],
        }
    }
}

/// CPU-side indexed 3D mesh data ready to upload into [`crate::Renderer3d`].
#[derive(Debug, Clone, PartialEq)]
pub struct MeshData3d {
    /// Interleaved 32-byte vertices.
    pub vertices: Vec<Vertex3d>,
    /// Counter-clockwise outward triangle list indices (`u32`).
    pub indices: Vec<u32>,
}

/// Generates a smooth UV sphere centered at the origin with outward CCW triangles.
#[must_use]
pub fn generate_uv_sphere(radius: f32, segments: u32, rings: u32) -> MeshData3d {
    let segments = segments.clamp(6, 128);
    let rings = rings.clamp(4, 96);
    let r = radius.max(0.01);

    let stride = segments + 1;
    let mut vertices =
        Vec::with_capacity(usize::try_from((rings + 1).saturating_mul(stride)).unwrap_or(0));
    let mut indices = Vec::with_capacity(
        usize::try_from(rings.saturating_mul(segments).saturating_mul(6)).unwrap_or(0),
    );

    let seg_f = f64::from(segments);
    let ring_f = f64::from(rings);
    for ring in 0..=rings {
        let v = f64::from(ring) / ring_f;
        let phi = v * std::f64::consts::PI;
        let sin_phi = phi.sin();
        let cos_phi = phi.cos();
        for seg in 0..=segments {
            let u = f64::from(seg) / seg_f;
            let theta = u * std::f64::consts::TAU;
            let nx = crate::camera3d::f64_to_f32_camera_rel(sin_phi * theta.cos());
            let ny = crate::camera3d::f64_to_f32_camera_rel(cos_phi);
            let nz = crate::camera3d::f64_to_f32_camera_rel(sin_phi * theta.sin());
            vertices.push(Vertex3d {
                position: [nx * r, ny * r, nz * r],
                normal: [nx, ny, nz],
                uv: [
                    crate::camera3d::f64_to_f32_camera_rel(u),
                    crate::camera3d::f64_to_f32_camera_rel(v),
                ],
            });
        }
    }

    for ring in 0..rings {
        for seg in 0..segments {
            let a = ring * stride + seg;
            let b = (ring + 1) * stride + seg;
            let c = ring * stride + seg + 1;
            let d = (ring + 1) * stride + seg + 1;
            // Outward CCW winding verified by cross product: (c - a) x (b - a) points outward.
            if ring > 0 {
                indices.extend_from_slice(&[a, c, b]);
            }
            if ring + 1 < rings {
                indices.extend_from_slice(&[c, d, b]);
            }
        }
    }

    MeshData3d { vertices, indices }
}

/// Generates a hard-edged 24-vertex box centered at the origin with outward CCW faces.
#[must_use]
pub fn generate_box(half_extents: [f32; 3]) -> MeshData3d {
    let hx = half_extents[0].max(0.01);
    let hy = half_extents[1].max(0.01);
    let hz = half_extents[2].max(0.01);

    let faces: [([[f32; 3]; 4], [f32; 3]); 6] = [
        // +Z front
        (
            [[-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]],
            [0.0, 0.0, 1.0],
        ),
        // -Z back
        (
            [
                [hx, -hy, -hz],
                [-hx, -hy, -hz],
                [-hx, hy, -hz],
                [hx, hy, -hz],
            ],
            [0.0, 0.0, -1.0],
        ),
        // +X right
        (
            [[hx, -hy, hz], [hx, -hy, -hz], [hx, hy, -hz], [hx, hy, hz]],
            [1.0, 0.0, 0.0],
        ),
        // -X left
        (
            [
                [-hx, -hy, -hz],
                [-hx, -hy, hz],
                [-hx, hy, hz],
                [-hx, hy, -hz],
            ],
            [-1.0, 0.0, 0.0],
        ),
        // +Y top
        (
            [[-hx, hy, hz], [hx, hy, hz], [hx, hy, -hz], [-hx, hy, -hz]],
            [0.0, 1.0, 0.0],
        ),
        // -Y bottom
        (
            [
                [-hx, -hy, -hz],
                [hx, -hy, -hz],
                [hx, -hy, hz],
                [-hx, -hy, hz],
            ],
            [0.0, -1.0, 0.0],
        ),
    ];

    let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);

    for (face_idx, (corners, normal)) in faces.iter().enumerate() {
        let base = u32::try_from(face_idx * 4).unwrap_or(0);
        for (corner, uv) in corners.iter().zip(uvs.iter()) {
            vertices.push(Vertex3d {
                position: *corner,
                normal: *normal,
                uv: *uv,
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    MeshData3d { vertices, indices }
}

/// Generates a horizontal XZ ground plane at `y = 0` facing `+Y` with outward CCW winding.
#[must_use]
pub fn generate_ground_plane(half_x: f32, half_z: f32) -> MeshData3d {
    let hx = half_x.max(0.1);
    let hz = half_z.max(0.1);
    let n = [0.0, 1.0, 0.0];
    let vertices = vec![
        Vertex3d {
            position: [-hx, 0.0, hz],
            normal: n,
            uv: [0.0, 1.0],
        },
        Vertex3d {
            position: [hx, 0.0, hz],
            normal: n,
            uv: [1.0, 1.0],
        },
        Vertex3d {
            position: [hx, 0.0, -hz],
            normal: n,
            uv: [1.0, 0.0],
        },
        Vertex3d {
            position: [-hx, 0.0, -hz],
            normal: n,
            uv: [0.0, 0.0],
        },
    ];
    let indices = vec![0, 1, 2, 0, 2, 3];
    MeshData3d { vertices, indices }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    fn assert_outward_ccw(mesh: &MeshData3d, label: &str) {
        assert!(!mesh.indices.is_empty());
        assert_eq!(mesh.indices.len() % 3, 0);
        for tri in mesh.indices.as_chunks::<3>().0 {
            let v0 = mesh.vertices[usize::try_from(tri[0]).unwrap()];
            let v1 = mesh.vertices[usize::try_from(tri[1]).unwrap()];
            let v2 = mesh.vertices[usize::try_from(tri[2]).unwrap()];
            let p0 = Vec3::from_array(v0.position);
            let p1 = Vec3::from_array(v1.position);
            let p2 = Vec3::from_array(v2.position);
            let face_n = (p1 - p0).cross(p2 - p0);
            let avg_n = (Vec3::from_array(v0.normal)
                + Vec3::from_array(v1.normal)
                + Vec3::from_array(v2.normal))
            .normalize();
            assert!(
                face_n.dot(avg_n) > 0.0,
                "{label}: triangle {:?} has inward winding (dot={})",
                tri,
                face_n.dot(avg_n)
            );
        }
    }

    #[test]
    fn all_procedural_meshes_have_outward_ccw_winding() {
        assert_outward_ccw(&generate_uv_sphere(1.0, 24, 16), "uv_sphere");
        assert_outward_ccw(&generate_box([1.0, 0.5, 0.75]), "box");
        assert_outward_ccw(&generate_ground_plane(6.0, 6.0), "ground_plane");
    }
}
