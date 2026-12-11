//! Standalone lean Clustered Forward+ 3D proof built exclusively on `engine_gpu`.
//!
//! **Zero direct `wgpu` dependency:** this crate proves `engine_gpu`'s safe generational
//! handle boundary can drive a real Clustered Forward+ 3D renderer supporting:
//! - **Camera-relative `f64` world coordinates:** large world shifts (e.g. `+100_000.0` m)
//!   produce bit-identical GPU transforms and frames.
//! - **Dual-tier 3D froxel light clustering (`8 x 4 x 8 = 256` clusters):**
//!   - `Tier1WebGpuCore+` (Vulkan / Browser WebGPU): `@compute @workgroup_size(64)` light
//!     culling writing `var<storage, read_write>` consumed directly by the Forward+ pass.
//!   - `Tier0WebGl2Compat` (GL / Browser WebGL2): identical CPU froxel culling uploaded via
//!     `var<uniform>` so WebGL2 remains a genuine fallback without capping modern tiers.
//! - **Shared Forward+ PBR + Cel-Banded shading:** Clean Cook-Torrance GGX PBR and stylized
//!   cel-banded materials (with cast shadows entering *before* banding) coexist in the same
//!   pass, shadows, and light clusters.
//! - **Coarse removable `RenderFeature` plugins (`RenderFeatureRegistry`):**
//!   - [`DirectionalShadow3dFeature`]: 2×2 hardware PCF directional shadow map.
//!   - [`CelOutline3dFeature`]: inverted-hull (`CullMode::Front`) stylized ink outlines.
//!   - [`HdrBloom3dFeature`]: half-resolution bright-extract + separable 9-tap Gaussian bloom.
//! - **Live [`DebugView3d`] modes:** `Lit`, `Albedo`, `WorldNormal`, `ClusterHeatmap` (live
//!   froxel light occupancy), and `ShadowFactor`.
//! - **Declared `TonemapPass`:** HDR (`Rgba16Float`, with scaled `Rgba8Unorm` fallback) resolved
//!   to sRGB LDR with per-material `tonemap_influence` preserving crisp cel colors alongside
//!   filmic PBR highlights.

#![forbid(unsafe_code)]
#![warn(
    missing_docs,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_lossless
)]

pub mod camera3d;
pub mod cluster;
pub mod geometry;
pub mod renderer3d;

pub use camera3d::{Camera3d, DirectionalLight3d, PointLight3d, normal_matrix_from_model};
pub use cluster::{
    CLUSTER_COUNT, CLUSTER_CULL_COMPUTE_WGSL, CLUSTER_PACKED_VEC4S, CLUSTER_X, CLUSTER_Y,
    CLUSTER_Z, ClusterCullUniform3d, ClusterMasks3d, MAX_POINT_LIGHTS_3D, PointLightGpu3d,
    PointLightTable3d, assign_clusters_cpu, cluster_index,
};
pub use geometry::{MeshData3d, Vertex3d, generate_box, generate_ground_plane, generate_uv_sphere};
pub use renderer3d::{
    BLOOM_BLUR_WGSL, BLOOM_EXTRACT_WGSL, BloomUniform3d, CEL_OUTLINE_WGSL, CelOutline3dFeature,
    CoreForwardPlus3dFeature, DebugView3d, DirectionalShadow3dFeature, DrawItem3d,
    EXPECTED_CROSS_WIDTH_DIGEST, Frame3dStats, FrameUniform3d, HdrBloom3dFeature, MAX_OBJECTS_3D,
    Material3d, MeshHandle3d, ObjectTable3d, ObjectUniform3d, Renderer3d, Renderer3dConfig,
    Scene3d, ShadingStyle3d, SkyUniform3d, Tonemap3dFeature, TonemapMode, TonemapUniform3d,
    cross_width_golden_digest,
};
