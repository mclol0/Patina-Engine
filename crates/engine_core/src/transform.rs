//! 3D-ready spatial transforms used by both Phase 1 (2D / 2.5D) and Phase 2 (3D).

use glam::{Mat4, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Local spatial transform with 3D `position` (`x, y, z`), `rotation`, and `scale`.
///
/// Storing a full 3D transform from day one guarantees Phase 2 3D meshes, cameras,
/// and 2D-in-3D dioramas slot in without breaking any 2D component or system API.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Local translation (`x, y` for 2D pixel space; `z` for depth / 3D world space).
    pub position: Vec3,
    /// Local orientation quaternion (use `from_rotation_z` for 2D radians).
    pub rotation: Quat,
    /// Local non-uniform scale (`1, 1, 1` by default).
    pub scale: Vec3,
}

impl Transform {
    /// Identity transform at the origin.
    pub const IDENTITY: Self = Self {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    /// Creates a 2D transform at `(x, y)` with `z = 0.0`.
    #[inline]
    pub const fn from_xy(x: f32, y: f32) -> Self {
        Self {
            position: Vec3::new(x, y, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    /// Creates a 3D / 2.5D transform at `(x, y, z)`.
    #[inline]
    pub const fn from_xyz(x: f32, y: f32, z: f32) -> Self {
        Self {
            position: Vec3::new(x, y, z),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    /// Builder helper setting uniform 2D scale `(s, s, 1.0)`.
    #[inline]
    pub const fn with_scale_2d(mut self, s: f32) -> Self {
        self.scale = Vec3::new(s, s, 1.0);
        self
    }

    /// Builder helper setting 2D rotation around the Z axis in radians.
    #[inline]
    pub fn with_rotation_2d(mut self, radians: f32) -> Self {
        self.rotation = Quat::from_rotation_z(radians);
        self
    }

    /// Returns the `(x, y)` translation as a `Vec2`.
    #[inline]
    pub fn xy(&self) -> Vec2 {
        self.position.truncate()
    }

    /// Sets the 2D Z-axis rotation in radians.
    #[inline]
    pub fn set_rotation_2d(&mut self, radians: f32) {
        self.rotation = Quat::from_rotation_z(radians);
    }

    /// Extracts the 2D Z-axis rotation angle in radians.
    #[inline]
    pub fn rotation_2d(&self) -> f32 {
        let (axis, angle) = self.rotation.to_axis_angle();
        angle * axis.z.signum()
    }

    /// Computes the `4×4` affine model matrix.
    #[inline]
    pub fn compute_matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.position)
    }

    /// Smoothly interpolates between `prev` and `curr` by `alpha` in `[0.0, 1.0]`
    /// (used in `Stage::Extract` with `Time::fixed_alpha()` for shimmer-free fixed-tick motion).
    #[inline]
    pub fn interpolate(prev: &Self, curr: &Self, alpha: f32) -> Self {
        let t = alpha.clamp(0.0, 1.0);
        Self {
            position: prev.position.lerp(curr.position, t),
            rotation: prev.rotation.slerp(curr.rotation, t),
            scale: prev.scale.lerp(curr.scale, t),
        }
    }
}

/// Stores an entity's `Transform` at the start of the most recent `FixedUpdate` step
/// so `Stage::Extract` can interpolate smoothly at arbitrary display refresh rates.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PreviousTransform(pub Transform);

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// World-space propagated transform matrix computed from `Transform` hierarchies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlobalTransform(pub Mat4);

impl GlobalTransform {
    /// Identity world transform.
    pub const IDENTITY: Self = Self(Mat4::IDENTITY);

    /// Extracts world-space translation.
    #[inline]
    pub fn translation(&self) -> Vec3 {
        self.0.w_axis.truncate()
    }
}

impl Default for GlobalTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl From<Transform> for GlobalTransform {
    fn from(t: Transform) -> Self {
        Self(t.compute_matrix())
    }
}
