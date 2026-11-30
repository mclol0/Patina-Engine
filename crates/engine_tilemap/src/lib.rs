#![forbid(unsafe_code)]
//! LDtk tilemap loading, animated tiles, chunked rendering, and `IntGrid` query crate (owned by `@claude`).

use engine_core::{App, Plugin};

/// Placeholder `TilemapPlugin` ready for `@claude`'s M2 implementation.
#[derive(Debug, Default)]
pub struct TilemapPlugin;

impl Plugin for TilemapPlugin {
    fn build(&self, _app: &mut App) {}
}
