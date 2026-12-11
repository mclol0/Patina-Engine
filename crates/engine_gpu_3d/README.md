# `engine_gpu_3d` — Standalone Lean Clustered Forward+ 3D Proof (Textured PBR + Cel + Skeletal Skinning + `.glb`)

`engine_gpu_3d` proves Patina's lean `engine_gpu` graphics boundary can drive a real **Clustered Forward+ 3D renderer** with **zero direct `wgpu` dependency** and **zero extra third-party crates**, supporting **Textured Normal-Mapped GGX PBR**, **Stylized Cel-Banded**, **Inverted-Hull Cel Ink Outlines**, **Half-Res HDR Bloom**, **Negotiated MSAA 4× HDR Resolve**, **2×2 Hardware PCF Shadows**, **GPU Linear-Blend Skeletal Skinning (`MAX_JOINTS = 64`)**, **Hardened glTF 2.0 `.glb` Parsing/Encoding**, and **Live Debug Views** across native Vulkan, native GL, Chromium WebGPU, and Chromium WebGL2.

## What Works Today

- **Zero `wgpu` leak:** `Cargo.toml` depends only on `engine_gpu`, `glam`, `bytemuck`, `serde`, `serde_json`, and `log`. `#![forbid(unsafe_code)]`, pointer-width clean (`u64` buffer offsets, `u32` handles, `target_family = "wasm"`).
- **Camera-relative `f64` world coordinates (`camera3d.rs`):** camera, meshes, point lights, and shadow focus are authored in `f64` and translated relative to the camera in `f64` before building `f32` matrices. Shifting the entire world by `(+100_000.0, -5_000.0, +100_000.0)` renders **100% bit-identically** to origin.
- **glTF 2.0-standard 56-byte skinned tangent-space geometry (`geometry.rs`):** position + normal + UV + orthogonal tangent (`xyz` + handedness `w`) + packed 4×`u8` joint indices + `Unorm8x4` skin weights.
- **Hardened zero-dependency glTF 2.0 `.glb` v2 importer & encoder (`gltf_glb.rs`):**
  - Explicit `u64` policy caps (`MAX_GLB_BYTES = 64 MiB`, `MAX_GLB_JSON_BYTES = 8 MiB`, `MAX_GLB_VERTICES = 250_000`, `MAX_GLB_INDICES = 1_000_000`) and checked `u64` offset/span arithmetic (`AGENTS.md` Rule #10); malformed/truncated/overflowing untrusted binaries fail safely without panicking.
  - Parses and encodes standard glTF 2.0 meshes, `TANGENT` (with orthonormal fallback synthesis), `JOINTS_0`/`WEIGHTS_0`, `pbrMetallicRoughness` materials, `skins` (`inverseBindMatrices` + joint hierarchy), and TRS/SLERP `animations`.
- **GPU linear-blend skeletal skinning + deterministic TRS/SLERP animation (`skinning.rs`, `renderer3d.rs`):**
  - Shared `SkinPalette3d` (`64` `mat4x4<f32>` = 4 KiB UBO at `@group(1) @binding(1)`) deforms vertices, normals, and tangents identically across **directional shadow depth**, **Forward+ PBR+Cel**, and **Cel inverted-hull ink outlines** (zero extra bind groups; zero cost for unskinned static meshes).
- **Textured Normal-Mapped PBR + ORM across all 3 `TextureTable` lowerings (`textures.rs`, `renderer3d.rs`):**
  - Procedural Albedo (sRGB decoded) + Sobel Tangent-Space Normal Map (Gram-Schmidt TBN) + Linear ORM (Occlusion / Roughness / Metallic) maps managed through `engine_gpu::TextureTable`.
  - `Tier3NativeModern` (`NativeBindingArray`): `binding_array<texture_2d<f32>, 32>` renders all distinct material texture sets in **1 bind-group switch per frame**, verified bit-identical (`max_diff=0`) to `WebGpuBounded`.
- **Negotiated MSAA 4× HDR Forward Resolve:** 4× MSAA on `Rgba16Float` HDR (or `Rgba8Unorm` fallback) gated on `capabilities.max_msaa_samples_hdr` / `max_msaa_samples_rgba8`, resolving cleanly into single-sample HDR for Bloom + Tonemap.
- **Dual-tier 3D froxel light clustering (`8 × 4 × 8 = 256` clusters, up to 32 local point lights):** `@compute @workgroup_size(64)` on `Tier1+` vs bit-exact CPU fallback on `Tier0WebGl2Compat`.
- **Coarse Removable `RenderFeature` Plugins (`RenderFeatureRegistry`):** `DirectionalShadow3dFeature`, `CelOutline3dFeature`, `HdrBloom3dFeature` — all 8 optional subsets validated on both Tier0 and Tier3.
- **Live `DebugView3d` Modes:** `Lit`, `Albedo`, `WorldNormal`, `ClusterHeatmap`, and `ShadowFactor`.
- **Naga shader-contract + live 32-bit Wasm pointer-width verification:** all 10 3D WGSL shaders + 9 GPU structs validated via `naga-validate` (including GLSL ES 3.00 for Tier0 and `enable wgpu_binding_array;` for Tier3); cross-width golden digest (`0x7d8947ecc6fcf2d5`) + `> 4 GiB` `u64` `RingAllocator` arithmetic verified at runtime on both 64-bit native and 32-bit Chromium Wasm.

## Explicitly NOT Done Yet

- `.glb` embedded image texture decoding (`images`/`textures` PNG/JPEG chunks inside `.glb`) is not wired yet (geometry, materials, skeletons, and animations parse/encode today; procedural textures cover Albedo+Normal+ORM).
- No morph targets / blend shapes, IK solvers, or animation state-machine crossfading yet.
- No IBL irradiance/specular probes or multi-cascade CSM shadows yet (single directional shadow map + hemisphere ambient only).
- No SSAO or screen-space reflections yet.
- No Studio/MCP command integration or replacement of legacy `engine_render` yet (intentionally isolated until the lean graphics layer is proven and approved).
