#![forbid(unsafe_code)]
//! Sprite sheet & Aseprite JSON animation crate (owned by `@claude`).

use engine_core::{App, Plugin};

/// Placeholder `SpriteAnimationPlugin` ready for `@claude`'s M1 implementation.
#[derive(Debug, Default)]
pub struct SpriteAnimationPlugin;

impl Plugin for SpriteAnimationPlugin {
    fn build(&self, _app: &mut App) {}
}
