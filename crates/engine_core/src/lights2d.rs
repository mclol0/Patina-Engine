//! GPU-free 2D local light components shared by scenes and the renderer.
use crate::Color;
use glam::Vec3;

/// 2D point light drawn additively at native resolution by `PostLights`, quantised to `bands`
/// radial steps evaluated per art texel. The entity's world position is the centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointLight2d {
    pub color: Color,
    pub intensity: f32,
    pub radius: f32,
    pub bands: u32,
}
impl PointLight2d {
    pub fn new(color: Color, radius: f32) -> Self {
        Self {
            color,
            intensity: 1.0,
            radius,
            bands: 4,
        }
    }
    #[must_use]
    pub fn with_intensity(mut self, i: f32) -> Self {
        self.intensity = i;
        self
    }
    #[must_use]
    pub fn with_bands(mut self, b: u32) -> Self {
        self.bands = b.max(1);
        self
    }
}

/// Unshadowed cone light (component; lighting v1 casts no shadows from point or spot lights).
/// Its entity position follows the `LightHeight` rule with `LightHeight::screen(height)`; a
/// `LightHeight` on the same entity replaces `height` and the anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct SpotLight {
    /// sRGB, like `PointLight2d::color`.
    pub color: Color,
    pub intensity: f32,
    /// World px.
    pub radius: f32,
    /// World px above the ground.
    pub height: f32,
    /// Unit vector the cone points along (lighting space).
    pub direction: Vec3,
    /// Full-intensity half-angle in degrees.
    pub inner_deg: f32,
    /// Zero-intensity half-angle in degrees.
    pub outer_deg: f32,
    /// Radial quantisation steps (`>= 1`).
    pub bands: u32,
}

impl SpotLight {
    /// Intensity 1, height 0, cone 20°/30°, 4 bands.
    pub fn new(color: Color, radius: f32, direction: Vec3) -> Self {
        Self {
            color,
            intensity: 1.0,
            radius,
            height: 0.0,
            direction,
            inner_deg: 20.0,
            outer_deg: 30.0,
            bands: 4,
        }
    }

    #[must_use]
    pub fn with_intensity(mut self, intensity: f32) -> Self {
        self.intensity = intensity;
        self
    }

    #[must_use]
    pub fn with_height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    #[must_use]
    pub fn with_cone(mut self, inner_deg: f32, outer_deg: f32) -> Self {
        self.inner_deg = inner_deg;
        self.outer_deg = outer_deg;
        self
    }

    #[must_use]
    pub fn with_bands(mut self, bands: u32) -> Self {
        self.bands = bands.max(1);
        self
    }
}
