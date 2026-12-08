//! Phase 2 3D GPU rendering pipeline (`ADR-0010` Milestone `M2`, `Route A2` first light),
//! compiled behind `engine_render`'s optional `mesh3d` Cargo feature.
//!
//! - [`extract_mesh3d`] extracts active [`engine_mesh::Camera3d`] entities, visible
//!   [`engine_mesh::Mesh3d`] entities, and the unified 3D light rig ([`crate::DirectionalLight`],
//!   [`crate::SkyLight`], [`crate::LightReference`]), returning immediately with zero heap
//!   allocations when no active `Camera3d` is present.
//! - [`Mesh3dState`] manages lazy GPU buffers, `Rgba8UnormSrgb` / linear material textures, and
//!   WebGL2-safe `FrontFace::Ccw` / `FrontFace::Cw` render pipelines (`0` storage buffers,
//!   `0` non-zero `base_instance` or `base_vertex` draws).

mod extract;
mod gpu_cache;
mod pass;

pub use extract::{
    ExtractedCamera3d, ExtractedDirLight3d, ExtractedLightRig3d, ExtractedMeshItem3d,
    ExtractedScene3d, MAX_DIR_LIGHTS_3D, extract_mesh3d,
};
pub use gpu_cache::Mesh3dGpuCache;
pub use pass::{MESH3D_WGSL, Mesh3dFrameStats, Mesh3dState, Tonemap3d};
