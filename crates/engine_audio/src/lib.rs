#![forbid(unsafe_code)]
//! Audio streaming, loop points, crossfades, stingers, SFX buses, and WebAudio unlock crate (owned by `@claude`).

use engine_core::{App, Plugin};

/// Placeholder `AudioPlugin` ready for `@claude`'s M3 implementation.
#[derive(Debug, Default)]
pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, _app: &mut App) {}
}
