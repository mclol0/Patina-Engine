# `engine_gpu_3d` — Standalone Lean Clustered Forward+ 3D Proof (PBR + Cel)

`engine_gpu_3d` proves Patina's lean `engine_gpu` graphics boundary can drive a real **Clustered Forward+ 3D renderer** with **zero direct `wgpu` dependency**, supporting both **Clean GGX PBR** and **Stylized Cel-Banded** shading in the same pass, shadow map, and clustered light grid across native Vulkan, native GL, Chromium WebGPU, and Chromium WebGL2.

## What Works Today

- **Zero `wgpu` leak:** `Cargo.toml` depends only on `engine_gpu`, `glam`, `bytemuck`, `serde`, `serde_json`, and `log`. `#![forbid(unsafe_code)]`, pointer-width clean (`u64` buffer offsets, `u32` handles, `target_family = "wasm"`).
- **Camera-relative `f64` world coordinates (`camera3d.rs`):** camera, meshes, point lights, and shadow focus are authored in `f64` and translated relative to the camera in `f64` before building `f32` matrices. Shifting the entire world by `(+100_000.0, -5_000.0, +100_000.0)` renders **100% bit-identically** to origin.
- **Dual-tier 3D froxel light clustering (`8 × 4 × 8 = 256` clusters, up to 32 local point lights):**
  - `Tier1WebGpuCore+` (Vulkan / Browser WebGPU): `@compute @workgroup_size(64)` light culling writing `var<storage, read_write>` (`64 × vec4<u32>` = 1 KiB, zero atomics), consumed directly by `FORWARD_PLUS_STORAGE_WGSL`.
  - `Tier0WebGl2Compat` (GL / Browser WebGL2): identical pure-Rust CPU froxel culling (`assign_clusters_cpu`) uploaded via `var<uniform>` for `FORWARD_PLUS_UNIFORM_WGSL`.
  - Verified bit-for-bit identical between GPU `@compute` and CPU cluster bitmasks on live Vulkan.
- **Shared Forward+ PBR + Cel-Banded Shading (`renderer3d.rs`):**
  - `ShadingStyle3d::Pbr`: Cook-Torrance GGX metallic-roughness + hemisphere ambient + directional 2×2 PCF shadow + clustered local point lights.
  - `ShadingStyle3d::Cel`: 3-band stylized cel shading where cast shadows enter **before** banding, with cool-shifted shadow tint, stepped specular highlight, Fresnel rim, clustered point lights, and configurable per-material `tonemap_influence` preserving vivid stylized colors alongside filmic PBR highlights.
- **Removable `DirectionalShadow3dFeature` (`RenderFeatureRegistry`):** orthographic `Depth24Plus` shadow pass + hardware 2×2 PCF comparison sampling (`textureSampleCompare` in uniform control flow). Removing the feature skips the shadow pass cleanly without breaking core rendering or adding shader permutations.
- **Declared `TonemapPass`:** renders into `Rgba16Float` HDR when supported (with automatic `0.25x`/`4.0x` scaled `Rgba8Unorm` fallback on restricted adapters) and resolves to sRGB LDR via `TonemapMode::AcesFitted`, `PbrNeutral`, or `StylizedCel`.
- **Naga shader-contract verification (`--features naga-validate`):** validates all 6 3D WGSL shaders (including GLSL ES 3.00 translation for all Tier0 shaders and mandatory `fallback_shader` for Tier1+ shaders) and verifies every `#[repr(C)]` uniform/storage struct against `wgpu::naga::proc::Layouter`.

## Verification Commands

```bash
# GPU-free unit + Naga shader-contract + struct-layout tests
cargo test -p engine_gpu_3d --features naga-validate

# Native + Wasm Clippy
cargo clippy -p engine_gpu_3d --all-targets --all-features -- -D warnings
cargo clippy -p engine_gpu_3d --target wasm32-unknown-unknown --all-features --lib --examples -- -D warnings

# Live Mesa Vulkan (Tier3NativeModern, GPU @compute froxel culling + Rgba16Float HDR)
ENGINE_GPU_TESTS=1 WGPU_BACKEND=vulkan VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json \
  cargo test -p engine_gpu_3d --test gpu_3d_proof -- --nocapture

# Live Mesa GL (Tier0WebGl2Compat, CPU/uniform froxel culling fallback)
ENGINE_GPU_TESTS=1 WGPU_BACKEND=gl EGL_PLATFORM=surfaceless LIBGL_ALWAYS_SOFTWARE=1 \
  cargo test -p engine_gpu_3d --test gpu_3d_proof -- --nocapture

# Live Browser Chromium WebGPU + WebGL2
cargo build -p engine_gpu_3d --example forward_plus_3d --target wasm32-unknown-unknown --release
wasm-bindgen target/wasm32-unknown-unknown/release/examples/forward_plus_3d.wasm \
  --out-dir target/web-dist/forward_plus_3d --target web --no-typescript
PYTHONDONTWRITEBYTECODE=1 python3 crates/engine_gpu/scripts/verify_browser.py \
  target/web-dist/forward_plus_3d --scene forward_plus_3d --backends webgpu,webgl2
```

## Explicitly NOT Done Yet

- No glTF 2.0 mesh/texture/material loader integration yet (meshes are procedural `uv_sphere`, `box`, `ground_plane`).
- No skeletal skinning, blend shapes, or 3D animation playback yet.
- No PBR texture maps (albedo/normal/ORM), IBL irradiance/specular probes, or multi-cascade CSM shadows yet (single directional shadow map + hemisphere ambient only).
- No inverted-hull cel outline pass, HDR bloom pass, SSAO, or MSAA 4× forward resolve wired into `Renderer3d` yet.
- No Studio/MCP command integration or replacement of legacy `engine_render` yet (intentionally isolated until the lean graphics layer is proven and approved).
