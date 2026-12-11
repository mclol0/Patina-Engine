# `engine_gpu_3d` — Standalone Lean Clustered Forward+ 3D Proof (Textured PBR + SH IBL + 2-Cascade CSM + Cel + Skinning + `.glb`)

`engine_gpu_3d` proves Patina's lean `engine_gpu` graphics boundary can drive a real **Clustered Forward+ 3D renderer** with **zero direct `wgpu` dependency** and **zero extra third-party crates**, supporting **Textured Normal-Mapped GGX PBR**, **Order-2 Spherical Harmonics (`ShIrradianceL2`) Diffuse IBL**, **Texel-Snapped 2-Cascade Directional Shadows (CSM `1024×512` Atlas + 2×2 Hardware PCF)**, **Stylized Cel-Banded**, **Inverted-Hull Cel Ink Outlines**, **Half-Res HDR Bloom**, **Negotiated MSAA 4× HDR Resolve**, **GPU Linear-Blend Skeletal Skinning (`MAX_JOINTS = 64`)**, **Hardened glTF 2.0 `.glb` Parsing/Encoding**, and **Live Debug Views** across native Vulkan, native GL, Chromium WebGPU, and Chromium WebGL2.

## What Works Today

- **Zero `wgpu` leak:** `Cargo.toml` depends only on `engine_gpu`, `glam`, `bytemuck`, `serde`, `serde_json`, `log`, and workspace `png`. `#![forbid(unsafe_code)]`, pointer-width clean (`u64` buffer offsets, `u32` handles, `target_family = "wasm"`).
- **Camera-relative `f64` world coordinates (`camera3d.rs`):** camera, meshes, point lights, and shadow focus are authored in `f64` and translated relative to the camera in `f64` before building `f32` matrices. Shifting the entire world by `(+100_000.0, -5_000.0, +100_000.0)` renders **100% bit-identically** to origin.
- **glTF 2.0-standard 56-byte skinned tangent-space geometry (`geometry.rs`):** position + normal + UV + orthogonal tangent (`xyz` + handedness `w`) + packed 4×`u8` joint indices + `Unorm8x4` skin weights + automatic conservative local bounding spheres.
- **Hardened glTF 2.0 `.glb` v2 importer & encoder with embedded PNG textures (`gltf_glb.rs`):**
  - Explicit `u64` / `u32` policy caps (`MAX_GLB_BYTES = 64 MiB`, `MAX_GLB_JSON_BYTES = 8 MiB`, `MAX_GLB_VERTICES = 250_000`, `MAX_GLB_INDICES = 1_000_000`, `MAX_GLB_IMAGES = 64`, `MAX_GLB_IMAGE_DIM = 2048`, `MAX_GLB_IMAGE_BYTES = 16 MiB`) and checked `u64` offset/span arithmetic (`AGENTS.md` Rule #10); malformed/truncated/overflowing untrusted `.glb` and corrupt embedded PNG binaries fail safely without panicking.
  - Parses and encodes standard glTF 2.0 meshes, `TANGENT` (with orthonormal fallback synthesis), `JOINTS_0`/`WEIGHTS_0`, `pbrMetallicRoughness` materials, embedded `image/png` textures (`baseColorTexture`, `normalTexture`, `metallicRoughnessTexture`, `occlusionTexture` -> `PbrTextureSet` on both native and `wasm32`), `skins` (`inverseBindMatrices` + joint hierarchy), and TRS/SLERP `animations`.
- **Dual-tier GPU `@compute` frustum culling + `draw_indexed_indirect` (`culling.rs`, `renderer3d.rs`):**
  - Extracts normalized Gribb-Hartmann 6-plane camera frustum (`[0, 1]` Z) from camera-relative `view_proj`.
  - On `Tier1WebGpuCore+` (Vulkan / Browser WebGPU): dispatches `FRUSTUM_CULL_COMPUTE_WGSL` (`@compute @workgroup_size(64)`) to write `IndirectBatch3d` (`128 × DrawIndexedIndirectArgs`: 64 Forward+ + 64 CelOutline) consumed directly by `draw_indexed_indirect`, verified bit-identical to CPU `cull_objects_cpu`.
  - On `Tier0WebGl2Compat` (GL / Browser WebGL2): runs the identical CPU frustum cull and skips off-screen draws directly (while keeping off-screen shadow casters active in the CSM shadow pass).
- **GPU linear-blend skeletal skinning + deterministic TRS/SLERP animation (`skinning.rs`, `renderer3d.rs`):**
  - Shared `SkinPalette3d` (`64` `mat4x4<f32>` = 4 KiB UBO at `@group(1) @binding(1)`) deforms vertices, normals, and tangents identically across **directional shadow depth**, **Forward+ PBR+Cel**, and **Cel inverted-hull ink outlines** (zero extra bind groups; zero cost for unskinned static meshes).
- **Textured Normal-Mapped PBR + ORM with trilinear mipmaps across all 3 `TextureTable` lowerings (`textures.rs`, `renderer3d.rs`):**
  - Procedural or `.glb`-embedded Albedo (sRGB-correct linear-space mip chain) + Sobel Tangent-Space Normal Map (renormalized normal mip chain + Gram-Schmidt TBN) + Linear ORM (box-filtered mip chain) maps managed through `engine_gpu::TextureTable` (full power-of-two mip chains uploaded via `write_texture_2d_mip` and restored automatically across device loss).
  - `Tier3NativeModern` (`NativeBindingArray`): `binding_array<texture_2d<f32>, 32>` renders all distinct material texture sets in **1 bind-group switch per frame**, verified bit-identical (`max_diff=0`) to `WebGpuBounded`.
- **Transparent & Alpha-Cutout 3D Materials (`AlphaMode3d::Opaque | Mask { cutoff } | Blend`):**
  - Back-to-front camera-depth sorted HDR alpha blending (`depth_write: false`, Fresnel rim opacity boost, composited over opaque geometry + cel outlines before Bloom and Tonemap) plus hard `discard` alpha-cutout masking.
- **Negotiated MSAA 4× HDR Forward Resolve:** 4× MSAA on `Rgba16Float` HDR (or `Rgba8Unorm` fallback) gated on `capabilities.max_msaa_samples_hdr` / `max_msaa_samples_rgba8`, resolving cleanly into single-sample HDR for Bloom + Tonemap.
- **Dual-tier 3D froxel light clustering (`8 × 4 × 8 = 256` clusters, up to 32 local point lights):** `@compute @workgroup_size(64)` on `Tier1+` vs bit-exact CPU fallback on `Tier0WebGl2Compat`.
- **Texel-snapped 2-cascade directional shadow maps (CSM `1024×512` atlas, `camera3d.rs`, `renderer3d.rs`):**
  - Renders Cascade 0 (near high-res tile `0..512`) and Cascade 1 (far wide tile `512..1024`) inside one `Depth24Plus` shadow pass via `set_viewport` + `set_scissor_rect`, snapping each cascade's orthographic origin to exact world-space texel increments in `f64` to eliminate shadow-edge swimming under smooth camera motion.
  - Samples both cascades unconditionally in uniform control flow (WebGPU + GLSL ES 3.00 compliant) with smooth cross-cascade blending and automatic far-cascade fallback outside Cascade 0's bounds.
- **Order-2 Spherical Harmonics (`ShIrradianceL2`) diffuse environment IBL (`ibl.rs`, `renderer3d.rs`):**
  - Pre-convolves sky/horizon/ground/sun radiance (or any custom `ShIrradianceL2::project` probe) via deterministic 256-point Fibonacci-sphere quadrature into 9 RGB coefficients (`144` bytes `Pod`) evaluated per-fragment for smooth multi-directional diffuse irradiance and energy-conserving Fresnel metallic environment fill.
- **Coarse Removable `RenderFeature` Plugins (`RenderFeatureRegistry`):** `DirectionalShadow3dFeature`, `CelOutline3dFeature`, `HdrBloom3dFeature` — all 8 optional subsets validated on both Tier0 and Tier3.
- **Live `DebugView3d` Modes:** `Lit`, `Albedo`, `WorldNormal`, `ClusterHeatmap`, `ShadowFactor`, and `ShadowCascades`.
- **Live viewport resize & handle-preserving device-loss recovery (`renderer3d.rs`):** `Renderer3d::resize(gpu, w, h)` reallocates only viewport-dependent targets (HDR/MSAA/depth/bloom/LDR) with zero mesh/texture/pipeline reloads and zero leaked handles; `GpuDevice::recreate_device_blocking()` recovers the entire live 3D renderer (including `NativeBindingArray`, embedded `.glb` PNG textures, meshes, CSM, bloom, and compute pipelines) and reproduces bit-identical frames without rebuilding `Renderer3d`.
- **Naga shader-contract + live 32-bit Wasm pointer-width verification:** all 11 3D WGSL shaders + 15 GPU structs validated via `naga-validate` (including GLSL ES 3.00 for Tier0, `FRUSTUM_CULL_COMPUTE_WGSL` + `DrawIndexedIndirectArgs` for Tier1+, and `enable wgpu_binding_array;` for Tier3); cross-width golden digest (`0x448f940ec9ef8365`) + `> 4 GiB` `u64` `RingAllocator` arithmetic verified at runtime on both 64-bit native and 32-bit Chromium Wasm.

## Explicitly NOT Done Yet

- `.glb` embedded textures currently decode `image/png` (JPEG / WebP / Basis / KTX2 transcoding and external URI fetching are not wired yet).
- GPU frustum culling uses 1 `draw_indexed_indirect` call per submitted item (multi-draw-indirect / compacted single MDI buffer + Hi-Z occlusion culling are not wired yet).
- No morph targets / blend shapes, IK solvers, or animation state-machine crossfading yet.
- Specular IBL currently samples the directional `ShIrradianceL2` reflection lobe (no prefiltered roughness cubemap mip-chain / split-sum BRDF LUT yet), and CSM uses 2 cascades (not 4).
- No SSAO or screen-space reflections yet.
- No Studio/MCP command integration or replacement of legacy `engine_render` yet (intentionally isolated until the lean graphics layer is proven and approved).
