//! The rig output.

use glam::{IVec2, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::command::ShotId;

/// Camera pose for one tick (or one interpolated sample).
///
/// Invariant: `center == (look_at.x, look_at.y − look_at.z)` (exact while the centre and `H`
/// sit on the 1/256 grid and `|centre| < 65 536`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CameraPose {
    /// Raw primary focus (X, Y, H): no lead, offset or shake. Audio listeners use it.
    pub focus: Vec3,
    /// Sprung, led, clamped and quantized look-at point in lighting space (X, Y, H).
    pub look_at: Vec3,
    /// Quantized, unshaken view centre on the world plane.
    pub center: Vec2,
    /// Shake in whole quanta.
    pub shake: IVec2,
    /// World px per shake quantum.
    pub shake_quantum: f32,
    /// Integer composite-scale zoom steps (0 = unzoomed).
    pub zoom_steps: u32,
    /// Current lead in world px.
    pub lead: Vec2,
    /// Top shot, if any.
    pub shot: Option<ShotId>,
}

impl Default for CameraPose {
    fn default() -> Self {
        Self {
            focus: Vec3::ZERO,
            look_at: Vec3::ZERO,
            center: Vec2::ZERO,
            shake: IVec2::ZERO,
            shake_quantum: 1.0,
            zoom_steps: 0,
            lead: Vec2::ZERO,
            shot: None,
        }
    }
}

impl CameraPose {
    /// The rendered camera position, `center + shake · shake_quantum` (what goes into
    /// `Camera2d.position`). Exact: the centre is on a grid of at most 1/256 px.
    pub fn position(&self) -> Vec2 {
        self.center + self.shake.as_vec2() * self.shake_quantum
    }

    /// Prefetch direction for streaming: `(focus.x, focus.y − focus.z) + lead`.
    pub fn prefetch_point(&self) -> Vec2 {
        Vec2::new(self.focus.x, self.focus.y - self.focus.z) + self.lead
    }
}
