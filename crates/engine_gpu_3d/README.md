# `engine_gpu_3d` — Standalone Lean Clustered Forward+ 3D Proof (Textured PBR + Cel)

`engine_gpu_3d` proves Patina's lean `engine_gpu` graphics boundary can drive a real **Clustered Forward+ 3D renderer** with **zero direct `wgpu` dependency**, supporting **Textured Normal-Mapped GGX PBR**, **Stylized Cel-Banded**, **Inverted-Hull Cel Ink Outlines**, **Half-Res HDR Bloom**, **Negotiated MSAA 4× HDR Resolve**, **2×2 Hardware PCF Shadows**, and **Live Debug Views** across native Vulkan, native GL, Chromium WebGPU, and Chromium WebGL2.

## What Works Today

- **Zero `wgpu` leak:** `Cargo.toml` depends only on `engine_gpu`, `glam`, `bytemuck`, `serde`, `serde_json`, and `log`. `#![forbid(unsafe_code)]`, pointer-width clean (`u64` buffer offsets, `u32` handles, `target_family = "wasm"`).
- **Camera-relative `f64` world coordinates (`camera3d.rs`):** camera, meshes, point lights, and shadow focus are authored in `f64` and translated relative to the camera in `f64` before building `f32` matrices. Shifting the entire world by `(+100_000.0, -5_000.0, +100_000.0)` renders **100% bit-identically** to origin.
- **glTF 2.0-standard tangent-space geometry (`geometry.rs`, 48-byte `Vertex3d`):** position + normal + UV + orthogonal tangent (`xyz`) with bitangent handedness sign (`w`), verified orthonormal across all procedural meshes.
- **Textured Normal-Mapped PBR + ORM across all 3 `TextureTable` lowerings (`textures.rs`, `renderer3d.rs`):**
  - Procedural Albedo (sRGB decoded) + Sobel Tangent-Space Normal Map (Gram-Schmidt TBN) + Linear ORM (Occlusion / Roughness / Metallic) maps managed through `engine_gpu::TextureTable`.
  - `Tier3NativeModern` (`NativeBindingArray`): `binding_array<texture_2d<f32>, 32>` renders all distinct material texture sets in **1 bind-group switch per frame**.
  - `Tier1/Tier2` (`WebGpuBounded`) and `Tier0` (`CompatBatched`): lowers identically to per-material `@group(2)` bindings with bit-identical pixels verified against `NativeBindingArray`.
- **Negotiated MSAA 4× HDR Forward Resolve:** requests 4× MSAA on `Rgba16Float` HDR (or `Rgba8Unorm` fallback) gated against `capabilities.max_msaa_samples_hdr` / `max_msaa_samples_rgba8`, resolving cleanly into single-sample HDR before Bloom + Tonemap.
- **Dual-tier 3D froxel light clustering (`8 × 4 × 8 = 256` clusters, up to 32 local point lights):**
  - `Tier1WebGpuCore+`: `@compute @workgroup_size(64)` writing `var<storage, read_write>` (`64 × vec4<u32>` = 1 KiB, zero atomics).
  - `Tier0WebGl2Compat`: bit-exact matching CPU froxel culling (`assign_clusters_cpu`) uploaded via `var<uniform>`.
- **Coarse Removable `RenderFeature` Plugins (`RenderFeatureRegistry`, all 8 optional combinations validated on Tier0 and Tier3):**
  - `DirectionalShadow3dFeature`: orthographic `Depth24Plus` shadow pass + hardware 2×2 PCF (`textureSampleCompare` in uniform control flow).
  - `CelOutline3dFeature`: inverted-hull (`CullMode::Front`) stylized ink outlines extruded along world normals for cel meshes (`outline_width > 0.0`).
  - `HdrBloom3dFeature`: half-resolution soft-knee bright-pass extraction + separable 9-tap Gaussian H/V blur + additive HDR composite before `Tonemap3dFeature`.
- **Live `DebugView3d` Modes:** `Lit`, `Albedo`, `WorldNormal`, `ClusterHeatmap`, and `ShadowFactor`.
- **Naga shader-contract + 32-bit pointer-width verification:**
  - `--features naga-validate` validates all **10** 3D WGSL shaders (`shadow_depth_3d`, `sky_3d`, `forward_plus_uniform_3d`, `forward_plus_storage_3d`, `forward_plus_binding_array_3d`, `cluster_cull_compute_3d`, `cel_outline_3d`, `bloom_extract_3d`, `bloom_blur_3d`, `tonemap_3d`) including GLSL ES 3.00 translation for Tier0 and exact `offset_of!` layout verification for all 8 GPU structs.
  - Cross-width golden digest (`EXPECTED_CROSS_WIDTH_DIGEST`) + `> 4 GiB` `u64` `RingAllocator` arithmetic verified identically at runtime on both 64-bit native (`usize::BITS == 64`) and 32-bit browser Wasm (`wasm32-unknown-unknown`, `usize::BITS == 32`).

## Explicitly NOT Done Yet

- No external glTF 2.0 / `.glb` file importer integration yet (geometry and PBR textures are procedural; vertex layout and ORM packing already match glTF 2.0 conventions).
- No skeletal skinning, blend shapes, or 3D animation playback yet.
- No IBL irradiance/specular probes or multi-cascade CSM shadows yet (single directional shadow map + hemisphere ambient only).
- No SSAO or screen-space reflections yet.
- No Studio/MCP command integration or replacement of legacy `engine_render` yet (intentionally isolated until the lean graphics layer is proven and approved).
