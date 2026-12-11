//! Standalone lean 2D sprite & dynamic lighting renderer built purely on [`engine_gpu`].
//!
//! Notice that `engine_gpu_2d` has **zero direct dependency on `wgpu`**: every buffer,
//! texture, shader, pipeline, resource table, buffer ring, and render feature flows
//! through `engine_gpu`'s stable boundary.

#![forbid(unsafe_code)]
#![warn(
    missing_docs,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_lossless
)]

pub mod camera;
pub mod lighting;
pub mod renderer;
pub mod sort_key;
pub mod tilemap;

pub use camera::{Camera2d, Camera2dUniform, ResolvedCamera2d};
pub use lighting::{
    DynamicLighting2dFeature, GpuLight2d, GpuLighting2dBlock, Lighting2dSettings, MAX_LIGHTS_2D,
    MAX_SHADOW_SEGMENTS_2D, PointLight2d, ShadowSegment2d, pack_raw_lights, preprocess_lights_cpu,
    segment_occludes_ray_2d,
};
pub use renderer::{FrameStats2d, Renderer2d, Renderer2dConfig, SPRITE_TABLE_SLOTS, Sprite2d};
pub use sort_key::{Layer2d, SortKey2d};
pub use tilemap::{TILE_FLIP_X, TILE_FLIP_Y, TILE_ID_MASK, TilemapChunk2d};
