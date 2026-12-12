#![forbid(unsafe_code)]
//! Milestone M1 deterministic CPU Z-buffered rasterizer and dual-projection PNG visual proof
//! (`ADR-0010` §2, §3, §6; `#1916` M1 exit gate).
//!
//! Renders all 8 MikkTSpace procedural primitives (`box_mesh`, `uv_sphere`, `icosphere`,
//! `capsule`, `cylinder`, `torus`, `subdivided_grid`, `plane`) plus self-contained binary `.glb`
//! fixtures (embedded `image/png` stained-glass texture + negative-scale mirrored node) in BOTH:
//! - **Mode 1 — Perspective 3D** (`Camera3d` / `Projection3d::Perspective`, RH Y-up, `[0, 1]` Z)
//! - **Mode 2 — 2.5D Oblique** (`oblique_view_proj_yup_meters` / `oblique_view_proj_xyh`,
//!   `ADR-0008` `(X, Y, H)` `det = -1` reflection + screen-Y flip preserving `FrontFace::Ccw`)

use std::io::Cursor;

use engine_assets::ImageAsset;
use engine_core::{
    Color, Transform,
    world_space::{PixelsPerMeter, light_direction_yup, quat_yup_to_xyh, yup_meters_to_xyh},
};
use engine_mesh::{
    Aabb3d, Camera3d, Frustum3d, MeshAsset, MeshInstanceGpu, Projection3d, Vertex3d, box_mesh,
    capsule, compute_mikktspace_tangents, compute_smooth_normals, cylinder, decode_glb_bytes,
    encode_mesh_glb_with_node_matrix, encode_single_mesh_glb, icosphere, is_mirrored_winding,
    linear_channel_to_srgb, ndc_triangle_signed_area, oblique_view_proj_xyh,
    oblique_view_proj_yup_meters, plane, srgb_channel_to_linear, subdivided_grid, torus, uv_sphere,
};
use glam::{EulerRot, Mat3, Mat4, Quat, UVec2, Vec2, Vec3, Vec4, Vec4Swizzles};

const OUT_W: usize = 1440;
const OUT_H: usize = 840;
// Faster 2x2 SSAA on native for publication-grade contact sheet; 1x on WASI debug builds so
// interpreted/JIT WASI tests stay sub-second while exercising identical projection/winding/PNG paths.
#[cfg(target_family = "wasm")]
const SSAA: usize = 1;
#[cfg(not(target_family = "wasm"))]
const SSAA: usize = 2;

const HI_W: usize = OUT_W * SSAA;
const HI_H: usize = OUT_H * SSAA;

#[derive(Clone, Copy)]
struct ViewportRect {
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
}

#[derive(Default, Clone, Copy, Debug)]
struct RasterStats {
    triangles_submitted: u32,
    triangles_front_ccw: u32,
    triangles_front_cw_mirrored: u32,
    triangles_culled_backface: u32,
    samples_shaded: u64,
}

#[derive(Clone, Copy)]
struct ShadeStyle<'a> {
    base_color: Vec3,
    roughness: f32,
    metallic: f32,
    stylized_bands: Option<f32>,
    bump_strength: f32,
    texture: Option<&'a ImageAsset>,
    checker_floor: bool,
}

struct CpuFramebuffer {
    width: usize,
    height: usize,
    color: Vec<[f32; 3]>,
    depth: Vec<f32>,
}

impl CpuFramebuffer {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            color: vec![[0.0; 3]; width * height],
            depth: vec![1.0; width * height],
        }
    }

    fn clear_panel_sky(
        &mut self,
        vp: ViewportRect,
        top_rgb: Vec3,
        horizon_rgb: Vec3,
        ground_rgb: Vec3,
    ) {
        for y in vp.y0..(vp.y0 + vp.h).min(self.height) {
            let t = (y - vp.y0) as f32 / (vp.h.max(1) as f32);
            let row_rgb = if t < 0.64 {
                let u = t / 0.64;
                top_rgb.lerp(horizon_rgb, u * u * (3.0 - 2.0 * u))
            } else {
                let u = (t - 0.64) / 0.36;
                horizon_rgb.lerp(ground_rgb, u)
            };
            let c = [row_rgb.x, row_rgb.y, row_rgb.z];
            let row = y * self.width;
            for x in vp.x0..(vp.x0 + vp.w).min(self.width) {
                self.color[row + x] = c;
                self.depth[row + x] = 1.0;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_mesh_yup(
        &mut self,
        vp: ViewportRect,
        mesh: &MeshAsset,
        model_yup: Mat4,
        view_proj_from_yup: Mat4,
        eye_or_view_dir_yup: Vec3,
        is_ortho_view_dir: bool,
        sun_dir_yup: Vec3,
        style: ShadeStyle<'_>,
    ) -> RasterStats {
        let mut stats = RasterStats::default();
        let inst = MeshInstanceGpu::from_world_matrix(model_yup, Color::WHITE);
        let mirrored = is_mirrored_winding(model_yup);
        let det_sign = inst.normal_col0[3];
        let normal_mat = Mat3::from_cols(
            Vec3::new(
                inst.normal_col0[0],
                inst.normal_col0[1],
                inst.normal_col0[2],
            ),
            Vec3::new(
                inst.normal_col1[0],
                inst.normal_col1[1],
                inst.normal_col1[2],
            ),
            Vec3::new(
                inst.normal_col2[0],
                inst.normal_col2[1],
                inst.normal_col2[2],
            ),
        );
        let model_m3 = Mat3::from_mat4(model_yup);
        let indices = mesh.indices.to_u32_vec();

        for &[i0, i1, i2] in indices.as_chunks::<3>().0 {
            stats.triangles_submitted += 1;
            let v0 = mesh.vertices[i0 as usize];
            let v1 = mesh.vertices[i1 as usize];
            let v2 = mesh.vertices[i2 as usize];

            let wp0 = model_yup.transform_point3(Vec3::from_array(v0.position));
            let wp1 = model_yup.transform_point3(Vec3::from_array(v1.position));
            let wp2 = model_yup.transform_point3(Vec3::from_array(v2.position));

            let clip0 = view_proj_from_yup * wp0.extend(1.0);
            let clip1 = view_proj_from_yup * wp1.extend(1.0);
            let clip2 = view_proj_from_yup * wp2.extend(1.0);

            if clip0.w <= 1e-5 || clip1.w <= 1e-5 || clip2.w <= 1e-5 {
                continue;
            }

            let inv_w0 = 1.0 / clip0.w;
            let inv_w1 = 1.0 / clip1.w;
            let inv_w2 = 1.0 / clip2.w;

            let ndc0 = clip0.xyz() * inv_w0;
            let ndc1 = clip1.xyz() * inv_w1;
            let ndc2 = clip2.xyz() * inv_w2;

            let area_ndc =
                ndc_triangle_signed_area(ndc0.truncate(), ndc1.truncate(), ndc2.truncate());
            if mirrored {
                // Mirrored glTF nodes require the `FrontFace::Cw` pipeline variant (`ADR-0010` §3.2).
                if area_ndc >= -1e-7 {
                    stats.triangles_culled_backface += 1;
                    continue;
                }
                stats.triangles_front_cw_mirrored += 1;
            } else {
                // Standard right-handed Y-up meshes must project to `FrontFace::Ccw` (`area_ndc > 0`)
                // in BOTH Perspective (`Mode 1`) and 2.5D Oblique (`Mode 2`)!
                if area_ndc <= 1e-7 {
                    stats.triangles_culled_backface += 1;
                    continue;
                }
                stats.triangles_front_ccw += 1;
            }

            let to_screen = |ndc: Vec3| -> Vec2 {
                Vec2::new(
                    vp.x0 as f32 + (ndc.x * 0.5 + 0.5) * (vp.w as f32),
                    vp.y0 as f32 + (0.5 - ndc.y * 0.5) * (vp.h as f32),
                )
            };
            let s0 = to_screen(ndc0);
            let s1 = to_screen(ndc1);
            let s2 = to_screen(ndc2);

            let denom = (s1.x - s0.x) * (s2.y - s0.y) - (s1.y - s0.y) * (s2.x - s0.x);
            if denom.abs() < 1e-6 {
                continue;
            }
            let inv_denom = 1.0 / denom;

            let min_x = (s0.x.min(s1.x).min(s2.x).floor() as isize).max(vp.x0 as isize) as usize;
            let max_x_i = (s0.x.max(s1.x).max(s2.x).ceil() as isize)
                .min((vp.x0 + vp.w).min(self.width) as isize - 1);
            let min_y = (s0.y.min(s1.y).min(s2.y).floor() as isize).max(vp.y0 as isize) as usize;
            let max_y_i = (s0.y.max(s1.y).max(s2.y).ceil() as isize)
                .min((vp.y0 + vp.h).min(self.height) as isize - 1);
            if max_x_i < min_x as isize || max_y_i < min_y as isize {
                continue;
            }
            let max_x = max_x_i as usize;
            let max_y = max_y_i as usize;

            let wn0 = (normal_mat * Vec3::from_array(v0.normal)).normalize_or_zero();
            let wn1 = (normal_mat * Vec3::from_array(v1.normal)).normalize_or_zero();
            let wn2 = (normal_mat * Vec3::from_array(v2.normal)).normalize_or_zero();

            let wt0 = (model_m3 * Vec4::from_array(v0.tangent).xyz()).normalize_or_zero();
            let wt1 = (model_m3 * Vec4::from_array(v1.tangent).xyz()).normalize_or_zero();
            let wt2 = (model_m3 * Vec4::from_array(v2.tangent).xyz()).normalize_or_zero();
            let t_sign = v0.tangent[3] * det_sign;

            let uv0 = Vec2::from_array(v0.uv0);
            let uv1 = Vec2::from_array(v1.uv0);
            let uv2 = Vec2::from_array(v2.uv0);

            let c0 = Vec4::from_array(v0.color0);
            let c1 = Vec4::from_array(v1.color0);
            let c2 = Vec4::from_array(v2.color0);

            for py in min_y..=max_y {
                let p_y = py as f32 + 0.5;
                for px in min_x..=max_x {
                    let p = Vec2::new(px as f32 + 0.5, p_y);
                    let w0 =
                        ((s1.x - p.x) * (s2.y - p.y) - (s1.y - p.y) * (s2.x - p.x)) * inv_denom;
                    let w1 =
                        ((s2.x - p.x) * (s0.y - p.y) - (s2.y - p.y) * (s0.x - p.x)) * inv_denom;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1e-5 || w1 < -1e-5 || w2 < -1e-5 {
                        continue;
                    }

                    let z = w0 * ndc0.z + w1 * ndc1.z + w2 * ndc2.z;
                    if !(0.0..=1.0).contains(&z) {
                        continue;
                    }
                    let idx = py * self.width + px;
                    if z > self.depth[idx] {
                        continue;
                    }
                    self.depth[idx] = z;
                    stats.samples_shaded += 1;

                    let inv_w = w0 * inv_w0 + w1 * inv_w1 + w2 * inv_w2;
                    let persp = 1.0 / inv_w.max(1e-7);
                    let b0 = w0 * inv_w0 * persp;
                    let b1 = w1 * inv_w1 * persp;
                    let b2 = w2 * inv_w2 * persp;

                    let wp = wp0 * b0 + wp1 * b1 + wp2 * b2;
                    let n_geom = (wn0 * b0 + wn1 * b1 + wn2 * b2).normalize_or_zero();
                    let t_interp = wt0 * b0 + wt1 * b1 + wt2 * b2;
                    let uv = uv0 * b0 + uv1 * b1 + uv2 * b2;
                    let vcol = c0 * b0 + c1 * b1 + c2 * b2;

                    let mut n = if n_geom.length_squared() > 0.25 {
                        n_geom
                    } else {
                        Vec3::Y
                    };
                    if style.bump_strength > 0.0 && t_interp.length_squared() > 1e-4 {
                        let t_ortho = (t_interp - n * n.dot(t_interp)).normalize_or_zero();
                        let b_vec = n.cross(t_ortho) * t_sign;
                        let gx = libm::sinf(uv.x * std::f32::consts::TAU * 4.0);
                        let gy = libm::sinf(uv.y * std::f32::consts::TAU * 4.0);
                        let n_ts =
                            Vec3::new(gx * style.bump_strength, gy * style.bump_strength, 1.0)
                                .normalize();
                        n = (t_ortho * n_ts.x + b_vec * n_ts.y + n * n_ts.z).normalize();
                    }

                    let mut albedo = style.base_color * vcol.xyz();
                    if let Some(tex) = style.texture {
                        albedo *= sample_image_linear(tex, uv);
                    }
                    if style.checker_floor {
                        let cx = (wp.x * 1.25).floor() as i32;
                        let cz = (wp.z * 1.25).floor() as i32;
                        let even = (cx + cz).rem_euclid(2) == 0;
                        albedo *= if even { 1.12 } else { 0.78 };
                    }

                    let v_dir = if is_ortho_view_dir {
                        eye_or_view_dir_yup.normalize()
                    } else {
                        (eye_or_view_dir_yup - wp).normalize_or_zero()
                    };
                    let ndl_raw = n.dot(sun_dir_yup);
                    let ndl = if let Some(bands) = style.stylized_bands {
                        let wrapped = ((ndl_raw + 0.28) / 1.28).clamp(0.0, 1.0);
                        (wrapped * bands).floor().clamp(0.0, bands - 1.0) / (bands - 1.0).max(1.0)
                    } else {
                        ndl_raw.max(0.0)
                    };

                    let h_vec = (v_dir + sun_dir_yup).normalize_or_zero();
                    let ndh = n.dot(h_vec).max(0.0);
                    let spec_pow = 10.0 + (1.0 - style.roughness) * 90.0;
                    let spec = if ndl > 0.0 {
                        let raw_s = libm::powf(ndh.max(1e-5), spec_pow)
                            * (0.08 + 0.55 * (1.0 - style.roughness));
                        if style.stylized_bands.is_some() {
                            if raw_s > 0.24 { 0.48 } else { 0.0 }
                        } else {
                            raw_s
                        }
                    } else {
                        0.0
                    };

                    let sky_up = Vec3::new(0.20, 0.30, 0.48);
                    let ground_bounce = Vec3::new(0.12, 0.10, 0.09);
                    let hemi = ground_bounce.lerp(sky_up, (n.y * 0.5 + 0.5).clamp(0.0, 1.0));
                    let sun_col = Vec3::new(1.36, 1.22, 1.02);
                    let spec_tint = Vec3::splat(0.04).lerp(albedo, style.metallic);

                    let mut lit = albedo * (hemi + sun_col * ndl * (1.0 - 0.45 * style.metallic))
                        + spec_tint * sun_col * spec;

                    // ACES-fitted linear highlight compression.
                    lit = (lit * (lit * 2.51 + Vec3::splat(0.03)))
                        / (lit * (lit * 2.43 + Vec3::splat(0.59)) + Vec3::splat(0.14));
                    self.color[idx] = [
                        lit.x.clamp(0.0, 1.0),
                        lit.y.clamp(0.0, 1.0),
                        lit.z.clamp(0.0, 1.0),
                    ];
                }
            }
        }
        stats
    }

    fn resolve_to_rgba8(&self) -> Vec<u8> {
        let out_w = self.width / SSAA;
        let out_h = self.height / SSAA;
        let inv = 1.0 / ((SSAA * SSAA) as f32);
        let mut rgba = vec![255u8; out_w * out_h * 4];
        for oy in 0..out_h {
            for ox in 0..out_w {
                let mut sum = [0.0f32; 3];
                for sy in 0..SSAA {
                    let row = (oy * SSAA + sy) * self.width + ox * SSAA;
                    for sx in 0..SSAA {
                        let c = self.color[row + sx];
                        sum[0] += c[0];
                        sum[1] += c[1];
                        sum[2] += c[2];
                    }
                }
                let dst = (oy * out_w + ox) * 4;
                rgba[dst] = (linear_channel_to_srgb(sum[0] * inv) * 255.0 + 0.5).floor() as u8;
                rgba[dst + 1] = (linear_channel_to_srgb(sum[1] * inv) * 255.0 + 0.5).floor() as u8;
                rgba[dst + 2] = (linear_channel_to_srgb(sum[2] * inv) * 255.0 + 0.5).floor() as u8;
                rgba[dst + 3] = 255;
            }
        }
        rgba
    }
}

fn sample_image_linear(img: &ImageAsset, uv: Vec2) -> Vec3 {
    if img.width == 0 || img.height == 0 {
        return Vec3::ONE;
    }
    let u = uv.x.rem_euclid(1.0);
    let v = uv.y.rem_euclid(1.0);
    let x = ((u * img.width as f32).floor() as u32).min(img.width - 1);
    let y = ((v * img.height as f32).floor() as u32).min(img.height - 1);
    let idx = ((y * img.width + x) * 4) as usize;
    Vec3::new(
        srgb_channel_to_linear(f32::from(img.rgba8[idx]) / 255.0),
        srgb_channel_to_linear(f32::from(img.rgba8[idx + 1]) / 255.0),
        srgb_channel_to_linear(f32::from(img.rgba8[idx + 2]) / 255.0),
    )
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("PNG header");
        writer.write_image_data(rgba).expect("PNG data");
    }
    buf
}

fn make_stained_glass_png_bytes() -> Vec<u8> {
    let w = 16u32;
    let h = 16u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let border = x == 0 || y == 0 || x == w - 1 || y == h - 1 || x == 8 || y == 8;
            let color = if border {
                [52, 58, 72, 255]
            } else if (x < 8) ^ (y < 8) {
                [250, 192, 78, 255]
            } else {
                [88, 206, 235, 255]
            };
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&color);
        }
    }
    encode_rgba_png(w, h, &rgba)
}

fn make_displaced_terrain_grid() -> MeshAsset {
    let mut grid = subdivided_grid(Vec2::new(1.35, 1.35), 14, 14, Vec2::splat(2.0));
    for v in &mut grid.vertices {
        let x = v.position[0];
        let z = v.position[2];
        let r2 = x * x + z * z;
        let hill = 0.42 * libm::expf(-r2 * 3.4) + 0.08 * libm::cosf(x * 5.5) * libm::cosf(z * 5.5);
        v.position[1] = hill;
    }
    let idx = grid.indices.to_u32_vec();
    compute_smooth_normals(&mut grid.vertices, &idx);
    compute_mikktspace_tangents(&mut grid.vertices, &idx);
    MeshAsset::from_triangles(grid.vertices, idx, Some("displaced_grid".to_owned()))
}

fn look_at_camera_transform(eye: Vec3, target: Vec3) -> Transform {
    let forward = (target - eye).normalize();
    let right = forward.cross(Vec3::Y).normalize();
    let up = right.cross(forward).normalize();
    // Camera3d local axes: +X right, +Y up, -Z forward => +Z is `-forward` (back).
    let rot = Quat::from_mat3(&Mat3::from_cols(right, up, -forward)).normalize();
    Transform {
        position: eye,
        rotation: rot,
        scale: Vec3::ONE,
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '0' => [
            0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        ':' => [
            0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100,
        ],
        ',' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100, 0b01000,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '+' => [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
        '=' => [
            0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000,
        ],
        '/' => [
            0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
        ],
        '(' => [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
        ')' => [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
        '[' => [
            0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110,
        ],
        ']' => [
            0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110,
        ],
        '>' => [
            0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000,
        ],
        _ => [0; 7],
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rect_rgba(
    rgba: &mut [u8],
    img_w: usize,
    img_h: usize,
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
    color: [u8; 4],
) {
    let alpha = u32::from(color[3]);
    let inv = 255 - alpha;
    for y in y0..(y0 + h).min(img_h) {
        for x in x0..(x0 + w).min(img_w) {
            let idx = (y * img_w + x) * 4;
            rgba[idx] = ((u32::from(color[0]) * alpha + u32::from(rgba[idx]) * inv) / 255) as u8;
            rgba[idx + 1] =
                ((u32::from(color[1]) * alpha + u32::from(rgba[idx + 1]) * inv) / 255) as u8;
            rgba[idx + 2] =
                ((u32::from(color[2]) * alpha + u32::from(rgba[idx + 2]) * inv) / 255) as u8;
            rgba[idx + 3] = 255;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_rgba(
    rgba: &mut [u8],
    img_w: usize,
    img_h: usize,
    mut x: usize,
    y: usize,
    scale: usize,
    text: &str,
    fg: [u8; 4],
) {
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    draw_rect_rgba(
                        rgba,
                        img_w,
                        img_h,
                        x + rx * scale,
                        y + ry * scale,
                        scale,
                        scale,
                        fg,
                    );
                }
            }
        }
        x += 6 * scale;
    }
}

#[test]
fn m1_cpu_dual_projection_primitives_and_glb_render_proof() {
    let ppm = PixelsPerMeter::new(32).expect("32 is power of two");
    let sun_dir_yup = light_direction_yup(132.0, 52.0);

    // 1. Build all M1 procedural primitives + decoded binary `.glb` props (normal + mirrored).
    let floor_plinth = plane(Vec2::new(17.5, 4.4));
    let m_box = box_mesh(Vec3::new(1.12, 1.12, 1.12));
    let m_uv_sphere = uv_sphere(0.72, 28, 18);
    let m_icosphere = icosphere(0.74, 2);
    let m_capsule = capsule(0.44, 0.72, 24, 8);
    let m_cylinder = cylinder(0.54, 1.28, 24);
    let m_torus = torus(0.54, 0.22, 28, 16);
    let m_grid = make_displaced_terrain_grid();
    let m_grid_base = plane(Vec2::new(1.42, 1.42));

    // Self-contained `.glb` lantern body with embedded 16x16 stained-glass PNG texture.
    let lantern_core = box_mesh(Vec3::new(0.76, 1.05, 0.76));
    let png_bytes = make_stained_glass_png_bytes();
    let glb_bytes = encode_single_mesh_glb(&lantern_core, Color::WHITE, Some(&png_bytes));
    let decoded_glb = decode_glb_bytes(&glb_bytes).expect("valid embedded-PNG .glb");
    assert_eq!(decoded_glb.images.len(), 1);
    assert_eq!(decoded_glb.meshes.len(), 1);
    assert!(!decoded_glb.nodes[0].mirrored_winding);
    let glb_tex = &decoded_glb.images[0];
    let glb_mesh = &decoded_glb.meshes[0];

    // Mirrored `.glb` wing (`scale.x = -1.0` -> `det < 0` -> `mirrored_winding == true`).
    let wing_src = MeshAsset::from_triangles(
        vec![
            Vertex3d::new(
                [0.10, -0.45, 0.12],
                [0.0, 0.0, 1.0],
                [0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
            ),
            Vertex3d::new(
                [0.56, -0.15, 0.05],
                [0.0, 0.0, 1.0],
                [1.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
            ),
            Vertex3d::new(
                [0.18, 0.48, 0.12],
                [0.0, 0.0, 1.0],
                [0.0, 0.0],
                [1.0, 0.0, 0.0, 1.0],
            ),
        ],
        vec![0, 1, 2],
        Some("mirrored_fin".to_owned()),
    );
    let mirror_node_mat = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let mirrored_glb_bytes =
        encode_mesh_glb_with_node_matrix(&wing_src, Color::WHITE, None, mirror_node_mat);
    let decoded_mirror = decode_glb_bytes(&mirrored_glb_bytes).expect("valid mirrored .glb");
    assert!(
        decoded_mirror.nodes[0].mirrored_winding,
        "negative-scale glTF node must flag mirrored_winding"
    );

    // 2. Verify `quat_yup_to_xyh` + `yup_meters_to_xyh` + `oblique_view_proj_xyh` algebra
    //    matches `oblique_view_proj_yup_meters * model_yup` across arbitrary 3D rotations!
    let logical_oblique = UVec2::new(620, 174);
    let vp_oblique_yup = oblique_view_proj_yup_meters(Vec2::ZERO, 1, logical_oblique, ppm);
    let vp_oblique_xyh = oblique_view_proj_xyh(Vec2::ZERO, 1, logical_oblique);
    let test_rot_yup = Quat::from_euler(EulerRot::YXZ, 0.63, -0.41, 0.27).normalize();
    let test_pos_yup = Vec3::new(-3.25, 0.85, 0.45);
    let model_yup_test = Mat4::from_rotation_translation(test_rot_yup, test_pos_yup);

    let rot_xyh = quat_yup_to_xyh(test_rot_yup);
    let pos_xyh = yup_meters_to_xyh(test_pos_yup, ppm);
    for v in m_box.vertices.iter().take(12) {
        let p_yup_local = Vec3::from_array(v.position);
        let clip_direct = vp_oblique_yup * model_yup_test.transform_point3(p_yup_local).extend(1.0);
        let p_xyh_local = yup_meters_to_xyh(p_yup_local, ppm);
        let p_xyh_world = rot_xyh * p_xyh_local + pos_xyh;
        let clip_via_xyh = vp_oblique_xyh * p_xyh_world.extend(1.0);
        let diff = (clip_direct - clip_via_xyh).abs().max_element();
        assert!(
            diff < 1e-4,
            "XYH reflection quaternion + position bridge diverged from direct Y-up oblique matrix: {diff}"
        );
    }

    // 3. Configure Mode 1 (Perspective 3D) & Mode 2 (2.5D Oblique) panels.
    let mut fb = CpuFramebuffer::new(HI_W, HI_H);
    let top_vp = ViewportRect {
        x0: 0,
        y0: 0,
        w: HI_W,
        h: HI_H / 2,
    };
    let bot_vp = ViewportRect {
        x0: 0,
        y0: HI_H / 2,
        w: HI_W,
        h: HI_H / 2,
    };
    fb.clear_panel_sky(
        top_vp,
        Vec3::new(0.035, 0.065, 0.145),
        Vec3::new(0.16, 0.24, 0.36),
        Vec3::new(0.06, 0.07, 0.09),
    );
    fb.clear_panel_sky(
        bot_vp,
        Vec3::new(0.042, 0.075, 0.130),
        Vec3::new(0.15, 0.23, 0.32),
        Vec3::new(0.055, 0.068, 0.085),
    );

    let cam_eye = Vec3::new(0.0, 4.15, 13.8);
    let cam_target = Vec3::new(0.0, 0.55, 0.0);
    let cam_tf = look_at_camera_transform(cam_eye, cam_target);
    let cam3d = Camera3d {
        projection: Projection3d::Perspective {
            fov_y_radians: 24.0f32.to_radians(),
            near: 0.2,
            far: 60.0,
        },
        ..Camera3d::default()
    };
    let aspect = (top_vp.w as f32) / (top_vp.h as f32);
    let vp_persp = cam3d.view_proj(&cam_tf, aspect);
    let frustum = Frustum3d::from_view_proj(vp_persp);
    assert!(
        !frustum.intersects_aabb(&Aabb3d::new(
            Vec3::new(0.0, 0.0, 25.0),
            Vec3::new(1.0, 1.0, 26.0)
        )),
        "AABB behind camera eye must be culled by [0,1] Frustum3d"
    );

    // Oblique ortho view direction in Y-up (looking from +Y/+Z down at 45 degrees).
    let oblique_view_dir_yup = Vec3::new(0.0, 0.70710677, 0.70710677);

    // 8 evenly spaced showcase stations along X in [-7.35 .. +7.35] metres.
    let slot_x = |slot: usize| -> f32 { -7.35 + (slot as f32) * 2.10 };

    struct Item<'a> {
        name: &'static str,
        mesh: &'a MeshAsset,
        model: Mat4,
        style: ShadeStyle<'a>,
        check_frustum: bool,
    }

    let items = [
        Item {
            name: "BOX (TBN)",
            mesh: &m_box,
            model: Mat4::from_rotation_translation(
                Quat::from_euler(EulerRot::YXZ, 0.58, -0.30, 0.12),
                Vec3::new(slot_x(0), 0.76, 0.0),
            ),
            style: ShadeStyle {
                base_color: Vec3::new(0.86, 0.44, 0.24),
                roughness: 0.36,
                metallic: 0.10,
                stylized_bands: None,
                bump_strength: 0.28,
                texture: None,
                checker_floor: false,
            },
            check_frustum: true,
        },
        Item {
            name: "UV SPHERE",
            mesh: &m_uv_sphere,
            model: Mat4::from_translation(Vec3::new(slot_x(1), 0.74, 0.0)),
            style: ShadeStyle {
                base_color: Vec3::new(0.24, 0.62, 0.92),
                roughness: 0.18,
                metallic: 0.25,
                stylized_bands: None,
                bump_strength: 0.0,
                texture: None,
                checker_floor: false,
            },
            check_frustum: true,
        },
        Item {
            name: "ICOSPHERE",
            mesh: &m_icosphere,
            model: Mat4::from_rotation_translation(
                Quat::from_rotation_y(0.4),
                Vec3::new(slot_x(2), 0.76, 0.0),
            ),
            style: ShadeStyle {
                base_color: Vec3::new(0.32, 0.82, 0.52),
                roughness: 0.30,
                metallic: 0.05,
                stylized_bands: Some(4.0),
                bump_strength: 0.0,
                texture: None,
                checker_floor: false,
            },
            check_frustum: true,
        },
        Item {
            name: "CAPSULE",
            mesh: &m_capsule,
            model: Mat4::from_rotation_translation(
                Quat::from_euler(EulerRot::YXZ, 0.25, 0.0, -0.22),
                Vec3::new(slot_x(3), 0.84, 0.0),
            ),
            style: ShadeStyle {
                base_color: Vec3::new(0.88, 0.72, 0.24),
                roughness: 0.25,
                metallic: 0.35,
                stylized_bands: None,
                bump_strength: 0.0,
                texture: None,
                checker_floor: false,
            },
            check_frustum: true,
        },
        Item {
            name: "CYLINDER",
            mesh: &m_cylinder,
            model: Mat4::from_rotation_translation(
                Quat::from_euler(EulerRot::YXZ, 0.2, -0.28, 0.14),
                Vec3::new(slot_x(4), 0.74, 0.0),
            ),
            style: ShadeStyle {
                base_color: Vec3::new(0.74, 0.42, 0.86),
                roughness: 0.32,
                metallic: 0.15,
                stylized_bands: Some(4.0),
                bump_strength: 0.0,
                texture: None,
                checker_floor: false,
            },
            check_frustum: true,
        },
        Item {
            name: "TORUS",
            mesh: &m_torus,
            model: Mat4::from_rotation_translation(
                Quat::from_euler(EulerRot::YXZ, 0.35, 0.88, -0.20),
                Vec3::new(slot_x(5), 0.78, 0.0),
            ),
            style: ShadeStyle {
                base_color: Vec3::new(0.92, 0.32, 0.42),
                roughness: 0.20,
                metallic: 0.45,
                stylized_bands: None,
                bump_strength: 0.0,
                texture: None,
                checker_floor: false,
            },
            check_frustum: true,
        },
        Item {
            name: "GRID+PLANE",
            mesh: &m_grid,
            model: Mat4::from_rotation_translation(
                Quat::from_euler(EulerRot::YXZ, 0.35, 0.18, 0.0),
                Vec3::new(slot_x(6), 0.55, 0.0),
            ),
            style: ShadeStyle {
                base_color: Vec3::new(0.36, 0.76, 0.68),
                roughness: 0.42,
                metallic: 0.05,
                stylized_bands: None,
                bump_strength: 0.15,
                texture: None,
                checker_floor: false,
            },
            check_frustum: true,
        },
        Item {
            name: ".GLB PROP",
            mesh: glb_mesh,
            model: Mat4::from_rotation_translation(
                Quat::from_euler(EulerRot::YXZ, 0.52, -0.22, 0.0),
                Vec3::new(slot_x(7), 0.78, 0.0),
            ),
            style: ShadeStyle {
                base_color: Vec3::ONE,
                roughness: 0.24,
                metallic: 0.12,
                stylized_bands: None,
                bump_strength: 0.0,
                texture: Some(glb_tex),
                checker_floor: false,
            },
            check_frustum: true,
        },
    ];

    // Draw checkered floor plinth in both panels first.
    let floor_style = ShadeStyle {
        base_color: Vec3::new(0.30, 0.33, 0.38),
        roughness: 0.65,
        metallic: 0.0,
        stylized_bands: None,
        bump_strength: 0.0,
        texture: None,
        checker_floor: true,
    };
    let floor_model = Mat4::from_translation(Vec3::new(0.0, -0.02, 0.0));
    let floor_persp = fb.draw_mesh_yup(
        top_vp,
        &floor_plinth,
        floor_model,
        vp_persp,
        cam_eye,
        false,
        sun_dir_yup,
        floor_style,
    );
    let floor_oblique = fb.draw_mesh_yup(
        bot_vp,
        &floor_plinth,
        floor_model,
        vp_oblique_yup,
        oblique_view_dir_yup,
        true,
        sun_dir_yup,
        floor_style,
    );
    assert!(floor_persp.triangles_front_ccw >= 2 && floor_oblique.triangles_front_ccw >= 2);

    // Also draw `m_grid_base` pedestal under `m_grid`.
    let base_model = Mat4::from_translation(Vec3::new(slot_x(6), 0.12, 0.0));
    let base_style = ShadeStyle {
        base_color: Vec3::new(0.45, 0.48, 0.54),
        roughness: 0.5,
        metallic: 0.1,
        stylized_bands: None,
        bump_strength: 0.0,
        texture: None,
        checker_floor: false,
    };
    fb.draw_mesh_yup(
        top_vp,
        &m_grid_base,
        base_model,
        vp_persp,
        cam_eye,
        false,
        sun_dir_yup,
        base_style,
    );
    fb.draw_mesh_yup(
        bot_vp,
        &m_grid_base,
        base_model,
        vp_oblique_yup,
        oblique_view_dir_yup,
        true,
        sun_dir_yup,
        base_style,
    );

    // Draw all 8 primary items in BOTH projections and assert strict CCW winding + pixel coverage!
    for item in &items {
        if item.check_frustum {
            let world_aabb = item.mesh.aabb.transformed(item.model);
            assert!(
                frustum.intersects_aabb(&world_aabb),
                "{} world AABB must intersect camera frustum",
                item.name
            );
        }
        let st_p = fb.draw_mesh_yup(
            top_vp,
            item.mesh,
            item.model,
            vp_persp,
            cam_eye,
            false,
            sun_dir_yup,
            item.style,
        );
        let st_o = fb.draw_mesh_yup(
            bot_vp,
            item.mesh,
            item.model,
            vp_oblique_yup,
            oblique_view_dir_yup,
            true,
            sun_dir_yup,
            item.style,
        );
        assert!(
            st_p.triangles_front_ccw > 0 && st_p.samples_shaded > 100,
            "Mode 1 Perspective failed CCW/coverage for {}: {st_p:?}",
            item.name
        );
        assert!(
            st_o.triangles_front_ccw > 0 && st_o.samples_shaded > 100,
            "Mode 2 Oblique failed CCW/coverage for {}: {st_o:?}",
            item.name
        );
    }

    // Draw positive + negative-scale mirrored `.glb` lantern wings on slot 7 (`FrontFace::Cw` proof!).
    let wing_mesh = &decoded_mirror.meshes[0];
    let wing_base = Mat4::from_translation(Vec3::new(slot_x(7), 0.80, 0.25));
    let wing_mirrored_world = wing_base * decoded_mirror.nodes[0].world_matrix;
    let wing_unmirrored_world = wing_base;
    let wing_style = ShadeStyle {
        base_color: Vec3::new(0.95, 0.78, 0.30),
        roughness: 0.22,
        metallic: 0.65,
        stylized_bands: None,
        bump_strength: 0.0,
        texture: None,
        checker_floor: false,
    };
    for (world_m, expect_mirrored) in [(wing_unmirrored_world, false), (wing_mirrored_world, true)]
    {
        let sp = fb.draw_mesh_yup(
            top_vp,
            wing_mesh,
            world_m,
            vp_persp,
            cam_eye,
            false,
            sun_dir_yup,
            wing_style,
        );
        let so = fb.draw_mesh_yup(
            bot_vp,
            wing_mesh,
            world_m,
            vp_oblique_yup,
            oblique_view_dir_yup,
            true,
            sun_dir_yup,
            wing_style,
        );
        if expect_mirrored {
            assert_eq!(
                sp.triangles_front_cw_mirrored, 1,
                "Perspective mirrored glTF node must render via FrontFace::Cw"
            );
            assert_eq!(
                so.triangles_front_cw_mirrored, 1,
                "Oblique mirrored glTF node must render via FrontFace::Cw"
            );
            assert!(sp.samples_shaded > 15 && so.samples_shaded > 15);
        } else {
            assert_eq!(sp.triangles_front_ccw, 1);
            assert_eq!(so.triangles_front_ccw, 1);
        }
    }

    // 4. Dedicated 4-way order-independent Z-buffer occlusion pin in BOTH Mode 1 and Mode 2:
    //    Place Near Red Sphere at Y-up `(0.0, +0.5, +0.5)` and Far Blue Box at `(0.0, -0.5, -0.5)`:
    //    - In Mode 1 (Perspective eye at `(0.0, 3.5, 3.5)` looking at `(0, 0, 0)`), BOTH centres lie
    //      dead on the center view ray (`t * (0, 1, 1)`), with `+0.5` nearer the eye than `-0.5`.
    //    - In Mode 2 (2.5D Oblique centred on `(0, 0)`), BOTH centres project to `plane_y = Y - H = 0`
    //      (exact pixel `(64, 64)`!), while `depth_key = Y + H` is `+32 px` (near) vs `-32 px` (far).
    {
        let mut z_fb = CpuFramebuffer::new(128, 128);
        let z_vp = ViewportRect {
            x0: 0,
            y0: 0,
            w: 128,
            h: 128,
        };
        let z_eye = Vec3::new(0.0, 3.5, 3.5);
        let z_cam_tf = look_at_camera_transform(z_eye, Vec3::ZERO);
        let z_persp = cam3d.view_proj(&z_cam_tf, 1.0);
        let z_oblique = oblique_view_proj_yup_meters(Vec2::ZERO, 1, UVec2::new(128, 128), ppm);

        let far_box = box_mesh(Vec3::splat(1.25));
        let near_sphere = uv_sphere(0.62, 20, 14);
        let near_model = Mat4::from_translation(Vec3::new(0.0, 0.5, 0.5));
        let far_model = Mat4::from_translation(Vec3::new(0.0, -0.5, -0.5));
        let red_style = ShadeStyle {
            base_color: Vec3::new(0.95, 0.10, 0.10),
            roughness: 0.4,
            metallic: 0.0,
            stylized_bands: None,
            bump_strength: 0.0,
            texture: None,
            checker_floor: false,
        };
        let blue_style = ShadeStyle {
            base_color: Vec3::new(0.10, 0.25, 0.95),
            roughness: 0.4,
            metallic: 0.0,
            stylized_bands: None,
            bump_strength: 0.0,
            texture: None,
            checker_floor: false,
        };

        let sample_idx = 64 * 128 + 64;
        for (label, vp_mat, is_ortho) in [
            ("Mode 1 Perspective", z_persp, false),
            ("Mode 2 2.5D Oblique", z_oblique, true),
        ] {
            // (a) Far Blue Box ALONE genuinely covers pixel (64, 64).
            z_fb.clear_panel_sky(z_vp, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
            z_fb.draw_mesh_yup(
                z_vp,
                &far_box,
                far_model,
                vp_mat,
                z_eye,
                is_ortho,
                sun_dir_yup,
                blue_style,
            );
            let far_only = z_fb.color[sample_idx];
            let far_depth = z_fb.depth[sample_idx];
            assert!(
                far_only[2] > 0.30 && far_only[2] > far_only[0] * 3.0 && far_depth < 1.0,
                "{label}: far blue box did not cover center pixel (64, 64): rgb={far_only:?}, z={far_depth}"
            );

            // (b) Near Red Sphere ALONE also covers pixel (64, 64) at strictly smaller depth!
            z_fb.clear_panel_sky(z_vp, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
            z_fb.draw_mesh_yup(
                z_vp,
                &near_sphere,
                near_model,
                vp_mat,
                z_eye,
                is_ortho,
                sun_dir_yup,
                red_style,
            );
            let near_only = z_fb.color[sample_idx];
            let near_depth = z_fb.depth[sample_idx];
            assert!(
                near_only[0] > 0.30 && near_only[0] > near_only[2] * 3.0 && near_depth < far_depth,
                "{label}: near red sphere did not cover (64, 64) closer than far box: rgb={near_only:?}, near_z={near_depth}, far_z={far_depth}"
            );

            // (c) Draw Near FIRST then Far SECOND -> Z-buffer rejects Far at (64, 64).
            z_fb.clear_panel_sky(z_vp, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
            z_fb.draw_mesh_yup(
                z_vp,
                &near_sphere,
                near_model,
                vp_mat,
                z_eye,
                is_ortho,
                sun_dir_yup,
                red_style,
            );
            z_fb.draw_mesh_yup(
                z_vp,
                &far_box,
                far_model,
                vp_mat,
                z_eye,
                is_ortho,
                sun_dir_yup,
                blue_style,
            );
            assert_eq!(
                z_fb.color[sample_idx], near_only,
                "{label}: [near, far] failed to reject occluded far box"
            );

            // (d) Draw Far FIRST then Near SECOND -> Z-buffer overwrites Far with Near at (64, 64).
            z_fb.clear_panel_sky(z_vp, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
            z_fb.draw_mesh_yup(
                z_vp,
                &far_box,
                far_model,
                vp_mat,
                z_eye,
                is_ortho,
                sun_dir_yup,
                blue_style,
            );
            z_fb.draw_mesh_yup(
                z_vp,
                &near_sphere,
                near_model,
                vp_mat,
                z_eye,
                is_ortho,
                sun_dir_yup,
                red_style,
            );
            assert_eq!(
                z_fb.color[sample_idx], near_only,
                "{label}: [far, near] failed to overwrite far box with near sphere"
            );
        }
    }

    // 5. Resolve SSAA framebuffer, stamp crisp panel headers & column labels, and encode PNG!
    let mut rgba = fb.resolve_to_rgba8();

    // Panel divider & header banners
    draw_rect_rgba(&mut rgba, OUT_W, OUT_H, 0, 0, OUT_W, 34, [14, 20, 32, 225]);
    draw_rect_rgba(
        &mut rgba,
        OUT_W,
        OUT_H,
        0,
        OUT_H / 2 - 2,
        OUT_W,
        4,
        [72, 164, 235, 255],
    );
    draw_rect_rgba(
        &mut rgba,
        OUT_W,
        OUT_H,
        0,
        OUT_H / 2 + 2,
        OUT_W,
        34,
        [14, 20, 32, 225],
    );

    draw_text_rgba(
        &mut rgba,
        OUT_W,
        OUT_H,
        18,
        10,
        2,
        "PLATE A - MODE 1: PERSPECTIVE 3D (RH Y-UP, [0,1] Z, CCW FRONT-FACE)",
        [235, 244, 255, 255],
    );
    draw_text_rgba(
        &mut rgba,
        OUT_W,
        OUT_H,
        18,
        OUT_H / 2 + 12,
        2,
        "PLATE B - MODE 2: 2.5D OBLIQUE (Y-H PLANE: SQRT2 VERTICAL STRETCH VS 45-DEG ORTHO, CCW)",
        [170, 232, 255, 255],
    );

    for (slot, item) in items.iter().enumerate() {
        let cx = (OUT_W * (slot * 2 + 1)) / 16;
        let text_w = item.name.len() * 12;
        let tx = cx.saturating_sub(text_w / 2);
        for base_y in [OUT_H / 2 - 28, OUT_H - 26] {
            draw_rect_rgba(
                &mut rgba,
                OUT_W,
                OUT_H,
                tx.saturating_sub(6),
                base_y - 4,
                text_w + 12,
                21,
                [12, 16, 26, 205],
            );
            draw_text_rgba(
                &mut rgba,
                OUT_W,
                OUT_H,
                tx,
                base_y,
                2,
                item.name,
                [242, 222, 158, 255],
            );
        }
    }

    let png_out = encode_rgba_png(OUT_W as u32, OUT_H as u32, &rgba);
    assert!(
        png_out.len() > 24_000,
        "encoded PNG suspiciously small: {} B",
        png_out.len()
    );

    // Round-trip decode PNG in memory to verify integrity on both native & wasm32-wasip1!
    let decoder = png::Decoder::new(Cursor::new(&png_out));
    let mut reader = decoder.read_info().expect("valid PNG info");
    let info = reader.info();
    assert_eq!((info.width, info.height), (OUT_W as u32, OUT_H as u32));
    let mut decoded_buf = vec![0u8; reader.output_buffer_size().expect("PNG buffer size")];
    let frame_info = reader
        .next_frame(&mut decoded_buf)
        .expect("decode PNG frame");
    assert_eq!(frame_info.buffer_size(), OUT_W * OUT_H * 4);

    // Export contact-sheet PNG when M1_EXPORT_PNG is set or `/tmp` is writable on native.
    #[cfg(not(target_family = "wasm"))]
    {
        let out_path = std::env::var("M1_EXPORT_PNG")
            .unwrap_or_else(|_| "/tmp/patina_m1_dual_projection_proof.png".to_owned());
        if let Err(err) = std::fs::write(&out_path, &png_out) {
            eprintln!("Note: skipped writing {out_path}: {err}");
        }
    }
}
