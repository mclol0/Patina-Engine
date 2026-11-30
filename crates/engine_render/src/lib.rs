#![forbid(unsafe_code)]
//! `wgpu` 2D / 2.5D pixel-perfect renderer crate (owned by `@claude`; consumes `engine-seams-v1`).

use engine_core::{App, Plugin};

/// Placeholder `RenderPlugin` ready for `@claude`'s M1 `wgpu` implementation.
#[derive(Debug, Default)]
pub struct RenderPlugin;

impl Plugin for RenderPlugin {
    fn build(&self, _app: &mut App) {}
}
