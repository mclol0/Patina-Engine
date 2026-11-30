#![forbid(unsafe_code)]
//! Bitmap font (`.fnt` + fixed-grid) layout and typewriter text crate (owned by `@claude`).

use engine_core::{App, Plugin};

/// Placeholder `TextPlugin` ready for `@claude`'s M3 implementation.
#[derive(Debug, Default)]
pub struct TextPlugin;

impl Plugin for TextPlugin {
    fn build(&self, _app: &mut App) {}
}
