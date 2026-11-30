#![forbid(unsafe_code)]
//! Retained pixel-art UI system at independent integer scale (owned by `@claude`).

use engine_core::{App, Plugin};

/// Placeholder `UiPlugin` ready for `@claude`'s M3 implementation.
#[derive(Debug, Default)]
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, _app: &mut App) {}
}
