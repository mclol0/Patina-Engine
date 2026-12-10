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
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Box { half: [f32; 2] },
    Circle { radius: f32 },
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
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
        let c = self.collider;
        let m = c.material;
        let shape_ok = match c.shape {
            Shape::Box { half } => half.into_iter().all(dimension),
            Shape::Circle { radius } => dimension(radius),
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
