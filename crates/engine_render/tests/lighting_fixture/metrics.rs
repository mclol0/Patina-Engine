//! Connectivity metrics (ADR-0007 §7.0 of the scope; reference `connectivity_case`,
//! `attachment_report`, `_components`, `_dilate`, `plan_shapes`, `swept_mask`,
//! `independent_projection`). Test-only: none of this is engine API.
//!
//! The (d) closed form below is written from the part definitions in `f64` and shares no code
//! with `engine_render::lighting::cpu`, so (d) is a cross-check, not self-consistency.

use std::collections::VecDeque;

use engine_render::lighting::{GableAxis, PartShape, ProxyPart};

/// 8-connected component labels in row-major scan order (0 = background) and their count.
pub fn components8(m: &[bool], w: usize, h: usize) -> (Vec<u32>, u32) {
    let mut lab = vec![0u32; m.len()];
    let mut n = 0u32;
    let mut q = VecDeque::new();
    for start in 0..m.len() {
        if !m[start] || lab[start] != 0 {
            continue;
        }
        n += 1;
        lab[start] = n;
        q.push_back(start);
        while let Some(i) = q.pop_front() {
            let (cy, cx) = ((i / w) as i64, (i % w) as i64);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (yy, xx) = (cy + dy, cx + dx);
                    if yy < 0 || xx < 0 || yy >= h as i64 || xx >= w as i64 {
                        continue;
                    }
                    let j = yy as usize * w + xx as usize;
                    if m[j] && lab[j] == 0 {
                        lab[j] = n;
                        q.push_back(j);
                    }
                }
            }
        }
    }
    (lab, n)
}

/// 3×3 dilation.
pub fn dilate8(m: &[bool], w: usize, h: usize) -> Vec<bool> {
    let mut o = vec![false; m.len()];
    for y in 0..h {
        for x in 0..w {
            if !m[y * w + x] {
                continue;
            }
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (yy, xx) = (y as i64 + dy, x as i64 + dx);
                    if yy >= 0 && xx >= 0 && yy < h as i64 && xx < w as i64 {
                        o[yy as usize * w + xx as usize] = true;
                    }
                }
            }
        }
    }
    o
}

/// Check (a): every component of ≥ 4 px touches `dilate(F_contact)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attachment {
    pub components: u32,
    pub big: u32,
    pub detached_big: u32,
    pub detached_specks: u32,
}

pub fn attachment(s: &[bool], fc: &[bool], w: usize, h: usize) -> Attachment {
    let (lab, n) = components8(s, w, h);
    let fd = dilate8(fc, w, h);
    let mut sizes = vec![0u32; n as usize + 1];
    let mut touch = vec![false; n as usize + 1];
    for i in 0..s.len() {
        sizes[lab[i] as usize] += 1;
        if fd[i] && s[i] {
            touch[lab[i] as usize] = true;
        }
    }
    let mut a = Attachment {
        components: n,
        big: 0,
        detached_big: 0,
        detached_specks: 0,
    };
    for c in 1..=n as usize {
        if sizes[c] >= 4 {
            a.big += 1;
            if !touch[c] {
                a.detached_big += 1;
            }
        } else if !touch[c] {
            a.detached_specks += 1;
        }
    }
    a
}

/// A part's plan shape for the swept test (c): `(x0, x1, y0, y1)` rectangle or `(cx, cy, rx, ry)`
/// ellipse, `f64`.
#[derive(Debug, Clone, Copy)]
pub enum PlanShape {
    Rect([f64; 4]),
    Ellipse([f64; 4]),
}

pub fn plan_shapes(parts: &[ProxyPart]) -> Vec<PlanShape> {
    let f = f64::from;
    parts
        .iter()
        .map(|p| match p.shape {
            PartShape::Box { min, max } => {
                PlanShape::Rect([f(min.x), f(max.x), f(min.y), f(max.y)])
            }
            PartShape::Silhouette {
                plane_y,
                thickness,
                x,
                ..
            } => PlanShape::Rect([f(x[0]), f(x[1]), f(plane_y) - f(thickness), f(plane_y)]),
            PartShape::Gable { min, max, .. } => {
                PlanShape::Rect([f(min.x), f(max.x), f(min.y), f(max.y)])
            }
            PartShape::Cylinder { center, radii, .. } => {
                PlanShape::Ellipse([f(center.x), f(center.y), f(radii.x), f(radii.y)])
            }
            PartShape::Capsule { center, radius, .. } => {
                PlanShape::Ellipse([f(center.x), f(center.y), f(radius), f(radius)])
            }
            PartShape::Ellipsoid { center, radii } => {
                let (cz, rz) = (f(center.z), f(radii.z));
                let sc = if cz >= 0.0 {
                    1.0
                } else {
                    (1.0 - (cz / rz).powi(2)).max(0.0).sqrt()
                };
                PlanShape::Ellipse([f(center.x), f(center.y), f(radii.x) * sc, f(radii.y) * sc])
            }
        })
        .collect()
}

/// Points `p` with `p − s·u` in some plan shape for some `s >= 0`.
pub fn swept(shapes: &[PlanShape], x: f64, y: f64, u: [f64; 2]) -> bool {
    shapes.iter().any(|sh| match *sh {
        PlanShape::Rect([xa, xb, ya, yb]) => {
            let mut tlo = f64::NEG_INFINITY;
            let mut thi = f64::INFINITY;
            let mut ok = true;
            for (p, dc, a, b) in [(x, -u[0], xa, xb), (y, -u[1], ya, yb)] {
                if dc.abs() < 1e-12 {
                    ok &= p >= a && p <= b;
                } else {
                    let (t1, t2) = ((a - p) / dc, (b - p) / dc);
                    tlo = tlo.max(t1.min(t2));
                    thi = thi.min(t1.max(t2));
                }
            }
            ok && thi >= tlo.max(0.0)
        }
        PlanShape::Ellipse([cx, cy, rx, ry]) => {
            let (ox, oy) = ((x - cx) / rx, (y - cy) / ry);
            let (dx, dy) = (-u[0] / rx, -u[1] / ry);
            let a = dx * dx + dy * dy;
            let b = 2.0 * (ox * dx + oy * dy);
            let c = ox * ox + oy * oy - 1.0;
            let disc = b * b - 4.0 * a * c;
            let thi = (-b + disc.max(0.0).sqrt()) / (2.0 * a);
            disc >= 0.0 && thi >= 0.0
        }
    })
}

fn ind_planes(x: f64, y: f64, d: [f64; 3], planes: &[([f64; 3], f64)]) -> (bool, f64, f64) {
    let (mut t0, mut t1, mut ok) = (f64::NEG_INFINITY, f64::INFINITY, true);
    for &(n, c) in planes {
        let nd = n[0] * d[0] + n[1] * d[1] + n[2] * d[2];
        let no = n[0] * x + n[1] * y;
        if nd.abs() < 1e-300 {
            ok &= no <= c;
            continue;
        }
        let t = (c - no) / nd;
        if nd > 0.0 {
            t1 = t1.min(t);
        } else {
            t0 = t0.max(t);
        }
    }
    (ok && t0 <= t1, t0, t1)
}

fn ind_quadric(a: f64, b: f64, c: f64) -> (bool, f64, f64) {
    let disc = b * b - 4.0 * a * c;
    let sq = disc.max(0.0).sqrt();
    (disc >= 0.0, (-b - sq) / (2.0 * a), (-b + sq) / (2.0 * a))
}

fn ind_ellipsoid(x: f64, y: f64, d: [f64; 3], c: [f64; 3], r: [f64; 3]) -> (bool, f64, f64) {
    let (ox, oy, oz) = ((x - c[0]) / r[0], (y - c[1]) / r[1], -c[2] / r[2]);
    let (dx, dy, dz) = (d[0] / r[0], d[1] / r[1], d[2] / r[2]);
    ind_quadric(
        dx * dx + dy * dy + dz * dz,
        2.0 * (ox * dx + oy * dy + oz * dz),
        ox * ox + oy * oy + oz * oz - 1.0,
    )
}

/// Independent `f64` interval of the line `(x, y, 0) + t·d` through a part.
pub fn ind_interval(p: &PartShape, x: f64, y: f64, d: [f64; 3]) -> (bool, f64, f64) {
    let f = f64::from;
    let boxp = |x0: f64, y0: f64, h0: f64, x1: f64, y1: f64, h1: f64| {
        [
            ([1.0, 0.0, 0.0], x1),
            ([-1.0, 0.0, 0.0], -x0),
            ([0.0, 1.0, 0.0], y1),
            ([0.0, -1.0, 0.0], -y0),
            ([0.0, 0.0, 1.0], h1),
            ([0.0, 0.0, -1.0], -h0),
        ]
    };
    match *p {
        PartShape::Box { min, max } => ind_planes(
            x,
            y,
            d,
            &boxp(f(min.x), f(min.y), f(min.z), f(max.x), f(max.y), f(max.z)),
        ),
        PartShape::Silhouette {
            plane_y,
            thickness,
            x: xs,
            h,
            ..
        } => ind_planes(
            x,
            y,
            d,
            &boxp(
                f(xs[0]),
                f(plane_y) - f(thickness),
                f(h[0]),
                f(xs[1]),
                f(plane_y),
                f(h[1]),
            ),
        ),
        PartShape::Gable {
            min,
            max,
            eave,
            ridge,
            axis,
        } => {
            let (x0, y0, x1, y1, e, r) =
                (f(min.x), f(min.y), f(max.x), f(max.y), f(eave), f(ridge));
            let mut planes = vec![
                ([1.0, 0.0, 0.0], x1),
                ([-1.0, 0.0, 0.0], -x0),
                ([0.0, 1.0, 0.0], y1),
                ([0.0, -1.0, 0.0], -y0),
                ([0.0, 0.0, -1.0], 0.0),
            ];
            match axis {
                GableAxis::Y => {
                    let (c, k) = ((x0 + x1) / 2.0, (r - e) / ((x1 - x0) / 2.0));
                    planes.push(([k, 0.0, 1.0], r + k * c));
                    planes.push(([-k, 0.0, 1.0], r - k * c));
                }
                GableAxis::X => {
                    let (c, k) = ((y0 + y1) / 2.0, (r - e) / ((y1 - y0) / 2.0));
                    planes.push(([0.0, k, 1.0], r + k * c));
                    planes.push(([0.0, -k, 1.0], r - k * c));
                }
            }
            ind_planes(x, y, d, &planes)
        }
        PartShape::Ellipsoid { center, radii } => ind_ellipsoid(
            x,
            y,
            d,
            [f(center.x), f(center.y), f(center.z)],
            [f(radii.x), f(radii.y), f(radii.z)],
        ),
        PartShape::Cylinder { center, radii, h } => ind_straight(
            x,
            y,
            d,
            f(center.x),
            f(center.y),
            f(radii.x),
            f(radii.y),
            f(h[0]),
            f(h[1]),
        ),
        PartShape::Capsule { center, radius, h } => {
            let (cx, cy, r) = (f(center.x), f(center.y), f(radius));
            let a = f(h[1]) - r;
            let (ok, t0, t1) = ind_straight(x, y, d, cx, cy, r, r, f(h[0]), a);
            let (mut oks, mut s0, s1) = ind_ellipsoid(x, y, d, [cx, cy, a], [r, r, r]);
            s0 = s0.max(a.max(f(h[0])) / d[2]);
            oks &= s0 <= s1;
            let mut lo = if ok { t0 } else { f64::INFINITY };
            let mut hi = if ok { t1 } else { f64::NEG_INFINITY };
            if oks {
                lo = lo.min(s0);
                hi = hi.max(s1);
            }
            (ok || oks, lo, hi)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn ind_straight(
    x: f64,
    y: f64,
    d: [f64; 3],
    cx: f64,
    cy: f64,
    rx: f64,
    ry: f64,
    h0: f64,
    h1: f64,
) -> (bool, f64, f64) {
    let (ox, oy) = ((x - cx) / rx, (y - cy) / ry);
    let (dx, dy) = (d[0] / rx, d[1] / ry);
    let (okq, ta, tb) = ind_quadric(
        dx * dx + dy * dy,
        2.0 * (ox * dx + oy * dy),
        ox * ox + oy * oy - 1.0,
    );
    let (lo, hi) = (h0 / d[2], h1 / d[2]);
    let (t0, t1) = (ta.max(lo.min(hi)), tb.min(lo.max(hi)));
    (okq && t0 <= t1 && h1 >= h0, t0, t1)
}

/// Uncarved ground shadow in `f64`: the light ray from ground point `(x, y)` is inside a casting
/// part at a height `t > bias` (reference `independent_projection`).
pub fn independent_projection(parts: &[ProxyPart], d: [f32; 2], x: f64, y: f64, bias: f64) -> bool {
    let dir = [-f64::from(d[0]), -f64::from(d[1]), 1.0];
    parts.iter().filter(|p| p.casts).any(|p| {
        let (ok, t0, t1) = ind_interval(&p.shape, x, y, dir);
        ok && t1 >= t0.max(0.0) && t1 > bias
    })
}
