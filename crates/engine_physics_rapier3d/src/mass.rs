//! Deterministic convex hulls and mass properties, so no solver math that differs between
//! targets decides a body's shape or inertia. Only `+ - * /` and `sqrt` in a fixed order, in
//! f64, rounded to f32 once at the end: the same bits on native, WASI and browsers.
//!
//! rapier3d 0.36.1's own paths go through glamx 0.3.1's analytic eigen solver, which calls
//! the platform `acos`/`cos` and so differs between glibc and wasm (docs/destruction.md).
use crate::{MAX_PARTS, Part3, Refusal, Shape3};

/// A convex hull: the points used, and outward-facing (counter-clockwise) triangles.
#[derive(Debug, Clone, PartialEq)]
pub struct Hull {
    pub points: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// A body's mass properties, in its frame: total mass, centre of mass, principal moments
/// and the rotation `[x, y, z, w]` from the principal axes to the body frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassProps {
    pub mass_kg: f32,
    pub com: [f32; 3],
    pub principal: [f32; 3],
    pub frame: [f32; 4],
}

type V = [f64; 3];
type M = [[f64; 3]; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn wide(p: [f32; 3]) -> V {
    p.map(f64::from)
}
#[allow(
    clippy::cast_possible_truncation,
    reason = "rounding f64 results to the solver's f32 once, at the end"
)]
fn narrow<const N: usize>(v: [f64; N]) -> [f32; N] {
    v.map(|x| x as f32)
}

/// The convex hull of `points`, built incrementally from the first tetrahedron in input
/// order. Points on or inside the hull, within a millionth of its size, are dropped. Refused
/// (`physics3d.bad_shape`, `physics3d.flat_hull`) unless `points` are 4 to
/// [`crate::MAX_HULL_POINTS`] finite points within [`crate::MAX_EXTENT_M`] spanning a volume;
/// `path` names them in the refusal.
pub fn hull(points: &[[f32; 3]], path: &str) -> Result<Hull, Refusal> {
    Shape3::Hull {
        points: points.to_vec(),
    }
    .validate(path)?;
    build_hull(points).ok_or_else(|| {
        Refusal::new(
            "physics3d.flat_hull",
            format!("{path}.points"),
            "points spanning a volume",
            "points in one plane or line",
            "Give the fragment some thickness.",
        )
    })
}

fn build_hull(points: &[[f32; 3]]) -> Option<Hull> {
    let p: Vec<V> = points.iter().map(|q| wide(*q)).collect();
    let first = *p.first()?;
    let farthest = |score: &dyn Fn(V) -> f64| {
        let mut best = (0.0f64, 0usize);
        for (i, q) in p.iter().enumerate() {
            let s = score(*q);
            if s > best.0 {
                best = (s, i);
            }
        }
        best
    };
    let (d2, b) = farthest(&|q| dot(sub(q, first), sub(q, first)));
    let size = d2.sqrt();
    if size <= 0.0 {
        return None;
    }
    let eps = size * 1.0e-6;
    let ab = sub(p[b], first);
    let (a2, c) = farthest(&|q| {
        let n = cross(ab, sub(q, first));
        dot(n, n)
    });
    if a2.sqrt() <= size * eps {
        return None;
    }
    let n = cross(ab, sub(p[c], first));
    let (h, d) = farthest(&|q| dot(n, sub(q, first)).abs());
    if h / dot(n, n).sqrt() <= eps {
        return None;
    }
    let a = 0usize;
    // Orient the first tetrahedron so every face looks away from the fourth point.
    let mut faces: Vec<[usize; 3]> = if dot(n, sub(p[d], first)) > 0.0 {
        vec![[a, c, b], [a, b, d], [b, c, d], [c, a, d]]
    } else {
        vec![[a, b, c], [a, d, b], [b, d, c], [c, d, a]]
    };
    let normal = |f: &[usize; 3]| cross(sub(p[f[1]], p[f[0]]), sub(p[f[2]], p[f[0]]));
    for (i, q) in p.iter().enumerate() {
        if [a, b, c, d].contains(&i) {
            continue;
        }
        let visible: Vec<bool> = faces
            .iter()
            .map(|f| {
                let nf = normal(f);
                dot(nf, sub(*q, p[f[0]])) > eps * dot(nf, nf).sqrt()
            })
            .collect();
        if !visible.iter().any(|v| *v) {
            continue;
        }
        // Horizon: edges of visible faces whose twin belongs to a face that is not visible.
        let mut horizon = Vec::new();
        for (f, _) in faces.iter().zip(&visible).filter(|(_, v)| **v) {
            for k in 0..3 {
                let (u, w) = (f[k], f[(k + 1) % 3]);
                let twin_visible = faces
                    .iter()
                    .zip(&visible)
                    .any(|(g, v)| *v && (0..3).any(|m| g[m] == w && g[(m + 1) % 3] == u));
                if !twin_visible {
                    horizon.push([u, w, i]);
                }
            }
        }
        let mut kept: Vec<[usize; 3]> = faces
            .iter()
            .zip(&visible)
            .filter(|(_, v)| !**v)
            .map(|(f, _)| *f)
            .collect();
        kept.extend(horizon);
        faces = kept;
    }
    // Keep only the points the hull uses, in input order.
    let mut used: Vec<usize> = faces.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    let index = |i: usize| u32::try_from(used.binary_search(&i).ok()?).ok();
    let triangles = faces
        .iter()
        .map(|f| Some([index(f[0])?, index(f[1])?, index(f[2])?]))
        .collect::<Option<Vec<_>>>()?;
    Some(Hull {
        points: used.iter().map(|i| points[*i]).collect(),
        triangles,
    })
}

/// Volume, centroid and second moment `∫ r rᵀ dV` about the origin, of a closed hull.
fn hull_moments(h: &Hull) -> (f64, V, M) {
    let pts: Vec<V> = h.points.iter().map(|q| wide(*q)).collect();
    // Tetrahedra from a point inside, the vertex mean, keep every volume positive.
    let mut r0 = [0.0; 3];
    for q in &pts {
        r0 = add(r0, *q);
    }
    // At most 64 points.
    let count = f64::from(u32::try_from(pts.len()).unwrap_or(u32::MAX));
    r0 = scale(r0, 1.0 / count);
    let (mut vol, mut first, mut second) = (0.0, [0.0; 3], [[0.0; 3]; 3]);
    for t in &h.triangles {
        let [w1, w2, w3] = t.map(|i| {
            usize::try_from(i)
                .ok()
                .and_then(|i| pts.get(i))
                .map_or([0.0; 3], |q| sub(*q, r0))
        });
        let v = dot(w1, cross(w2, w3)) / 6.0;
        vol += v;
        let s = add(add(w1, w2), w3);
        first = add(first, scale(s, v / 4.0));
        // ∫ r rᵀ over a tetrahedron with a vertex at the origin: V/20 (Σ wᵢwᵢᵀ + s sᵀ).
        for (r, row) in second.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                *cell += v / 20.0 * (w1[r] * w1[c] + w2[r] * w2[c] + w3[r] * w3[c] + s[r] * s[c]);
            }
        }
    }
    // Moments about r0, then move the second moment to the origin.
    let centroid_rel = scale(first, 1.0 / vol);
    let centroid = add(r0, centroid_rel);
    let mut about_origin = second;
    for (r, row) in about_origin.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            *cell += first[r] * r0[c] + r0[r] * first[c] + vol * r0[r] * r0[c];
        }
    }
    (vol, centroid, about_origin)
}

/// Inertia tensor about `com` from a mass's second moment about the origin.
fn inertia_about(mass: f64, second: M, com: V) -> M {
    let mut c = second;
    for (r, row) in c.iter_mut().enumerate() {
        for (k, cell) in row.iter_mut().enumerate() {
            *cell -= mass * com[r] * com[k];
        }
    }
    let trace = c[0][0] + c[1][1] + c[2][2];
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (k, cell) in row.iter_mut().enumerate() {
            *cell = if r == k { trace } else { 0.0 } - c[r][k];
        }
    }
    out
}

/// A part's mass, centre and second moment about the body origin.
fn part_moments(part: &Part3, hull: Option<&Hull>) -> (f64, V, M) {
    let m = f64::from(part.mass_kg);
    let off = wide(part.offset);
    let (com, second_local) = match (&part.shape, hull) {
        (Shape3::Box { half }, _) => {
            let h = wide(*half);
            // ∫ r rᵀ dm for a solid box is diag(m h² / 3).
            let mut s = [[0.0; 3]; 3];
            for i in 0..3 {
                s[i][i] = m * h[i] * h[i] / 3.0;
            }
            ([0.0; 3], s)
        }
        (Shape3::Hull { .. }, Some(h)) => {
            let (vol, centroid, second) = hull_moments(h);
            let rho = m / vol;
            (centroid, second.map(|row| row.map(|x| x * rho)))
        }
        (Shape3::Hull { .. }, None) => ([0.0; 3], [[0.0; 3]; 3]),
    };
    // Shift the second moment by the part offset: ∫ (r + o)(r + o)ᵀ dm.
    let mut second = second_local;
    let mc = scale(com, m);
    for (r, row) in second.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            *cell += mc[r] * off[c] + off[r] * mc[c] + m * off[r] * off[c];
        }
    }
    (m, add(com, off), second)
}

/// Eigen-decompose a symmetric 3×3 matrix by cyclic Jacobi rotations: eigenvalues and the
/// eigenvectors as columns, a proper rotation.
fn jacobi(mut a: M) -> (V, M) {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let norm = a.iter().flatten().map(|x| x * x).sum::<f64>().sqrt();
    for _ in 0..32 {
        let off = a[0][1] * a[0][1] + a[0][2] * a[0][2] + a[1][2] * a[1][2];
        if off.sqrt() <= norm * 1.0e-15 {
            break;
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q] == 0.0 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            // a ← Jᵀ a J, v ← v J, J the rotation in the (p, q) plane.
            for row in &mut a {
                let (akp, akq) = (row[p], row[q]);
                row[p] = c * akp - s * akq;
                row[q] = s * akp + c * akq;
            }
            let (rp, rq) = (a[p], a[q]);
            for k in 0..3 {
                a[p][k] = c * rp[k] - s * rq[k];
                a[q][k] = s * rp[k] + c * rq[k];
            }
            for row in &mut v {
                let (vp, vq) = (row[p], row[q]);
                row[p] = c * vp - s * vq;
                row[q] = s * vp + c * vq;
            }
        }
    }
    ([a[0][0].max(0.0), a[1][1].max(0.0), a[2][2].max(0.0)], v)
}

/// A rotation matrix (columns are the rotated axes) as a unit quaternion `[x, y, z, w]`.
fn quaternion(m: M) -> [f64; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
            0.25 * s,
        ]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [
            0.25 * s,
            (m[0][1] + m[1][0]) / s,
            (m[0][2] + m[2][0]) / s,
            (m[2][1] - m[1][2]) / s,
        ]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [
            (m[0][1] + m[1][0]) / s,
            0.25 * s,
            (m[1][2] + m[2][1]) / s,
            (m[0][2] - m[2][0]) / s,
        ]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [
            (m[0][2] + m[2][0]) / s,
            (m[1][2] + m[2][1]) / s,
            0.25 * s,
            (m[1][0] - m[0][1]) / s,
        ]
    };
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    q.map(|x| x / n)
}

/// A body's mass properties from its parts: `hulls[i]` is part `i`'s hull from [`hull`] for a
/// hull part and `None` for a box. Refused, never clamped, if a part is out of limits, the
/// hulls do not match the parts, or the result is not finite.
pub fn mass_props(parts: &[Part3], hulls: &[Option<Hull>]) -> Result<MassProps, Refusal> {
    let count = u32::try_from(parts.len()).unwrap_or(u32::MAX);
    if count == 0 || count > MAX_PARTS || parts.len() != hulls.len() {
        return Err(Refusal::new(
            "physics3d.bad_parts",
            "parts",
            format!("1 to {MAX_PARTS} parts, each with its hull or None"),
            format!("{} parts, {} hulls", parts.len(), hulls.len()),
            "Pass one hull() result per hull part and None per box.",
        ));
    }
    for (i, (part, h)) in parts.iter().zip(hulls).enumerate() {
        let path = format!("parts[{i}]");
        if !part.mass_kg.is_finite() || part.mass_kg <= 0.0 {
            return Err(Refusal::new(
                "physics3d.bad_part",
                format!("{path}.mass_kg"),
                "a positive finite mass",
                part.mass_kg.to_string(),
                "Use the piece's mass from its material and volume.",
            ));
        }
        if !part
            .offset
            .iter()
            .all(|x| x.is_finite() && x.abs() <= crate::MAX_EXTENT_M)
        {
            return Err(Refusal::new(
                "physics3d.bad_part",
                format!("{path}.offset"),
                format!("finite metres within {}", crate::MAX_EXTENT_M),
                format!("{:?}", part.offset),
                "Keep part offsets near the body origin.",
            ));
        }
        part.shape.validate(&format!("{path}.shape"))?;
        if matches!(part.shape, Shape3::Hull { .. }) != h.is_some() {
            return Err(Refusal::new(
                "physics3d.bad_parts",
                format!("{path}.shape"),
                "a hull for each hull part and None for each box",
                if h.is_some() {
                    "a hull for a box"
                } else {
                    "no hull for a hull part"
                },
                "Pass one hull() result per hull part and None per box.",
            ));
        }
    }
    let mut mass = 0.0;
    let mut moment = [0.0; 3];
    let mut second = [[0.0; 3]; 3];
    for (i, part) in parts.iter().enumerate() {
        let (m, com, s) = part_moments(part, hulls.get(i).and_then(Option::as_ref));
        mass += m;
        moment = add(moment, scale(com, m));
        for r in 0..3 {
            for c in 0..3 {
                second[r][c] += s[r][c];
            }
        }
    }
    let com = scale(moment, 1.0 / mass);
    let (principal, mut axes) = jacobi(inertia_about(mass, second, com));
    // A right-handed frame.
    let det = dot(
        [axes[0][0], axes[1][0], axes[2][0]],
        cross(
            [axes[0][1], axes[1][1], axes[2][1]],
            [axes[0][2], axes[1][2], axes[2][2]],
        ),
    );
    if det < 0.0 {
        for row in &mut axes {
            row[2] = -row[2];
        }
    }
    let props = MassProps {
        mass_kg: narrow([mass])[0],
        com: narrow(com),
        principal: narrow(principal),
        frame: narrow(quaternion(axes)),
    };
    let finite = props.mass_kg.is_finite()
        && props
            .com
            .iter()
            .chain(&props.principal)
            .chain(&props.frame)
            .all(|x| x.is_finite());
    if !finite {
        return Err(Refusal::new(
            "physics3d.bad_mass",
            "parts",
            "finite mass properties",
            format!("{props:?}"),
            "Check that masses and sizes are within the limits; very thin hulls lose precision.",
        ));
    }
    Ok(props)
}
