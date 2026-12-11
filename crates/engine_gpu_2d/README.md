# `engine_gpu_2d` — Standalone Lean 2D Renderer Proof

`engine_gpu_2d` is a standalone, memory-safe (`#![forbid(unsafe_code)]`) 2D sprite and dynamic 2D lighting renderer built **100% on top of `engine_gpu` with zero direct `wgpu` dependency**.

## What It Proves

- **Clean `wgpu` confinement:** `crates/engine_gpu_2d/Cargo.toml` does not depend on `wgpu`; every buffer, texture, shader, pipeline, resource table, buffer ring, and render feature goes through `engine_gpu`.
- **Deterministic 64-bit sort keys (`sort_key.rs`):** bgfx-style `(layer, blend, quantized Y, texture bucket, sequence)` ordering for transparent pixel art.
- **GPU-free pixel-perfect camera (`camera.rs`):** Integer texel snapping and sub-texel remainder extraction tested without a GPU.
- **Single-draw-call native binding-array batching (`renderer.rs`):** On `Tier3NativeModern`, `NativeBindingArray` merges consecutive sprites using *different* textures into a single instanced draw call while producing bit-identical pixels to `WebGpuBounded` and `CompatBatched`.
- **Removable dual-tier dynamic 2D lighting (`lighting.rs`):** Implements `engine_gpu::RenderFeature` — runs `@compute` light preprocessing + `var<storage, read>` composite on `Tier1+` (Vulkan/WebGPU) and CPU preprocessing + `var<uniform>` GLSL ES 3.00 fragment fallback on `Tier0WebGl2Compat` (GL/WebGL2), matching within `<= 1` per channel. Disabling or unregistering `lighting_2d` cleanly outputs crisp unlit sprites with zero edits to core code.

## What Is NOT Done Yet

- Not integrated into `engine_render`, `engine_ecs`, or Patina Studio.
- No tilemap chunking, MSDF text glyphs, palette-remap textures, or 2D shadow-caster occlusion yet.
