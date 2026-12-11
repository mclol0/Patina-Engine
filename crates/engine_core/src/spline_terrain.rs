//! Deterministic 2D spline terrain: open hillside/platform profiles and closed island
//! contours evaluated via Catmull-Rom or linear spans, generating fill meshes, top-edge cap
//! ribbons, and fixed-step collision/surface queries identically across 64-bit native and Wasm.
#![forbid(unsafe_code)]

use crate::digest::sha256_hex;
use glam::Vec2;
use serde::{Deserialize, Serialize};

pub const MAX_SPLINE_POINTS: usize = 128;
pub const MAX_SPLINE_SUBDIVISIONS: u16 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplineTangentMode {
    #[default]
    Smooth,
    Corner,
}

fn default_cap_height() -> f32 {
    8.0
}
fn default_uv_scale() -> [f32; 2] {
    [32.0, 32.0]
}
fn default_fill_tint() -> [f32; 4] {
    [0.42, 0.29, 0.20, 1.0]
}
fn default_cap_tint() -> [f32; 4] {
    [0.24, 0.72, 0.38, 1.0]
}

fn valid_asset_path(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    !s.contains(['\\', ':', '\0'])
        && s.len() <= 256
        && s.split('/')
            .all(|seg| !matches!(seg, "" | "." | "..") && !seg.chars().any(char::is_control))
}

fn finite2(v: [f32; 2]) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= 1_000_000.0)
}

fn finite_color(c: [f32; 4]) -> bool {
    c.iter().all(|x| x.is_finite() && (0.0..=4.0).contains(x))
}

/// Control node along a 2D spline terrain contour in entity-local pixels (`+X` right, `+Y` down).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SplinePoint2d {
    pub position: [f32; 2],
    pub tangent_mode: SplineTangentMode,
    /// Top/edge cap thickness extruded along the outward surface normal in pixels.
    pub cap_height: f32,
}

impl Default for SplinePoint2d {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0],
            tangent_mode: SplineTangentMode::Smooth,
            cap_height: default_cap_height(),
        }
    }
}

/// Authored & runtime 2D spline terrain component (`engine.spline_terrain_2d`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SplineTerrain2dConfig {
    pub enabled: bool,
    /// When `false`, extrudes a vertical fill skirt down to `base_y`. When `true`, closes and
    /// ear-clip triangulates the polygon interior.
    pub closed: bool,
    /// Curve samples per control span (`1..=16`).
    pub subdivisions: u16,
    /// Entity-local bottom Y coordinate for open terrain skirts (`+Y` down).
    pub base_y: f32,
    /// Catmull-Rom tension (`0.0..=1.0`, default `0.5`).
    pub tension: f32,
    /// Enables surface/circle collision generation along the contour.
    pub solid_collision: bool,
    pub draw_order: i16,
    /// Optional project-relative PNG for fill tiling (empty uses procedural solid color).
    pub fill_image: String,
    /// Optional project-relative PNG for top-edge cap ribbon (empty uses procedural solid color).
    pub cap_image: String,
    pub fill_tint: [f32; 4],
    pub cap_tint: [f32; 4],
    pub uv_scale: [f32; 2],
    pub points: Vec<SplinePoint2d>,
}

impl Default for SplineTerrain2dConfig {
    fn default() -> Self {
        Self::sample_hill()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplineSample2d {
    pub position: Vec2,
    /// Outward/upward unit normal in `+Y` down space (for a flat horizontal floor, `(0, -1)`).
    pub normal: Vec2,
    pub arc_length: f32,
    pub cap_height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplineMeshVertex2d {
    pub position: Vec2,
    pub uv: Vec2,
}

/// Deterministic evaluated geometry and surface collision data for one [`SplineTerrain2dConfig`].
#[derive(Clone, Debug, PartialEq)]
pub struct EvaluatedSplineTerrain2d {
    pub closed: bool,
    pub contour: Vec<SplineSample2d>,
    pub fill_vertices: Vec<SplineMeshVertex2d>,
    pub fill_indices: Vec<u32>,
    pub cap_vertices: Vec<SplineMeshVertex2d>,
    pub cap_indices: Vec<u32>,
    pub collision_segments: Vec<[Vec2; 2]>,
}

impl EvaluatedSplineTerrain2d {
    /// Returns the highest (smallest Y in `+Y` down space) terrain surface crossing `world_x`.
    #[must_use]
    pub fn sample_surface_y(&self, world_x: f32) -> Option<f32> {
        let mut best_y: Option<f32> = None;
        for &[a, b] in &self.collision_segments {
            let min_x = a.x.min(b.x);
            let max_x = a.x.max(b.x);
            if world_x < min_x || world_x > max_x {
                continue;
            }
            let span = b.x - a.x;
            let y = if span.abs() < 1e-5 {
                a.y.min(b.y)
            } else {
                let t = ((world_x - a.x) / span).clamp(0.0, 1.0);
                a.y + (b.y - a.y) * t
            };
            best_y = Some(best_y.map_or(y, |cur| cur.min(y)));
        }
        best_y
    }

    /// Resolves a 2D circle against all surface segments, returning the minimum depenetration vector.
    #[must_use]
    pub fn resolve_circle_collision(&self, center: Vec2, radius: f32) -> Option<Vec2> {
        if !radius.is_finite() || radius <= 0.0 {
            return None;
        }
        let mut total_push = Vec2::ZERO;
        let mut hit = false;
        let mut p = center;
        for &[a, b] in &self.collision_segments {
            let ab = b - a;
            let len_sq = ab.length_squared();
            let closest = if len_sq < 1e-6 {
                a
            } else {
                let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
                a + ab * t
            };
            let diff = p - closest;
            let dist_sq = diff.length_squared();
            if dist_sq < radius * radius {
                let dist = dist_sq.sqrt();
                let normal = if dist > 1e-5 {
                    diff / dist
                } else {
                    // Fallback to upward normal of segment in +Y down space.
                    let n = Vec2::new(ab.y, -ab.x).normalize_or_zero();
                    if n.length_squared() > 0.5 {
                        n
                    } else {
                        Vec2::new(0.0, -1.0)
                    }
                };
                let push = normal * (radius - dist);
                p += push;
                total_push += push;
                hit = true;
            }
        }
        hit.then_some(total_push)
    }

    /// Fixed-width canonical SHA-256 digest identical on 64-bit native and `wasm32-wasip1`.
    #[must_use]
    pub fn canonical_digest(&self) -> String {
        let mut bytes = Vec::with_capacity(512);
        let push_u32 = |buf: &mut Vec<u8>, v: u32| buf.extend_from_slice(&v.to_le_bytes());
        let push_f32 = |buf: &mut Vec<u8>, v: f32| {
            let c = if v == 0.0 { 0.0f32 } else { v };
            buf.extend_from_slice(&c.to_bits().to_le_bytes());
        };
        bytes.push(u8::from(self.closed));
        push_u32(
            &mut bytes,
            u32::try_from(self.contour.len()).unwrap_or(u32::MAX),
        );
        for s in &self.contour {
            push_f32(&mut bytes, s.position.x);
            push_f32(&mut bytes, s.position.y);
            push_f32(&mut bytes, s.normal.x);
            push_f32(&mut bytes, s.normal.y);
        }
        push_u32(
            &mut bytes,
            u32::try_from(self.fill_vertices.len()).unwrap_or(u32::MAX),
        );
        for v in &self.fill_vertices {
            push_f32(&mut bytes, v.position.x);
            push_f32(&mut bytes, v.position.y);
        }
        push_u32(
            &mut bytes,
            u32::try_from(self.cap_vertices.len()).unwrap_or(u32::MAX),
        );
        for v in &self.cap_vertices {
            push_f32(&mut bytes, v.position.x);
            push_f32(&mut bytes, v.position.y);
        }
        sha256_hex(&bytes)
    }
}

fn catmull_rom(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, t: f32, tension: f32) -> Vec2 {
    let t2 = t * t;
    let t3 = t2 * t;
    let m1 = (p2 - p0) * tension;
    let m2 = (p3 - p1) * tension;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    p1 * h00 + m1 * h10 + p2 * h01 + m2 * h11
}

fn signed_area_2d(pts: &[Vec2]) -> f32 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    sum * 0.5
}

fn point_in_tri(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let cross = |u: Vec2, v: Vec2, w: Vec2| (v.x - u.x) * (w.y - u.y) - (v.y - u.y) * (w.x - u.x);
    let d1 = cross(p, a, b);
    let d2 = cross(p, b, c);
    let d3 = cross(p, c, a);
    let has_neg = d1 < -1e-5 || d2 < -1e-5 || d3 < -1e-5;
    let has_pos = d1 > 1e-5 || d2 > 1e-5 || d3 > 1e-5;
    !(has_neg && has_pos)
}

/// Deterministic ear-clipping triangulation for arbitrary simple closed 2D polygons.
fn ear_clip_polygon(pts: &[Vec2]) -> Vec<u32> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let area = signed_area_2d(pts);
    if area.abs() < 1e-5 {
        return Vec::new();
    }
    // Positive signed area in +Y down space means clockwise visually; orient indices consistently.
    let mut remaining: Vec<usize> = if area > 0.0 {
        (0..n).collect()
    } else {
        (0..n).rev().collect()
    };
    let mut out = Vec::with_capacity((n - 2) * 3);
    let mut guard = n * n;
    while remaining.len() > 3 && guard > 0 {
        guard -= 1;
        let len = remaining.len();
        let mut clipped = false;
        for i in 0..len {
            let prev = remaining[(i + len - 1) % len];
            let curr = remaining[i];
            let next = remaining[(i + 1) % len];
            let (a, b, c) = (pts[prev], pts[curr], pts[next]);
            let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
            if cross <= 1e-5 {
                continue;
            }
            let contains_other = remaining.iter().any(|&other| {
                other != prev && other != curr && other != next && point_in_tri(pts[other], a, b, c)
            });
            if !contains_other {
                out.push(u32::try_from(prev).unwrap_or(0));
                out.push(u32::try_from(curr).unwrap_or(0));
                out.push(u32::try_from(next).unwrap_or(0));
                remaining.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if remaining.len() == 3 {
        out.push(u32::try_from(remaining[0]).unwrap_or(0));
        out.push(u32::try_from(remaining[1]).unwrap_or(0));
        out.push(u32::try_from(remaining[2]).unwrap_or(0));
    }
    out
}

impl SplineTerrain2dConfig {
    /// Strict validation of control points, subdivisions, bounds, colors, and asset paths.
    pub fn validate(&self) -> Result<(), String> {
        let min_pts = if self.closed { 3 } else { 2 };
        if self.points.len() < min_pts || self.points.len() > MAX_SPLINE_POINTS {
            return Err(format!(
                "spline terrain requires {min_pts}..={MAX_SPLINE_POINTS} control points"
            ));
        }
        if self.subdivisions == 0 || self.subdivisions > MAX_SPLINE_SUBDIVISIONS {
            return Err(format!(
                "subdivisions must be in 1..={MAX_SPLINE_SUBDIVISIONS}"
            ));
        }
        if !self.base_y.is_finite()
            || self.base_y.abs() > 1_000_000.0
            || !self.tension.is_finite()
            || !(0.0..=1.0).contains(&self.tension)
        {
            return Err("invalid base_y or tension".into());
        }
        if !valid_asset_path(&self.fill_image) || !valid_asset_path(&self.cap_image) {
            return Err("invalid project-relative fill_image or cap_image path".into());
        }
        if !finite_color(self.fill_tint) || !finite_color(self.cap_tint) {
            return Err("invalid fill_tint or cap_tint".into());
        }
        if !finite2(self.uv_scale) || self.uv_scale[0] <= 0.0 || self.uv_scale[1] <= 0.0 {
            return Err("uv_scale components must be finite and > 0".into());
        }
        for (i, p) in self.points.iter().enumerate() {
            if !finite2(p.position)
                || !p.cap_height.is_finite()
                || !(0.0..=512.0).contains(&p.cap_height)
            {
                return Err(format!("invalid spline control point {i}"));
            }
        }
        Ok(())
    }

    /// Evaluates the contour polyline, fill triangle mesh, cap ribbon mesh, and collision segments.
    #[must_use]
    pub fn evaluate(&self, root_pos: Vec2) -> EvaluatedSplineTerrain2d {
        let n = self.points.len();
        if n < 2 || (self.closed && n < 3) {
            return EvaluatedSplineTerrain2d {
                closed: self.closed,
                contour: Vec::new(),
                fill_vertices: Vec::new(),
                fill_indices: Vec::new(),
                cap_vertices: Vec::new(),
                cap_indices: Vec::new(),
                collision_segments: Vec::new(),
            };
        }

        let subs = usize::from(self.subdivisions.clamp(1, MAX_SPLINE_SUBDIVISIONS));
        let span_count = if self.closed { n } else { n - 1 };
        let mut raw_pts: Vec<(Vec2, f32)> = Vec::with_capacity(span_count * subs + 1);

        let pt_at = |idx: isize| -> Vec2 {
            let resolved = if self.closed {
                idx.rem_euclid(n as isize) as usize
            } else {
                idx.clamp(0, (n - 1) as isize) as usize
            };
            root_pos + Vec2::from_array(self.points[resolved].position)
        };

        for span in 0..span_count {
            let i1 = span;
            let i2 = (span + 1) % n;
            let p0 = pt_at(span as isize - 1);
            let p1 = pt_at(span as isize);
            let p2 = pt_at(span as isize + 1);
            let p3 = pt_at(span as isize + 2);
            let h1 = self.points[i1].cap_height;
            let h2 = self.points[i2].cap_height;
            let linear = self.points[i1].tangent_mode == SplineTangentMode::Corner
                || self.points[i2].tangent_mode == SplineTangentMode::Corner;

            let steps = if !self.closed && span == span_count - 1 {
                subs + 1
            } else {
                subs
            };
            for s in 0..steps {
                let t = s as f32 / subs as f32;
                let pos = if linear {
                    p1.lerp(p2, t)
                } else {
                    catmull_rom(p0, p1, p2, p3, t, self.tension)
                };
                let cap_h = h1 + (h2 - h1) * t;
                raw_pts.push((pos, cap_h));
            }
        }

        // Compute arc lengths and outward/upward normals.
        let m = raw_pts.len();
        let closed_orient = if self.closed {
            let poly: Vec<Vec2> = raw_pts.iter().map(|(p, _)| *p).collect();
            if signed_area_2d(&poly) >= 0.0 {
                1.0f32
            } else {
                -1.0f32
            }
        } else {
            1.0f32
        };

        let mut contour = Vec::with_capacity(m);
        let mut arc = 0.0f32;
        for i in 0..m {
            let pos = raw_pts[i].0;
            if i > 0 {
                arc += pos.distance(raw_pts[i - 1].0);
            }
            let prev = if i > 0 {
                raw_pts[i - 1].0
            } else if self.closed {
                raw_pts[m - 1].0
            } else {
                pos
            };
            let next = if i + 1 < m {
                raw_pts[i + 1].0
            } else if self.closed {
                raw_pts[0].0
            } else {
                pos
            };
            let tangent = (next - prev).normalize_or_zero();
            // For left-to-right (+X) in +Y down space, (ty, -tx) points UP (0, -1)!
            let mut normal = Vec2::new(tangent.y, -tangent.x) * closed_orient;
            if normal.length_squared() < 0.25 {
                normal = Vec2::new(0.0, -1.0);
            }
            contour.push(SplineSample2d {
                position: pos,
                normal: normal.normalize_or_zero(),
                arc_length: arc,
                cap_height: raw_pts[i].1,
            });
        }

        // Build collision segments along the evaluated contour.
        let mut collision_segments = Vec::new();
        if self.solid_collision {
            let segs = if self.closed { m } else { m.saturating_sub(1) };
            for i in 0..segs {
                let a = contour[i].position;
                let b = contour[(i + 1) % m].position;
                if a.distance_squared(b) > 1e-6 {
                    collision_segments.push([a, b]);
                }
            }
        }

        let uv_sx = self.uv_scale[0].max(1e-3);
        let uv_sy = self.uv_scale[1].max(1e-3);

        // Build fill triangle mesh.
        let mut fill_vertices = Vec::new();
        let mut fill_indices = Vec::new();
        if self.closed {
            let poly: Vec<Vec2> = contour.iter().map(|s| s.position).collect();
            for &p in &poly {
                fill_vertices.push(SplineMeshVertex2d {
                    position: p,
                    uv: Vec2::new((p.x - root_pos.x) / uv_sx, (p.y - root_pos.y) / uv_sy),
                });
            }
            fill_indices = ear_clip_polygon(&poly);
        } else {
            let floor_y = root_pos.y + self.base_y;
            for s in &contour {
                let top = s.position;
                let bot = Vec2::new(top.x, floor_y.max(top.y + 1.0));
                fill_vertices.push(SplineMeshVertex2d {
                    position: top,
                    uv: Vec2::new((top.x - root_pos.x) / uv_sx, (top.y - root_pos.y) / uv_sy),
                });
                fill_vertices.push(SplineMeshVertex2d {
                    position: bot,
                    uv: Vec2::new((bot.x - root_pos.x) / uv_sx, (bot.y - root_pos.y) / uv_sy),
                });
            }
            for i in 0..m.saturating_sub(1) {
                let base = u32::try_from(i * 2).unwrap_or(0);
                fill_indices.extend_from_slice(&[
                    base,
                    base + 2,
                    base + 1,
                    base + 1,
                    base + 2,
                    base + 3,
                ]);
            }
        }

        // Build top/edge cap ribbon mesh along contour spans.
        let mut cap_vertices = Vec::new();
        let mut cap_indices = Vec::new();
        let cap_spans = if self.closed { m } else { m.saturating_sub(1) };
        for i in 0..cap_spans {
            let a = contour[i];
            let b = contour[(i + 1) % m];
            if a.cap_height <= 0.0 && b.cap_height <= 0.0 {
                continue;
            }
            if self.closed && a.normal.y > -0.15 && b.normal.y > -0.15 {
                // Only cap upward-facing island rim edges on closed islands.
                continue;
            }
            let a_outer = a.position + a.normal * a.cap_height;
            let b_outer = b.position + b.normal * b.cap_height;
            let base = u32::try_from(cap_vertices.len()).unwrap_or(0);
            let ua = a.arc_length / uv_sx;
            let ub = if i + 1 < m {
                b.arc_length / uv_sx
            } else {
                (a.arc_length + a.position.distance(b.position)) / uv_sx
            };
            cap_vertices.push(SplineMeshVertex2d {
                position: a_outer,
                uv: Vec2::new(ua, 0.0),
            });
            cap_vertices.push(SplineMeshVertex2d {
                position: a.position,
                uv: Vec2::new(ua, 1.0),
            });
            cap_vertices.push(SplineMeshVertex2d {
                position: b_outer,
                uv: Vec2::new(ub, 0.0),
            });
            cap_vertices.push(SplineMeshVertex2d {
                position: b.position,
                uv: Vec2::new(ub, 1.0),
            });
            cap_indices.extend_from_slice(&[
                base,
                base + 2,
                base + 1,
                base + 1,
                base + 2,
                base + 3,
            ]);
        }

        EvaluatedSplineTerrain2d {
            closed: self.closed,
            contour,
            fill_vertices,
            fill_indices,
            cap_vertices,
            cap_indices,
            collision_segments,
        }
    }

    /// Reference rolling meadow hill spline (open skirt + grassy cap + smooth crest).
    #[must_use]
    pub fn sample_hill() -> Self {
        Self {
            enabled: true,
            closed: false,
            subdivisions: 8,
            base_y: 52.0,
            tension: 0.5,
            solid_collision: true,
            draw_order: 0,
            fill_image: String::new(),
            cap_image: String::new(),
            fill_tint: default_fill_tint(),
            cap_tint: default_cap_tint(),
            uv_scale: default_uv_scale(),
            points: vec![
                SplinePoint2d {
                    position: [-140.0, 14.0],
                    tangent_mode: SplineTangentMode::Smooth,
                    cap_height: 8.0,
                },
                SplinePoint2d {
                    position: [-60.0, 8.0],
                    tangent_mode: SplineTangentMode::Smooth,
                    cap_height: 8.0,
                },
                SplinePoint2d {
                    position: [0.0, -18.0],
                    tangent_mode: SplineTangentMode::Smooth,
                    cap_height: 10.0,
                },
                SplinePoint2d {
                    position: [70.0, 6.0],
                    tangent_mode: SplineTangentMode::Smooth,
                    cap_height: 8.0,
                },
                SplinePoint2d {
                    position: [140.0, 16.0],
                    tangent_mode: SplineTangentMode::Corner,
                    cap_height: 8.0,
                },
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_hill_generates_fill_cap_surface_height_and_circle_collision() {
        let hill = SplineTerrain2dConfig::sample_hill();
        hill.validate().expect("sample hill validates");
        let root = Vec2::new(160.0, 120.0);
        let eval = hill.evaluate(root);

        assert!(!eval.closed);
        assert_eq!(eval.contour.len(), 4 * 8 + 1);
        assert!(!eval.fill_indices.is_empty());
        assert!(!eval.cap_indices.is_empty());
        assert_eq!(eval.collision_segments.len(), 32);

        // Crest at x=160 should sit near 120 - 18 = 102 (higher than edges near 134).
        let y_crest = eval.sample_surface_y(160.0).expect("surface at crest");
        let y_left = eval.sample_surface_y(40.0).expect("surface on left");
        assert!(
            (y_crest - 102.0).abs() < 0.2,
            "unexpected crest y={y_crest}"
        );
        assert!(y_crest < y_left - 20.0);

        // Circle sinking into crest gets pushed upward (-Y).
        let push = eval
            .resolve_circle_collision(Vec2::new(160.0, y_crest - 2.0), 8.0)
            .expect("circle touches crest");
        assert!(push.y < -5.0, "expected upward depenetration, got {push:?}");
    }

    #[test]
    fn closed_concave_island_ear_clips_and_caps_top_rim() {
        let island = SplineTerrain2dConfig {
            closed: true,
            subdivisions: 2,
            points: vec![
                SplinePoint2d {
                    position: [-40.0, -20.0],
                    tangent_mode: SplineTangentMode::Corner,
                    cap_height: 6.0,
                },
                SplinePoint2d {
                    position: [0.0, -4.0], // concave dip!
                    tangent_mode: SplineTangentMode::Corner,
                    cap_height: 6.0,
                },
                SplinePoint2d {
                    position: [40.0, -20.0],
                    tangent_mode: SplineTangentMode::Corner,
                    cap_height: 6.0,
                },
                SplinePoint2d {
                    position: [32.0, 24.0],
                    tangent_mode: SplineTangentMode::Corner,
                    cap_height: 6.0,
                },
                SplinePoint2d {
                    position: [-32.0, 24.0],
                    tangent_mode: SplineTangentMode::Corner,
                    cap_height: 6.0,
                },
            ],
            ..Default::default()
        };
        island.validate().unwrap();
        let eval = island.evaluate(Vec2::new(100.0, 100.0));
        assert_eq!(eval.contour.len(), 10);
        // 10-vertex simple polygon triangulates into exactly 8 triangles (24 indices).
        assert_eq!(eval.fill_indices.len(), 24);
        assert!(!eval.cap_indices.is_empty());
        assert_eq!(eval.canonical_digest().len(), 64);
    }

    #[test]
    fn spline_validation_rejects_bad_counts_subdivisions_and_paths() {
        let mut too_few = SplineTerrain2dConfig::sample_hill();
        too_few.points.truncate(1);
        assert!(too_few.validate().is_err());

        let mut bad_sub = SplineTerrain2dConfig::sample_hill();
        bad_sub.subdivisions = 0;
        assert!(bad_sub.validate().is_err());

        let mut bad_path = SplineTerrain2dConfig::sample_hill();
        bad_path.cap_image = "../evil.png".into();
        assert!(bad_path.validate().is_err());
    }
}
