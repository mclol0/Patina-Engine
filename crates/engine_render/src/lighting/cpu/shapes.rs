//! Line–part intervals (reference `part_interval`, `part_cover_t`, `_poly`, `_box_planes`,
//! `_gable_planes`, `_quad`, `_ellipsoid`, `_cylinder`, `_capsule`).
//!
//! A line is `P(t) = O + t·D`. Every part is convex, so the line meets it in one interval
//! `[t0, t1]`; `n1` is the unit outward normal at the exit `t1`. Nothing is clipped by the
//! ground and nothing is carved here.

use super::{dot3, normalize_guarded, np_max, np_min};
use crate::lighting::proxy::{GableAxis, PartShape};

/// Result of [`part_interval`]: `hit` iff the line meets the part; `t0`/`t1` entry and exit;
/// `n1` the unit outward normal at the exit (computed even on a miss, as the reference does).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub hit: bool,
    pub t0: f32,
    pub t1: f32,
    pub n1: [f32; 3],
}

/// One half-space `n·P <= c` with its unit normal.
#[derive(Debug, Clone, Copy)]
struct Plane {
    n: [f32; 3],
    c: f32,
    unit: [f32; 3],
}

impl Plane {
    fn new(n: [f32; 3], c: f32) -> Self {
        // 1-D numpy norm of a normal with at most two non-zero components: sqrt((n0² + n1²) + n2²)
        let len = dot3(n, n).sqrt();
        Self {
            n,
            c,
            unit: [n[0] / len, n[1] / len, n[2] / len],
        }
    }
}

/// `−v` as the reference computes it from its (integer) table values: a zero stays `+0`, so the
/// signed zeros of the plane constants (and of `t`) match.
#[inline]
fn neg(v: f32) -> f32 {
    0.0 - v
}

fn box_planes(mn: [f32; 3], mx: [f32; 3]) -> [Plane; 6] {
    [
        Plane::new([1.0, 0.0, 0.0], mx[0]),
        Plane::new([-1.0, 0.0, 0.0], neg(mn[0])),
        Plane::new([0.0, 1.0, 0.0], mx[1]),
        Plane::new([0.0, -1.0, 0.0], neg(mn[1])),
        Plane::new([0.0, 0.0, 1.0], mx[2]),
        Plane::new([0.0, 0.0, -1.0], neg(mn[2])),
    ]
}

/// Walls `x0..x1 × y0..y1 × H >= 0` plus the two roof planes; `k`, the roof constants and the
/// centre are computed in `f64` and rounded once (R3).
fn gable_planes(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    eave: f32,
    ridge: f32,
    axis: GableAxis,
) -> [Plane; 7] {
    let (x0d, y0d, x1d, y1d) = (f64::from(x0), f64::from(y0), f64::from(x1), f64::from(y1));
    let (e, r) = (f64::from(eave), f64::from(ridge));
    let (c, half) = match axis {
        GableAxis::Y => ((x0d + x1d) / 2.0, (x1d - x0d) / 2.0),
        GableAxis::X => ((y0d + y1d) / 2.0, (y1d - y0d) / 2.0),
    };
    let k = (r - e) / half;
    let kf = k as f32;
    let (front, back) = match axis {
        GableAxis::Y => ([kf, 0.0, 1.0], [-kf, 0.0, 1.0]),
        GableAxis::X => ([0.0, kf, 1.0], [0.0, -kf, 1.0]),
    };
    [
        Plane::new([1.0, 0.0, 0.0], x1),
        Plane::new([-1.0, 0.0, 0.0], neg(x0)),
        Plane::new([0.0, 1.0, 0.0], y1),
        Plane::new([0.0, -1.0, 0.0], neg(y0)),
        Plane::new([0.0, 0.0, -1.0], 0.0),
        Plane::new(front, (r + k * c) as f32),
        Plane::new(back, (r - k * c) as f32),
    ]
}

/// Convex polytope `{P : n·P <= c}`; planes in order, strict updates (the first plane wins
/// ties and gives `n1`).
fn poly(o: [f32; 3], d: [f32; 3], planes: &[Plane]) -> Interval {
    let mut t0 = f32::NEG_INFINITY;
    let mut t1 = f32::INFINITY;
    let mut n1 = [0.0f32; 3];
    let mut ok = true;
    for p in planes {
        let nd = dot3(d, p.n);
        let no = dot3(o, p.n);
        if nd > 0.0 {
            let t = (p.c - no) / nd;
            if t < t1 {
                t1 = t;
                n1 = p.unit;
            }
        } else if nd < 0.0 {
            let t = (p.c - no) / nd;
            if t > t0 {
                t0 = t;
            }
        } else if no > p.c {
            // parallel (nd is ±0 or NaN) and outside the half-space
            ok = false;
        }
    }
    Interval {
        hit: ok && t0 <= t1,
        t0,
        t1,
        n1,
    }
}

/// `a t² + b t + c = 0`: `(disc >= 0, (−b − s)/(2a), (−b + s)/(2a))`, `s = sqrt(max(disc, 0))`.
#[inline]
fn quad(a: f32, b: f32, c: f32) -> (bool, f32, f32) {
    let disc = b * b - 4.0 * a * c;
    let s = np_max(disc, 0.0).sqrt();
    ((disc >= 0.0), (-b - s) / (2.0 * a), (-b + s) / (2.0 * a))
}

fn ellipsoid(o: [f32; 3], d: [f32; 3], c: [f32; 3], r: [f32; 3]) -> Interval {
    let oo = [
        (o[0] - c[0]) / r[0],
        (o[1] - c[1]) / r[1],
        (o[2] - c[2]) / r[2],
    ];
    let dd = [d[0] / r[0], d[1] / r[1], d[2] / r[2]];
    let a = dot3(dd, dd);
    let b = 2.0 * dot3(oo, dd);
    let cc = dot3(oo, oo) - 1.0;
    let (ok, t0, t1) = quad(a, b, cc);
    let p = [o[0] + t1 * d[0], o[1] + t1 * d[1], o[2] + t1 * d[2]];
    let g = [
        (p[0] - c[0]) / (r[0] * r[0]),
        (p[1] - c[1]) / (r[1] * r[1]),
        (p[2] - c[2]) / (r[2] * r[2]),
    ];
    Interval {
        hit: ok,
        t0,
        t1,
        n1: normalize_guarded(g, 1e-9),
    }
}

fn cylinder(o: [f32; 3], d: [f32; 3], c: [f32; 2], r: [f32; 2], h0: f32, h1: f32) -> Interval {
    let oo = [(o[0] - c[0]) / r[0], (o[1] - c[1]) / r[1]];
    let dd = [d[0] / r[0], d[1] / r[1]];
    // numpy `sum(1)` over two columns starts at +0 (R2); only the cross term can be all −0.
    let a = dd[0] * dd[0] + dd[1] * dd[1];
    let b = 2.0 * ((0.0 + oo[0] * dd[0]) + oo[1] * dd[1]);
    let cc = (oo[0] * oo[0] + oo[1] * oo[1]) - 1.0;
    let vert = a <= 1e-12;
    let (okq, ta, tb) = if vert {
        // a vertical line: inside the ellipse for every t, or never
        let inside = cc <= 0.0;
        let (lo, hi) = if inside {
            (f32::NEG_INFINITY, f32::INFINITY)
        } else {
            (f32::INFINITY, f32::NEG_INFINITY)
        };
        (inside, lo, hi)
    } else {
        quad(a, b, cc)
    };
    let dh = d[2];
    let (hl, hh) = if dh == 0.0 {
        if o[2] >= h0 && o[2] <= h1 {
            (f32::NEG_INFINITY, f32::INFINITY)
        } else {
            (f32::INFINITY, f32::NEG_INFINITY)
        }
    } else {
        let u0 = (h0 - o[2]) / dh;
        let u1 = (h1 - o[2]) / dh;
        (np_min(u0, u1), np_max(u0, u1))
    };
    let t0 = np_max(ta, hl);
    let t1 = np_min(tb, hh);
    let tp = if t1.is_finite() { t1 } else { 0.0 };
    let p = [o[0] + tp * d[0], o[1] + tp * d[1], o[2] + tp * d[2]];
    let n = if tb <= hh {
        [
            (p[0] - c[0]) / (r[0] * r[0]),
            (p[1] - c[1]) / (r[1] * r[1]),
            0.0,
        ]
    } else {
        [0.0, 0.0, if dh >= 0.0 { 1.0 } else { -1.0 }]
    };
    Interval {
        hit: okq && t0 <= t1,
        t0,
        t1,
        n1: normalize_guarded(n, 1e-9),
    }
}

fn capsule(o: [f32; 3], d: [f32; 3], c: [f32; 2], r: f32, h: [f32; 2]) -> Interval {
    let a = f64::from(h[1]) - f64::from(r);
    let h0 = f64::from(h[0]);
    let cyl = (a > h0).then(|| cylinder(o, d, c, [r, r], h[0], a as f32));
    let s = ellipsoid(o, d, [c[0], c[1], a as f32], [r, r, r]);
    // clip the sphere to its upper cap H >= max(a, h0)
    let lo = a.max(h0) as f32;
    let dh = d[2];
    let u = (lo - o[2]) / dh;
    let t0s = if dh > 0.0 { np_max(s.t0, u) } else { s.t0 };
    let t1s = if dh < 0.0 { np_min(s.t1, u) } else { s.t1 };
    let oks = s.hit && t0s <= t1s && !(dh == 0.0 && o[2] < lo);
    let Some(cy) = cyl else {
        return Interval {
            hit: oks,
            t0: t0s,
            t1: t1s,
            n1: s.n1,
        };
    };
    let okc = cy.hit;
    let (t0, t1) = if okc && oks {
        (np_min(cy.t0, t0s), np_max(cy.t1, t1s))
    } else if okc {
        (cy.t0, cy.t1)
    } else {
        (t0s, t1s)
    };
    let use_s = oks && (!okc || t1s >= cy.t1);
    Interval {
        hit: okc || oks,
        t0,
        t1,
        n1: if use_s { s.n1 } else { cy.n1 },
    }
}

/// The interval of the line `O + t·D` through `shape` (reference `part_interval`).
pub fn part_interval(shape: &PartShape, o: [f32; 3], d: [f32; 3]) -> Interval {
    match *shape {
        PartShape::Box { min, max } => poly(o, d, &box_planes(min.to_array(), max.to_array())),
        PartShape::Silhouette {
            plane_y,
            thickness,
            x,
            h,
            ..
        } => {
            let y0 = (f64::from(plane_y) - f64::from(thickness)) as f32;
            poly(o, d, &box_planes([x[0], y0, h[0]], [x[1], plane_y, h[1]]))
        }
        PartShape::Gable {
            min,
            max,
            eave,
            ridge,
            axis,
        } => poly(
            o,
            d,
            &gable_planes(min.x, min.y, max.x, max.y, eave, ridge, axis),
        ),
        PartShape::Ellipsoid { center, radii } => {
            ellipsoid(o, d, center.to_array(), radii.to_array())
        }
        PartShape::Cylinder { center, radii, h } => {
            cylinder(o, d, center.to_array(), radii.to_array(), h[0], h[1])
        }
        PartShape::Capsule { center, radius, h } => capsule(o, d, center.to_array(), radius, h),
    }
}

/// Coverage for `t >= 0` (reference `part_cover_t`): `Some((max(t0, 0), t1))` iff the line hits
/// and `t1 >= max(t0, 0)`.
pub fn part_cover(shape: &PartShape, o: [f32; 3], d: [f32; 3]) -> Option<(f32, f32)> {
    let iv = part_interval(shape, o, d);
    let t0c = np_max(iv.t0, 0.0);
    (iv.hit && iv.t1 >= t0c).then_some((t0c, iv.t1))
}

/// [`part_cover`] keeping `max(t0, 0)` on a miss too, as the reference's arrays do.
pub fn part_cover_raw(shape: &PartShape, o: [f32; 3], d: [f32; 3]) -> (bool, f32, f32) {
    let iv = part_interval(shape, o, d);
    let t0c = np_max(iv.t0, 0.0);
    (iv.hit && iv.t1 >= t0c, t0c, iv.t1)
}

/// Axis-aligned bounds in `f64` (reference `part_aabb`): the box of every point of the part,
/// with the bottom clamped to `H >= 0`.
pub fn part_aabb(shape: &PartShape) -> ([f64; 3], [f64; 3]) {
    let f = f64::from;
    let (mut mn, mx) = match *shape {
        PartShape::Box { min, max } => (
            [f(min.x), f(min.y), f(min.z)],
            [f(max.x), f(max.y), f(max.z)],
        ),
        PartShape::Silhouette {
            plane_y,
            thickness,
            x,
            h,
            ..
        } => (
            [f(x[0]), f(plane_y) - f(thickness), f(h[0])],
            [f(x[1]), f(plane_y), f(h[1])],
        ),
        PartShape::Gable {
            min,
            max,
            eave,
            ridge,
            ..
        } => (
            [f(min.x), f(min.y), 0.0],
            [f(max.x), f(max.y), f(ridge).max(f(eave))],
        ),
        PartShape::Cylinder { center, radii, h } => (
            [f(center.x) - f(radii.x), f(center.y) - f(radii.y), f(h[0])],
            [f(center.x) + f(radii.x), f(center.y) + f(radii.y), f(h[1])],
        ),
        PartShape::Ellipsoid { center, radii } => (
            [
                f(center.x) - f(radii.x),
                f(center.y) - f(radii.y),
                f(center.z) - f(radii.z),
            ],
            [
                f(center.x) + f(radii.x),
                f(center.y) + f(radii.y),
                f(center.z) + f(radii.z),
            ],
        ),
        PartShape::Capsule { center, radius, h } => (
            [f(center.x) - f(radius), f(center.y) - f(radius), f(h[0])],
            [f(center.x) + f(radius), f(center.y) + f(radius), f(h[1])],
        ),
    };
    mn[2] = mn[2].max(0.0);
    (mn, mx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Vec2, Vec3};

    const DOWN: [f32; 3] = [0.0, 0.0, 1.0];

    #[test]
    fn all_negative_zero_cross_terms_sum_like_numpy() {
        // Miss rays whose cross term o·d is a row of −0 products: numpy sums it to +0, so the
        // reference (`lighting_proxies.part_interval`, numpy 2.5.3) returns t0 = −0, t1 = +0.
        let e = PartShape::Ellipsoid {
            center: Vec3::new(0.0, 0.0, 10.0),
            radii: Vec3::new(4.0, 4.0, 2.0),
        };
        let iv = part_interval(&e, [-4.0, 0.0, 9.0], [0.0, -1.0, 0.0]);
        assert!(!iv.hit);
        assert_eq!((iv.t0.to_bits(), iv.t1.to_bits()), (0x8000_0000, 0));
        let c = PartShape::Cylinder {
            center: Vec2::ZERO,
            radii: Vec2::new(4.0, 4.0),
            h: [2.0, 6.0],
        };
        let iv = part_interval(&c, [-8.0, 0.0, 4.0], [0.0, -1.0, 0.0]);
        assert!(!iv.hit);
        assert_eq!((iv.t0.to_bits(), iv.t1.to_bits()), (0x8000_0000, 0));
    }

    #[test]
    fn part_intervals_closed_forms() {
        let b = PartShape::Box {
            min: Vec3::new(-2.0, -3.0, 0.0),
            max: Vec3::new(2.0, 0.0, 5.0),
        };
        let iv = part_interval(&b, [0.0, -1.0, 0.0], DOWN);
        assert!(iv.hit);
        assert_eq!((iv.t0, iv.t1, iv.n1), (0.0, 5.0, [0.0, 0.0, 1.0]));
        assert!(!part_interval(&b, [3.0, -1.0, 0.0], DOWN).hit);

        let e = PartShape::Ellipsoid {
            center: Vec3::new(0.0, 0.0, 10.0),
            radii: Vec3::new(4.0, 4.0, 2.0),
        };
        let iv = part_interval(&e, [0.0, 0.0, 0.0], DOWN);
        assert!(iv.hit);
        assert_eq!((iv.t0, iv.t1), (8.0, 12.0));
        assert_eq!(iv.n1, [0.0, 0.0, 1.0]);

        let c = PartShape::Cylinder {
            center: Vec2::new(0.0, 0.0),
            radii: Vec2::new(4.0, 4.0),
            h: [2.0, 6.0],
        };
        let iv = part_interval(&c, [0.0, 0.0, 0.0], DOWN);
        assert!(iv.hit);
        assert_eq!((iv.t0, iv.t1, iv.n1), (2.0, 6.0, [0.0, 0.0, 1.0]));
        let iv = part_interval(&c, [-10.0, 0.0, 4.0], [1.0, 0.0, 0.0]);
        assert!(iv.hit);
        assert_eq!((iv.t0, iv.t1, iv.n1), (6.0, 14.0, [1.0, 0.0, 0.0]));

        let g = PartShape::Gable {
            min: Vec2::new(-10.0, -4.0),
            max: Vec2::new(10.0, 0.0),
            eave: 6.0,
            ridge: 16.0,
            axis: GableAxis::Y,
        };
        let iv = part_interval(&g, [0.0, -1.0, 0.0], DOWN);
        assert!(iv.hit && iv.t1 == 16.0);
        let iv = part_interval(&g, [5.0, -1.0, 0.0], DOWN);
        assert!(iv.hit && iv.t1 == 11.0);
    }

    #[test]
    fn capsule_top_reaches_h1_and_low_capsule_is_sphere_only() {
        let tall = PartShape::Capsule {
            center: Vec2::ZERO,
            radius: 4.0,
            h: [0.0, 20.0],
        };
        let iv = part_interval(&tall, [0.0, 0.0, 0.0], DOWN);
        assert!(iv.hit);
        assert_eq!((iv.t0, iv.t1), (0.0, 20.0));
        let low = PartShape::Capsule {
            center: Vec2::ZERO,
            radius: 4.0,
            h: [10.0, 13.0],
        };
        // a = 13 - 4 <= h0: sphere only (centre 9), clipped to H >= 10
        let iv = part_interval(&low, [0.0, 0.0, 0.0], DOWN);
        assert!(iv.hit);
        assert_eq!((iv.t0, iv.t1), (10.0, 13.0));
        assert!(!part_interval(&low, [0.0, 0.0, 9.0], [1.0, 0.0, 0.0]).hit);
    }

    #[test]
    fn part_cover_requires_t1_ge_max_t0_0() {
        let b = PartShape::Box {
            min: Vec3::new(-1.0, -1.0, 0.0),
            max: Vec3::new(1.0, 1.0, 1.0),
        };
        assert_eq!(part_cover(&b, [0.0, 0.0, 0.0], DOWN), Some((0.0, 1.0)));
        assert_eq!(part_cover(&b, [0.0, 0.0, 5.0], DOWN), None);
        assert_eq!(part_cover(&b, [0.0, 0.0, -5.0], DOWN), Some((5.0, 6.0)));
    }

    #[test]
    fn part_aabb_clamps_ground() {
        let e = PartShape::Ellipsoid {
            center: Vec3::new(0.0, -4.0, 3.0),
            radii: Vec3::new(2.0, 1.0, 5.0),
        };
        assert_eq!(part_aabb(&e), ([-2.0, -5.0, 0.0], [2.0, -3.0, 8.0]));
    }
}
