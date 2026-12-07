//! Procedural 3D primitive [`MeshAsset`] generators (right-handed Y-up, `FrontFace::Ccw`).
//!
//! Every primitive produces manifold indexed triangles in metres with analytical outward-pointing
//! unit normals, glTF 2.0 top-left `(0, 0)` UVs, and **MikkTSpace-convention** tangent frames
//! (`|N| == 1`, `|T.xyz| == 1`, `N · T.xyz == 0`, `T.w ∈ {-1.0, +1.0}`).

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2 as FRAC_PI_2_F64, PI as PI_F64};

use glam::{Vec2, Vec3};

use super::vertex::{MeshAsset, Vertex3d, circle_sin_cos, compute_mikktspace_tangents};

/// Axis-aligned box centred at the origin with full extents `size` (`24` vertices, `36` indices,
/// crisp per-face normals and MikkTSpace tangents).
pub fn box_mesh(size: Vec3) -> MeshAsset {
    let h = size.abs().max(Vec3::splat(1e-5)) * 0.5;
    // Each entry: (outward normal, right/+U axis, up/−V axis) with right × up == normal.
    let faces: [(Vec3, Vec3, Vec3); 6] = [
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
        (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
    ];

    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);

    for (n, right, up) in faces {
        let base = vertices.len() as u32;
        let center = n * h;
        let ru = right * h;
        let uv_up = up * h;
        // Counter-clockwise looking against `n`: (v1 - v0) × (v2 - v0) = +4*(right × up) = +4*n.
        let corners = [
            (center - ru - uv_up, [0.0, 1.0]),
            (center + ru - uv_up, [1.0, 1.0]),
            (center + ru + uv_up, [1.0, 0.0]),
            (center - ru + uv_up, [0.0, 0.0]),
        ];
        let t = [right.x, right.y, right.z, 1.0];
        for (pos, uv) in corners {
            vertices.push(Vertex3d::new(pos.to_array(), n.to_array(), uv, t));
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    compute_mikktspace_tangents(&mut vertices, &indices);
    MeshAsset::from_triangles(vertices, indices, Some("primitive:box".into()))
}

/// Horizontal `XZ` plane centred at the origin facing `+Y` (`4` vertices, `6` indices).
pub fn plane(size_xz: Vec2) -> MeshAsset {
    subdivided_grid(size_xz, 1, 1, Vec2::ONE)
}

/// Horizontal `XZ` grid centred at the origin facing `+Y`, subdivided into
/// `subdivisions_x × subdivisions_z` quads with UVs tiled by `uv_tile`.
pub fn subdivided_grid(
    size_xz: Vec2,
    subdivisions_x: u32,
    subdivisions_z: u32,
    uv_tile: Vec2,
) -> MeshAsset {
    let sx = subdivisions_x.max(1);
    let sz = subdivisions_z.max(1);
    let size = size_xz.abs().max(Vec2::splat(1e-5));
    let half = size * 0.5;
    let cols = sx + 1;
    let rows = sz + 1;

    let mut vertices = Vec::with_capacity((cols * rows) as usize);
    for rz in 0..rows {
        let fz = rz as f32 / sz as f32;
        let z = -half.y + fz * size.y;
        for cx in 0..cols {
            let fx = cx as f32 / sx as f32;
            let x = -half.x + fx * size.x;
            vertices.push(Vertex3d::new(
                [x, 0.0, z],
                [0.0, 1.0, 0.0],
                [fx * uv_tile.x, fz * uv_tile.y],
                [1.0, 0.0, 0.0, 1.0],
            ));
        }
    }

    let mut indices = Vec::with_capacity((sx * sz * 6) as usize);
    for rz in 0..sz {
        for cx in 0..sx {
            let i00 = rz * cols + cx;
            let i10 = i00 + 1;
            let i01 = (rz + 1) * cols + cx;
            let i11 = i01 + 1;
            // (p01 - p00) = +Z, (p10 - p00) = +X -> (+Z) × (+X) = +Y (FrontFace::Ccw!).
            indices.extend_from_slice(&[i00, i01, i11, i00, i11, i10]);
        }
    }
    compute_mikktspace_tangents(&mut vertices, &indices);
    MeshAsset::from_triangles(vertices, indices, Some("primitive:grid".into()))
}

/// Latitude/longitude UV sphere centred at the origin (`sectors >= 3`, `stacks >= 2`).
pub fn uv_sphere(radius: f32, sectors: u32, stacks: u32) -> MeshAsset {
    let r = radius.abs().max(1e-5);
    let sec = sectors.max(3);
    let stk = stacks.max(2);
    let cols = sec + 1;
    let rows = stk + 1;

    let mut vertices = Vec::with_capacity((cols * rows) as usize);
    for st in 0..rows {
        let v = st as f32 / stk as f32;
        let phi = PI_F64 * f64::from(v);
        let (sin_phi_d, cos_phi_d) = libm::sincos(phi);
        let (sin_phi, cos_phi) = (sin_phi_d as f32, cos_phi_d as f32);
        for se in 0..cols {
            let u = se as f32 / sec as f32;
            let (sin_theta, cos_theta) = circle_sin_cos(se, sec);
            // At phi in (0, pi), increasing theta (se) moves from (+X, 0) -> (0, -Z) -> (-X, 0) -> (0, +Z)
            // so increasing u travels counter-clockwise from above (+Y), matching outward +r normal!
            let nx = sin_phi * cos_theta;
            let ny = cos_phi;
            let nz = -sin_phi * sin_theta;
            let n = Vec3::new(nx, ny, nz).try_normalize().unwrap_or(Vec3::Y);
            let t = Vec3::new(-sin_theta, 0.0, -cos_theta)
                .try_normalize()
                .unwrap_or(Vec3::X);
            vertices.push(Vertex3d::new(
                (n * r).to_array(),
                n.to_array(),
                [u, v],
                [t.x, t.y, t.z, 1.0],
            ));
        }
    }

    let mut indices = Vec::with_capacity((sec * stk * 6) as usize);
    for st in 0..stk {
        for se in 0..sec {
            let i00 = st * cols + se;
            let i10 = i00 + 1;
            let i01 = (st + 1) * cols + se;
            let i11 = i01 + 1;
            if st != 0 {
                indices.extend_from_slice(&[i00, i01, i10]);
            }
            if st != stk - 1 {
                indices.extend_from_slice(&[i10, i01, i11]);
            }
        }
    }
    compute_mikktspace_tangents(&mut vertices, &indices);
    MeshAsset::from_triangles(vertices, indices, Some("primitive:uv_sphere".into()))
}

/// Geodesic icosphere centred at the origin (`subdivisions` clamped to `0..=6`).
pub fn icosphere(radius: f32, subdivisions: u32) -> MeshAsset {
    let r = radius.abs().max(1e-5);
    let subs = subdivisions.min(6);
    let phi = (1.0 + libm::sqrtf(5.0)) * 0.5;

    let base_dirs = [
        Vec3::new(-1.0, phi, 0.0),
        Vec3::new(1.0, phi, 0.0),
        Vec3::new(-1.0, -phi, 0.0),
        Vec3::new(1.0, -phi, 0.0),
        Vec3::new(0.0, -1.0, phi),
        Vec3::new(0.0, 1.0, phi),
        Vec3::new(0.0, -1.0, -phi),
        Vec3::new(0.0, 1.0, -phi),
        Vec3::new(phi, 0.0, -1.0),
        Vec3::new(phi, 0.0, 1.0),
        Vec3::new(-phi, 0.0, -1.0),
        Vec3::new(-phi, 0.0, 1.0),
    ];
    let mut positions: Vec<Vec3> = base_dirs.into_iter().map(Vec3::normalize).collect();
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];

    for _ in 0..subs {
        let mut midpoint_cache: HashMap<(u32, u32), u32> = HashMap::new();
        let mut next_tris = Vec::with_capacity(tris.len() * 4);
        let mut mid = |a: u32, b: u32, pts: &mut Vec<Vec3>| -> u32 {
            let key = if a < b { (a, b) } else { (b, a) };
            *midpoint_cache.entry(key).or_insert_with(|| {
                let m = ((pts[a as usize] + pts[b as usize]) * 0.5).normalize();
                let idx = pts.len() as u32;
                pts.push(m);
                idx
            })
        };
        for [a, b, c] in tris {
            let ab = mid(a, b, &mut positions);
            let bc = mid(b, c, &mut positions);
            let ca = mid(c, a, &mut positions);
            next_tris.push([a, ab, ca]);
            next_tris.push([b, bc, ab]);
            next_tris.push([c, ca, bc]);
            next_tris.push([ab, bc, ca]);
        }
        tris = next_tris;
    }

    let make_vert = |n: Vec3, u: f32, v: f32| -> Vertex3d {
        let t = Vec3::Y.cross(n).try_normalize().unwrap_or(Vec3::X);
        Vertex3d::new(
            (n * r).to_array(),
            n.to_array(),
            [u, v],
            [t.x, t.y, t.z, 1.0],
        )
    };

    let mut base_uvs: Vec<([f32; 2], bool)> = Vec::with_capacity(positions.len());
    let mut verts: Vec<Vertex3d> = Vec::with_capacity(positions.len() + 64);
    for &n in &positions {
        let is_pole = n.x.abs() < 1e-6 && n.z.abs() < 1e-6;
        let u = if is_pole {
            0.5
        } else {
            (0.5 + libm::atan2(f64::from(-n.z), f64::from(n.x)) / (2.0 * PI_F64)) as f32
        };
        let v = (libm::acos(f64::from(n.y.clamp(-1.0, 1.0))) / PI_F64) as f32;
        base_uvs.push(([u, v], is_pole));
        verts.push(make_vert(n, u, v));
    }

    // Unwrap the u = 0 / 1 longitude seam (`max_u - min_u > 0.5`) by duplicating wrapped vertices
    // with `u + 1.0`, and give polar apex vertices (`is_pole`) the midpoint `u` of their sector
    // base edge so no triangle smears backwards across the back seam or swirls at the poles.
    let mut seam_cache: HashMap<(u32, u32), u32> = HashMap::new();
    let mut indices: Vec<u32> = Vec::with_capacity(tris.len() * 3);
    for [ia, ib, ic] in tris {
        let orig = [ia, ib, ic];
        let mut tri_u = [
            base_uvs[ia as usize].0[0],
            base_uvs[ib as usize].0[0],
            base_uvs[ic as usize].0[0],
        ];
        let poles = [
            base_uvs[ia as usize].1,
            base_uvs[ib as usize].1,
            base_uvs[ic as usize].1,
        ];

        let mut min_u = f32::INFINITY;
        let mut max_u = f32::NEG_INFINITY;
        for k in 0..3 {
            if !poles[k] {
                min_u = min_u.min(tri_u[k]);
                max_u = max_u.max(tri_u[k]);
            }
        }
        if max_u.is_finite() && (max_u - min_u) > 0.5 {
            for k in 0..3 {
                if !poles[k] && (max_u - tri_u[k]) > 0.5 {
                    tri_u[k] += 1.0;
                }
            }
        }
        for k in 0..3 {
            if poles[k] {
                let o1 = tri_u[(k + 1) % 3];
                let o2 = tri_u[(k + 2) % 3];
                tri_u[k] = 0.5 * (o1 + o2);
            }
        }

        for k in 0..3 {
            let base_idx = orig[k];
            let base_u = base_uvs[base_idx as usize].0[0];
            let base_v = base_uvs[base_idx as usize].0[1];
            if poles[k] {
                // Dedicated per-sector pole vertex prevents conflicting polar tangents.
                let new_idx = verts.len() as u32;
                verts.push(make_vert(positions[base_idx as usize], tri_u[k], base_v));
                indices.push(new_idx);
            } else if (tri_u[k] - base_u).abs() > 1e-6 {
                let key = (base_idx, tri_u[k].to_bits());
                let dup_idx = *seam_cache.entry(key).or_insert_with(|| {
                    let idx = verts.len() as u32;
                    verts.push(make_vert(positions[base_idx as usize], tri_u[k], base_v));
                    idx
                });
                indices.push(dup_idx);
            } else {
                indices.push(base_idx);
            }
        }
    }

    compute_mikktspace_tangents(&mut verts, &indices);
    MeshAsset::from_triangles(verts, indices, Some("primitive:icosphere".into()))
}

/// Vertical Y-axis cylinder centred at the origin (`y ∈ [-height/2, +height/2]`, `sectors >= 3`)
/// with crisp top/bottom endcaps.
pub fn cylinder(radius: f32, height: f32, sectors: u32) -> MeshAsset {
    let r = radius.abs().max(1e-5);
    let hy = height.abs().max(1e-5) * 0.5;
    let sec = sectors.max(3);
    let cols = sec + 1;

    let mut vertices = Vec::with_capacity((cols * 2 + (sec + 2) * 2) as usize);
    let mut indices = Vec::with_capacity((sec * 12) as usize);

    // Side wall (top ring row 0 at +hy, bottom ring row 1 at -hy).
    for row in 0..2 {
        let y = if row == 0 { hy } else { -hy };
        let v = row as f32;
        for se in 0..cols {
            let u = se as f32 / sec as f32;
            let (sin_t, cos_t) = circle_sin_cos(se, sec);
            let n = Vec3::new(cos_t, 0.0, -sin_t);
            let t = Vec3::new(-sin_t, 0.0, -cos_t);
            vertices.push(Vertex3d::new(
                [n.x * r, y, n.z * r],
                n.to_array(),
                [u, v],
                [t.x, t.y, t.z, 1.0],
            ));
        }
    }
    for se in 0..sec {
        let top0 = se;
        let top1 = se + 1;
        let bot0 = cols + se;
        let bot1 = cols + se + 1;
        indices.extend_from_slice(&[top0, bot0, bot1, top0, bot1, top1]);
    }

    // Top cap (+Y): normal = +Y.
    let top_center = vertices.len() as u32;
    vertices.push(Vertex3d::new(
        [0.0, hy, 0.0],
        [0.0, 1.0, 0.0],
        [0.5, 0.5],
        [1.0, 0.0, 0.0, 1.0],
    ));
    let top_ring = vertices.len() as u32;
    for se in 0..cols {
        let (sin_t, cos_t) = circle_sin_cos(se, sec);
        let x = cos_t * r;
        let z = -sin_t * r;
        vertices.push(Vertex3d::new(
            [x, hy, z],
            [0.0, 1.0, 0.0],
            [0.5 + 0.5 * cos_t, 0.5 - 0.5 * sin_t],
            [1.0, 0.0, 0.0, 1.0],
        ));
    }
    for se in 0..sec {
        indices.extend_from_slice(&[top_center, top_ring + se, top_ring + se + 1]);
    }

    // Bottom cap (-Y): normal = -Y.
    let bot_center = vertices.len() as u32;
    vertices.push(Vertex3d::new(
        [0.0, -hy, 0.0],
        [0.0, -1.0, 0.0],
        [0.5, 0.5],
        [1.0, 0.0, 0.0, 1.0],
    ));
    let bot_ring = vertices.len() as u32;
    for se in 0..cols {
        let (sin_t, cos_t) = circle_sin_cos(se, sec);
        let x = cos_t * r;
        let z = -sin_t * r;
        vertices.push(Vertex3d::new(
            [x, -hy, z],
            [0.0, -1.0, 0.0],
            [0.5 + 0.5 * cos_t, 0.5 + 0.5 * sin_t],
            [1.0, 0.0, 0.0, 1.0],
        ));
    }
    for se in 0..sec {
        indices.extend_from_slice(&[bot_center, bot_ring + se + 1, bot_ring + se]);
    }

    compute_mikktspace_tangents(&mut vertices, &indices);
    MeshAsset::from_triangles(vertices, indices, Some("primitive:cylinder".into()))
}

/// Vertical Y-axis capsule centred at the origin with total height `cylinder_height + 2 * radius`.
pub fn capsule(radius: f32, cylinder_height: f32, sectors: u32, hemi_rings: u32) -> MeshAsset {
    let r = radius.abs().max(1e-5);
    let hy = cylinder_height.abs() * 0.5;
    let sec = sectors.max(3);
    let rings = hemi_rings.max(2);
    let cols = sec + 1;

    // Profile rows from top pole (+hy + r) -> upper equator (+hy) -> lower equator (-hy) -> bottom pole (-hy - r).
    let mut profile: Vec<(f32, f32, f32)> = Vec::with_capacity((rings * 2 + 2) as usize);
    for i in 0..=rings {
        let phi = FRAC_PI_2_F64 * (f64::from(i) / f64::from(rings));
        let (sp, cp) = libm::sincos(phi);
        profile.push((sp as f32, cp as f32, hy));
    }
    for i in 0..=rings {
        let phi = FRAC_PI_2_F64 + FRAC_PI_2_F64 * (f64::from(i) / f64::from(rings));
        let (sp, cp) = libm::sincos(phi);
        profile.push((sp as f32, cp as f32, -hy));
    }

    let rows = profile.len() as u32;
    let total_h = (2.0 * hy + 2.0 * r).max(1e-5);
    let mut vertices = Vec::with_capacity((rows * cols) as usize);
    for &(sin_phi, cos_phi, y_off) in &profile {
        let y = y_off + cos_phi * r;
        let v = ((hy + r) - y) / total_h;
        for se in 0..cols {
            let u = se as f32 / sec as f32;
            let (sin_t, cos_t) = circle_sin_cos(se, sec);
            let n = Vec3::new(sin_phi * cos_t, cos_phi, -sin_phi * sin_t)
                .try_normalize()
                .unwrap_or(Vec3::Y);
            let t = Vec3::new(-sin_t, 0.0, -cos_t);
            vertices.push(Vertex3d::new(
                [n.x * r, y, n.z * r],
                n.to_array(),
                [u, v.clamp(0.0, 1.0)],
                [t.x, t.y, t.z, 1.0],
            ));
        }
    }

    let mut indices = Vec::with_capacity(((rows - 1) * sec * 6) as usize);
    for rw in 0..(rows - 1) {
        for se in 0..sec {
            let i00 = rw * cols + se;
            let i10 = i00 + 1;
            let i01 = (rw + 1) * cols + se;
            let i11 = i01 + 1;
            if rw != 0 {
                indices.extend_from_slice(&[i00, i01, i10]);
            }
            if rw != rows - 2 {
                indices.extend_from_slice(&[i10, i01, i11]);
            }
        }
    }
    compute_mikktspace_tangents(&mut vertices, &indices);
    MeshAsset::from_triangles(vertices, indices, Some("primitive:capsule".into()))
}

/// Torus lying in the horizontal `XZ` plane centred at the origin (`major_radius` ring in `XZ`,
/// tube radius `minor_radius`).
pub fn torus(
    major_radius: f32,
    minor_radius: f32,
    major_segments: u32,
    minor_segments: u32,
) -> MeshAsset {
    let r_maj = major_radius.abs().max(1e-4);
    let r_min = minor_radius.abs().max(1e-5).min(r_maj * 0.99);
    let maj = major_segments.max(3);
    let min = minor_segments.max(3);
    let cols = maj + 1;
    let rows = min + 1;

    let mut vertices = Vec::with_capacity((cols * rows) as usize);
    for mi in 0..rows {
        // Flip v to `1.0 - mi / min` so MikkTSpace bottom-left `t = 1.0 - v` increases along
        // `+b_v = -radial * sin_v + Y * cos_v`, giving `(N × T) · B = +1 > 0` (`T.w == +1.0`)!
        let v = 1.0 - (mi as f32 / min as f32);
        let (sin_v, cos_v) = circle_sin_cos(mi, min);
        for ma in 0..cols {
            let u = ma as f32 / maj as f32;
            let (sin_u, cos_u) = circle_sin_cos(ma, maj);
            let radial = Vec3::new(cos_u, 0.0, -sin_u);
            let center = radial * r_maj;
            let n = (radial * cos_v + Vec3::Y * sin_v)
                .try_normalize()
                .unwrap_or(Vec3::Y);
            let pos = center + n * r_min;
            let t = Vec3::new(-sin_u, 0.0, -cos_u);
            vertices.push(Vertex3d::new(
                pos.to_array(),
                n.to_array(),
                [u, v],
                [t.x, t.y, t.z, 1.0],
            ));
        }
    }

    let mut indices = Vec::with_capacity((maj * min * 6) as usize);
    for mi in 0..min {
        for ma in 0..maj {
            let i00 = mi * cols + ma;
            let i10 = i00 + 1;
            let i01 = (mi + 1) * cols + ma;
            let i11 = i01 + 1;
            // Let's verify winding:
            // Increasing ma (+u) moves along t = (-sin_u, 0, -cos_u).
            // Increasing mi (+v) moves along b_v = (-radial * sin_v + Y * cos_v).
            // t × b_v at (u=0, v=0): t = (0, 0, -1), b_v = (0, +1, 0) -> (0, 0, -1) × (0, 1, 0) = (+1, 0, 0) = n!
            // Therefore (i00 -> i10 -> i11) has (p10 - p00) × (p11 - p00) = t × b_v = +n (CCW outward!).
            indices.extend_from_slice(&[i00, i10, i11, i00, i11, i01]);
        }
    }
    compute_mikktspace_tangents(&mut vertices, &indices);
    MeshAsset::from_triangles(vertices, indices, Some("primitive:torus".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_valid_ccw_mikktspace_mesh(mesh: &MeshAsset, check_convex_outward: bool) {
        mesh.validate().expect("primitive mesh must validate");
        for (vi, v) in mesh.vertices.iter().enumerate() {
            let n = Vec3::from_array(v.normal);
            let t = Vec3::from_slice(&v.tangent[0..3]);
            assert!(
                (n.length() - 1.0).abs() < 1e-4,
                "{:?} vertex {vi} normal not unit: {n:?}",
                mesh.label
            );
            assert!(
                (t.length() - 1.0).abs() < 1e-4,
                "{:?} vertex {vi} tangent not unit: {t:?}",
                mesh.label
            );
            assert!(
                n.dot(t).abs() < 1e-4,
                "{:?} vertex {vi} N·T != 0: {}",
                mesh.label,
                n.dot(t)
            );
            assert!(
                v.tangent[3] == 1.0 || v.tangent[3] == -1.0,
                "{:?} vertex {vi} invalid tangent.w: {}",
                mesh.label,
                v.tangent[3]
            );
        }

        let idx = mesh.indices.to_u32_vec();
        for (ti, tri) in idx.as_chunks::<3>().0.iter().enumerate() {
            let v0 = &mesh.vertices[tri[0] as usize];
            let v1 = &mesh.vertices[tri[1] as usize];
            let v2 = &mesh.vertices[tri[2] as usize];
            let p0 = Vec3::from_array(v0.position);
            let p1 = Vec3::from_array(v1.position);
            let p2 = Vec3::from_array(v2.position);
            let face_n = (p1 - p0).cross(p2 - p0);
            if face_n.length_squared() > 1e-12 {
                let avg_n = Vec3::from_array(v0.normal)
                    + Vec3::from_array(v1.normal)
                    + Vec3::from_array(v2.normal);
                assert!(
                    face_n.dot(avg_n) > 0.0,
                    "{:?} tri {ti} CCW face normal opposes vertex normals",
                    mesh.label
                );
                if check_convex_outward {
                    let centroid = (p0 + p1 + p2) / 3.0;
                    assert!(
                        face_n.dot(centroid) > 0.0,
                        "{:?} tri {ti} not outward from origin",
                        mesh.label
                    );
                }
            }
        }
    }

    #[test]
    fn all_eight_procedural_primitives_have_ccw_outward_winding_and_mikktspace_tangents() {
        let bx = box_mesh(Vec3::new(2.0, 1.5, 3.0));
        assert_eq!(bx.vertices.len(), 24);
        assert_eq!(bx.indices.triangle_count(), 12);
        assert_valid_ccw_mikktspace_mesh(&bx, true);
        // Every unmirrored box face must have MikkTSpace handedness T.w == +1.0.
        for v in &bx.vertices {
            assert_eq!(v.tangent[3], 1.0);
        }

        let pl = plane(Vec2::new(4.0, 4.0));
        assert_eq!(pl.vertices.len(), 4);
        assert_eq!(pl.indices.triangle_count(), 2);
        assert_valid_ccw_mikktspace_mesh(&pl, false);

        let gr = subdivided_grid(Vec2::new(10.0, 8.0), 4, 3, Vec2::new(2.0, 2.0));
        assert_eq!(gr.vertices.len(), 20);
        assert_eq!(gr.indices.triangle_count(), 24);
        assert_valid_ccw_mikktspace_mesh(&gr, false);

        let uvs = uv_sphere(1.25, 16, 12);
        assert_valid_ccw_mikktspace_mesh(&uvs, true);

        let ico = icosphere(1.0, 2);
        assert_eq!(ico.indices.triangle_count(), 20 * 16);
        assert_valid_ccw_mikktspace_mesh(&ico, true);

        let cyl = cylinder(0.75, 2.0, 16);
        assert_valid_ccw_mikktspace_mesh(&cyl, true);

        let cap = capsule(0.5, 1.2, 16, 4);
        assert_valid_ccw_mikktspace_mesh(&cap, true);

        let tor = torus(1.5, 0.4, 20, 12);
        assert_valid_ccw_mikktspace_mesh(&tor, false);
    }

    #[test]
    fn icosphere_has_no_wrapped_uv_seam_and_torus_chart_is_non_mirrored() {
        for subs in 0..=3 {
            let ico = icosphere(1.0, subs);
            let idx = ico.indices.to_u32_vec();
            for (ti, &[i0, i1, i2]) in idx.as_chunks::<3>().0.iter().enumerate() {
                let uv0 = ico.vertices[i0 as usize].uv0;
                let uv1 = ico.vertices[i1 as usize].uv0;
                let uv2 = ico.vertices[i2 as usize].uv0;
                let min_u = uv0[0].min(uv1[0]).min(uv2[0]);
                let max_u = uv0[0].max(uv1[0]).max(uv2[0]);
                assert!(
                    (max_u - min_u) <= 0.5,
                    "icosphere(subs={subs}) tri {ti} straddles UV wrap seam: u=[{}, {}, {}]",
                    uv0[0],
                    uv1[0],
                    uv2[0]
                );
                // MikkTSpace (s = u, t = 1 - v) 2D UV signed determinant must be strictly positive!
                let ds1 = uv1[0] - uv0[0];
                let ds2 = uv2[0] - uv0[0];
                let dt1 = uv0[1] - uv1[1];
                let dt2 = uv0[1] - uv2[1];
                let uv_det = ds1 * dt2 - dt1 * ds2;
                assert!(
                    uv_det > 1e-7,
                    "icosphere(subs={subs}) tri {ti} has mirrored or degenerate UV det {uv_det}"
                );
            }
            assert!(
                ico.vertices.iter().all(|v| v.tangent[3] == 1.0),
                "icosphere(subs={subs}) must have positive MikkTSpace handedness (+1.0) everywhere"
            );
        }

        let tr = torus(1.2, 0.35, 24, 16);
        let tr_idx = tr.indices.to_u32_vec();
        for (ti, &[i0, i1, i2]) in tr_idx.as_chunks::<3>().0.iter().enumerate() {
            let uv0 = tr.vertices[i0 as usize].uv0;
            let uv1 = tr.vertices[i1 as usize].uv0;
            let uv2 = tr.vertices[i2 as usize].uv0;
            let ds1 = uv1[0] - uv0[0];
            let ds2 = uv2[0] - uv0[0];
            let dt1 = uv0[1] - uv1[1];
            let dt2 = uv0[1] - uv2[1];
            let uv_det = ds1 * dt2 - dt1 * ds2;
            assert!(
                uv_det > 1e-7,
                "torus tri {ti} has mirrored or degenerate UV chart det {uv_det}"
            );
        }
        assert!(
            tr.vertices.iter().all(|v| v.tangent[3] == 1.0),
            "torus UV chart must be non-mirrored (T.w == +1.0 on every vertex)"
        );
    }
}
