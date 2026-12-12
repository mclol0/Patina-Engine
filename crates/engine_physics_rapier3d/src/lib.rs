//! Optional 3D rigid bodies for destruction pieces that have come loose, behind a
//! Patina-owned boundary: callers see these types, string IDs and metres only, never solver
//! handles. The support graph stays in `engine_destruction`; this crate only moves what fell.
//!
//! The data types and their validation are always available. The solver (rapier3d 0.36.1,
//! pinned, enhanced determinism) is behind the `solver` feature, which nothing in the default
//! engine graph enables.
pub mod mass;
#[cfg(feature = "solver")]
mod world;
#[cfg(feature = "solver")]
pub use world::Bodies3d;

/// Most bodies one world holds.
pub const MAX_BODIES: u32 = 4096;
/// Most parts in one body.
pub const MAX_PARTS: u32 = 64;
/// Most points in one convex hull.
pub const MAX_HULL_POINTS: u32 = 64;
/// Largest half-extent, offset or position, metres: a policy cap, not float range.
pub const MAX_EXTENT_M: f32 = 100_000.0;

/// A refused request: stable code, path, expected vs. got, and a fix hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub path: String,
    pub expected: String,
    pub got: String,
    pub hint: String,
}

impl Refusal {
    #[must_use]
    pub fn new(
        code: &'static str,
        path: impl Into<String>,
        expected: impl Into<String>,
        got: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code,
            path: path.into(),
            expected: expected.into(),
            got: got.into(),
            hint: hint.into(),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} at {}: expected {}, got {} ({})",
            self.code, self.path, self.expected, self.got, self.hint
        )
    }
}

impl std::error::Error for Refusal {}

/// A collider shape, metres, in its part's frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape3 {
    Box {
        half: [f32; 3],
    },
    /// The convex hull of these points: 4 to [`MAX_HULL_POINTS`], not all in one plane.
    Hull {
        points: Vec<[f32; 3]>,
    },
}

/// One solid part of a body: a shape at an offset from the body origin, with its own mass.
#[derive(Debug, Clone, PartialEq)]
pub struct Part3 {
    pub shape: Shape3,
    pub offset: [f32; 3],
    pub mass_kg: f32,
}

/// A body to spawn: a loose section is dynamic; a standing piece is fixed.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece3 {
    pub id: String,
    pub parts: Vec<Part3>,
    pub fixed: bool,
    pub friction: f32,
}

/// Where a body is: position, metres, and rotation as a unit quaternion `[x, y, z, w]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose3 {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

impl Pose3 {
    #[must_use]
    pub fn at(position: [f32; 3]) -> Self {
        Self {
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

/// A body as the solver has it now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyState3 {
    pub pose: Pose3,
    /// Metres per second.
    pub velocity: [f32; 3],
    /// Radians per second, about each axis.
    pub angular_velocity: [f32; 3],
    pub sleeping: bool,
}

/// Fixed-step settings: gravity in metres per second squared, ticks per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings3 {
    pub gravity: [f32; 3],
    pub fixed_hz: u16,
}

impl Default for Settings3 {
    fn default() -> Self {
        Self {
            gravity: [0.0, -9.81, 0.0],
            fixed_hz: 60,
        }
    }
}

/// Two bodies touching, IDs in order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pair3 {
    pub first: String,
    pub second: String,
}

fn finite<const N: usize>(v: [f32; N]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn within<const N: usize>(v: [f32; N]) -> bool {
    finite(v) && v.iter().all(|x| x.abs() <= MAX_EXTENT_M)
}

/// Whether `id` is a usable body ID: 1 to 128 ASCII letters, digits, `-`, `_` or `.`.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

impl Settings3 {
    /// Check the settings.
    pub fn validate(&self) -> Result<(), Refusal> {
        if !finite(self.gravity) {
            return Err(Refusal::new(
                "physics3d.bad_settings",
                "settings.gravity",
                "finite metres per second squared",
                format!("{:?}", self.gravity),
                "Use a finite gravity vector such as [0, -9.81, 0].",
            ));
        }
        if !(1..=1000).contains(&self.fixed_hz) {
            return Err(Refusal::new(
                "physics3d.bad_settings",
                "settings.fixed_hz",
                "1 to 1000 ticks per second",
                self.fixed_hz.to_string(),
                "Use the game's fixed tick rate, usually 60.",
            ));
        }
        Ok(())
    }
}

impl Pose3 {
    /// Check a pose: finite, within [`MAX_EXTENT_M`], and a unit quaternion.
    pub fn validate(&self, path: &str) -> Result<(), Refusal> {
        let [x, y, z, w] = self.rotation;
        let norm = (x * x + y * y + z * z + w * w).sqrt();
        if !within(self.position) || !finite(self.rotation) || (norm - 1.0).abs() > 1.0e-3 {
            return Err(Refusal::new(
                "physics3d.bad_pose",
                path,
                format!("a position within {MAX_EXTENT_M} m and a unit quaternion [x, y, z, w]"),
                format!("{:?} {:?}", self.position, self.rotation),
                "Normalize the rotation and keep positions finite.",
            ));
        }
        Ok(())
    }
}

impl Piece3 {
    /// Check the body before anything is spawned.
    pub fn validate(&self) -> Result<(), Refusal> {
        let path = format!("bodies[{}]", self.id);
        if !valid_id(&self.id) {
            return Err(Refusal::new(
                "physics3d.bad_id",
                "bodies[].id",
                "1 to 128 ASCII letters, digits, '-', '_' or '.'",
                format!("{:?}", self.id),
                "Name bodies like destruct-7-c12.",
            ));
        }
        let parts = u32::try_from(self.parts.len()).unwrap_or(u32::MAX);
        if parts == 0 || parts > MAX_PARTS {
            return Err(Refusal::new(
                "physics3d.bad_parts",
                format!("{path}.parts"),
                format!("1 to {MAX_PARTS} parts"),
                parts.to_string(),
                "Split very large sections into several bodies.",
            ));
        }
        if !self.friction.is_finite() || !(0.0..=10.0).contains(&self.friction) {
            return Err(Refusal::new(
                "physics3d.bad_friction",
                format!("{path}.friction"),
                "0 to 10",
                self.friction.to_string(),
                "Use the material's friction, usually 0.4 to 1.",
            ));
        }
        for (i, part) in self.parts.iter().enumerate() {
            let path = format!("{path}.parts[{i}]");
            if !within(part.offset) {
                return Err(Refusal::new(
                    "physics3d.bad_part",
                    format!("{path}.offset"),
                    format!("finite metres within {MAX_EXTENT_M}"),
                    format!("{:?}", part.offset),
                    "Keep part offsets near the body origin.",
                ));
            }
            if !part.mass_kg.is_finite() || part.mass_kg <= 0.0 {
                return Err(Refusal::new(
                    "physics3d.bad_part",
                    format!("{path}.mass_kg"),
                    "a positive finite mass",
                    part.mass_kg.to_string(),
                    "Use the piece's mass from its material and volume.",
                ));
            }
            part.shape.validate(&format!("{path}.shape"))?;
        }
        Ok(())
    }
}

impl Shape3 {
    /// Check the shape's numbers; the solver checks a hull is not flat when it builds it.
    pub fn validate(&self, path: &str) -> Result<(), Refusal> {
        match self {
            Shape3::Box { half } => {
                if !within(*half) || half.iter().any(|h| *h <= 0.0) {
                    return Err(Refusal::new(
                        "physics3d.bad_shape",
                        format!("{path}.half"),
                        format!("positive half-extents within {MAX_EXTENT_M} m"),
                        format!("{half:?}"),
                        "Use the piece's half size in metres.",
                    ));
                }
            }
            Shape3::Hull { points } => {
                let n = u32::try_from(points.len()).unwrap_or(u32::MAX);
                if !(4..=MAX_HULL_POINTS).contains(&n) || !points.iter().all(|p| within(*p)) {
                    return Err(Refusal::new(
                        "physics3d.bad_shape",
                        format!("{path}.points"),
                        format!("4 to {MAX_HULL_POINTS} finite points within {MAX_EXTENT_M} m"),
                        format!("{n} points"),
                        "Simplify the fragment's hull.",
                    ));
                }
                if !spans_volume(points) {
                    return Err(Refusal::new(
                        "physics3d.flat_hull",
                        format!("{path}.points"),
                        "points spanning a volume",
                        "points in one plane or line",
                        "Give the fragment some thickness.",
                    ));
                }
            }
        }
        Ok(())
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Whether `points` span a volume thicker than a thousandth of their size: the farthest
/// point from the first, then from that line, then from that plane.
fn spans_volume(points: &[[f32; 3]]) -> bool {
    let Some(&a) = points.first() else {
        return false;
    };
    let farthest = |score: &dyn Fn([f32; 3]) -> f32| {
        points
            .iter()
            .map(|p| (score(*p), *p))
            .fold((0.0f32, a), |best, c| if c.0 > best.0 { c } else { best })
    };
    let (d2, b) = farthest(&|p| dot(sub(p, a), sub(p, a)));
    let size = d2.sqrt();
    if size <= 0.0 {
        return false;
    }
    let ab = sub(b, a);
    let (area2, c) = farthest(&|p| {
        let n = cross(ab, sub(p, a));
        dot(n, n)
    });
    // |ab x ac| is twice the triangle's area: at least size * size / 1000 wide.
    if area2.sqrt() <= size * size * 1.0e-3 {
        return false;
    }
    let n = cross(ab, sub(c, a));
    let len = dot(n, n).sqrt();
    let (height, _) = farthest(&|p| (dot(n, sub(p, a)) / len).abs());
    height > size * 1.0e-3
}

/// FNV-1a over bytes, for digests that are identical on every target.
#[must_use]
pub fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// The FNV-1a offset basis.
pub const FNV_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
