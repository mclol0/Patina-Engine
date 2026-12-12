//! Optional 2D rigid bodies. Public units are logical pixels, seconds, kilograms and radians.
//! The solver works in metres and owns only dynamic bodies. Character2d remains authoritative.
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyKind {
    Fixed,
    Kinematic,
    #[default]
    Dynamic,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Box {
        half: [f32; 2],
    },
    Circle {
        radius: f32,
    },
    /// A convex polygon, in pixels local to the body (before `offset`). Either winding is
    /// accepted; see [`check_polygon`] for what is refused.
    Polygon {
        points: Vec<[f32; 2]>,
    },
}

/// Most corners a polygon collider may have.
pub const MAX_POLYGON_POINTS: u32 = 16;
/// Smallest turn at any corner, as the sine of the angle. The solver merges nearly straight
/// corners on its own, so they are refused here instead of silently dropped.
pub const MIN_POLYGON_TURN: f32 = 0.035;
/// Smallest polygon area, in square pixels.
pub const MIN_POLYGON_AREA: f32 = 0.01;

/// Twice the signed area: positive when the points run counter-clockwise with `y` up.
fn twice_area(points: &[[f32; 2]]) -> f32 {
    let n = points.len();
    (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

/// Check that `points` is a convex polygon the solver keeps exactly as authored: 3 to
/// [`MAX_POLYGON_POINTS`] finite corners within 8192 px, no repeated or nearly straight corner
/// (a turn of at least [`MIN_POLYGON_TURN`]), simple and convex (every corner strictly inside
/// every edge, which also refuses stars), and at least [`MIN_POLYGON_AREA`].
pub fn check_polygon(points: &[[f32; 2]]) -> Result<(), String> {
    let n = points.len();
    if u32::try_from(n).map_or(true, |n| !(3..=MAX_POLYGON_POINTS).contains(&n)) {
        return Err(format!(
            "a polygon needs 3 to {MAX_POLYGON_POINTS} points, got {n}"
        ));
    }
    if let Some(i) = points
        .iter()
        .position(|p| !p.iter().all(|x| x.is_finite() && x.abs() <= 8192.))
    {
        return Err(format!(
            "polygon point {i} must be finite and within 8192 px"
        ));
    }
    let area = twice_area(points) * 0.5;
    if area.abs() < MIN_POLYGON_AREA {
        return Err(format!(
            "polygon area must be at least {MIN_POLYGON_AREA} px², got {}",
            area.abs()
        ));
    }
    let sign = area.signum();
    let edge = |i: usize| {
        let (a, b) = (points[i], points[(i + 1) % n]);
        [b[0] - a[0], b[1] - a[1]]
    };
    for i in 0..n {
        let (e1, e2) = (edge(i), edge((i + 1) % n));
        let (l1, l2) = (e1[0].hypot(e1[1]), e2[0].hypot(e2[1]));
        if l1 < 0.01 {
            return Err(format!("polygon points {i} and {} coincide", (i + 1) % n));
        }
        let turn = sign * (e1[0] * e2[1] - e1[1] * e2[0]) / (l1 * l2);
        if turn < MIN_POLYGON_TURN {
            return Err(format!(
                "polygon corner {} is straight or bends the wrong way: list the corners of a convex outline in order, without points along an edge",
                (i + 1) % n
            ));
        }
        for (j, p) in points.iter().enumerate() {
            if j == i || j == (i + 1) % n {
                continue;
            }
            let a = points[i];
            let side = sign * (e1[0] * (p[1] - a[1]) - e1[1] * (p[0] - a[0]));
            if side <= 0. {
                return Err(format!(
                    "polygon is not convex: point {j} is outside edge {i}-{}",
                    (i + 1) % n
                ));
            }
        }
    }
    Ok(())
}
impl Default for Shape {
    fn default() -> Self {
        Self::Box { half: [8., 8.] }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Material {
    pub friction: f32,
    pub restitution: f32,
    pub density: f32,
}
impl Default for Material {
    fn default() -> Self {
        Self {
            friction: 0.6,
            restitution: 0.,
            density: 1.,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CollisionLayers {
    pub membership: u32,
    pub mask: u32,
}
impl Default for CollisionLayers {
    fn default() -> Self {
        Self {
            membership: 1,
            mask: u32::MAX,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Collider2d {
    pub shape: Shape,
    pub offset: [f32; 2],
    pub sensor: bool,
    pub material: Material,
    pub layers: CollisionLayers,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RigidBody2d {
    pub id: String,
    pub kind: BodyKind,
    pub collider: Collider2d,
    pub velocity: [f32; 2],
    pub lock_rotation: bool,
    pub continuous: bool,
}
impl Default for RigidBody2d {
    fn default() -> Self {
        Self {
            id: "body".into(),
            kind: BodyKind::Dynamic,
            collider: Collider2d::default(),
            velocity: [0.; 2],
            lock_rotation: false,
            continuous: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Joint2d {
    pub id: String,
    pub first: String,
    pub second: String,
    pub anchor_first: [f32; 2],
    pub anchor_second: [f32; 2],
}
pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"_-.".contains(&v))
}
fn finite(v: [f32; 2]) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= 1_000_000.)
}
fn dimension(x: f32) -> bool {
    x.is_finite() && (0.01..=8192.).contains(&x)
}
impl RigidBody2d {
    pub fn validate(&self) -> Result<(), String> {
        if !valid_id(&self.id) {
            return Err("invalid dynamic body ID".into());
        }
        let c = &self.collider;
        let m = c.material;
        let shape_ok = match &c.shape {
            Shape::Box { half } => half.iter().copied().all(dimension),
            Shape::Circle { radius } => dimension(*radius),
            Shape::Polygon { points } => {
                check_polygon(points).map_err(|e| format!("invalid shape for {}: {e}", self.id))?;
                true
            }
        };
        if !shape_ok || !finite(self.velocity) || !finite(c.offset) {
            return Err(format!("invalid shape, offset or velocity for {}", self.id));
        }
        if !(0.0..=8.).contains(&m.friction)
            || !(0.0..=1.).contains(&m.restitution)
            || !(0.001..=10_000.).contains(&m.density)
        {
            return Err(format!("invalid physics material on {}", self.id));
        }
        Ok(())
    }
}
impl Joint2d {
    pub fn validate(&self) -> Result<(), String> {
        if ![&self.id, &self.first, &self.second]
            .into_iter()
            .all(|s| valid_id(s))
            || self.first == self.second
            || !finite(self.anchor_first)
            || !finite(self.anchor_second)
        {
            return Err("invalid joint IDs or local anchors".into());
        }
        Ok(())
    }
}

#[cfg(feature = "solver")]
mod simulation;
#[cfg(feature = "solver")]
pub use simulation::{BodyState, DynamicsWorld, Pair2d, RayHit2d, Settings};

#[cfg(feature = "solver")]
mod plugin;
#[cfg(feature = "solver")]
pub use plugin::{DynamicContact, DynamicsIssues, DynamicsPlugin, step_dynamics};
