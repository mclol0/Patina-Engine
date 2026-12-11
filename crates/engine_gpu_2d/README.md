# `engine_gpu_2d` — Standalone Lean 2D Renderer Proof

`engine_gpu_2d` is a standalone, memory-safe (`#![forbid(unsafe_code)]`) 2D sprite and dynamic 2D lighting renderer built **100% on top of `engine_gpu` with zero direct `wgpu` dependency**.

## What It Proves

- **Clean `wgpu` confinement:** `crates/engine_gpu_2d/Cargo.toml` does not depend on `wgpu`; every buffer, texture, shader, pipeline, resource table, buffer ring, and render feature goes through `engine_gpu`.
- **Deterministic 64-bit sort keys (`sort_key.rs`):** bgfx-style `(layer, blend, quantized Y, texture bucket, sequence)` ordering for transparent pixel art.
- **GPU-free pixel-perfect camera (`camera.rs`):** Integer texel snapping and sub-texel remainder extraction tested without a GPU.
- **Single-draw-call native binding-array batching + sprite rotation & flipping (`renderer.rs`):** On `Tier3NativeModern`, `NativeBindingArray` merges consecutive sprites using *different* textures into a single instanced draw call while producing bit-identical pixels to `WebGpuBounded` and `CompatBatched`. Supports per-sprite center rotation (`rotation_rad`) and UV mirroring (`flip_x`, `flip_y`).
- **Frustum-culled 2D tilemap chunks + exposed-edge wall occluder extraction (`tilemap.rs`):** `TilemapChunk2d` culls off-screen tiles against `Camera2d`, resolves tileset atlas UVs with `TILE_FLIP_X`/`TILE_FLIP_Y`, and automatically extracts exterior shadow-casting edges from solid wall tiles (skipping interior shared seams).
- **Removable dual-tier dynamic 2D lighting with raycast 2D shadows (`lighting.rs`):** Implements `engine_gpu::RenderFeature` — runs `@compute` light/occluder preprocessing + `var<storage, read>` composite on `Tier1+` (Vulkan/WebGPU) and CPU preprocessing + `var<uniform>` GLSL ES 3.00 fragment fallback on `Tier0WebGl2Compat` (GL/WebGL2) with up to 16 point lights and 32 shadow-caster segments (`ShadowSegment2d`), matching within `<= 1` per channel. Disabling or unregistering `lighting_2d` cleanly outputs crisp unlit sprites with zero edits to core code.
- **Built-in crisp 2D bitmap font & word-wrapped text layout (`text.rs`):** zero-dependency embedded 5×7 printable ASCII atlas (`PixelFont2d`, `128×48` RGBA8), deterministic word wrapping, `Left`/`Center`/`Right` alignment, integer scaling, and optional pixel drop shadows emitted directly as batched `Sprite2d` quads.
- **Crisp 9-slice UI panels & hot-swappable palettes (`ui.rs`, `renderer.rs`):** `NineSlice2d` emits 9 exact UV-sliced quads with unstretched corners; `IndexedImage2d` + `Palette2d` + `Renderer2d::replace_rgba8_texture` enable instant runtime team/season palette swaps behind unchanged `TextureSlotHandle`s with zero handle leaks.
- **Deterministic fixed-tick sprite-sheet animation & 2D particle pool (`anim.rs`, `particles.rs`):** `SpriteSheet2d` (grid or custom `FrameRect2d` plain slicing), `SpriteClip2d` (`Loop`, `Once`, `PingPong`), `SpriteAnimator2d` (`u64` fixed ticks), and `ParticlePool2d` (`u64` Xorshift64* PRNG, lifetime color/size/rotation ramps, deterministic cross-width `state_digest_u64`), demonstrated together in `examples/village_2d.rs` across native Vulkan, GL, Chromium WebGPU, and Chromium WebGL2.
- **2D cutout skeletal rigging, runtime sprite swaps, fixed-tick crossfading & analytic 2-bone 2D IK (`rig.rs`):** `Rig2d` / `Bone2d` / `SpriteAttachment2d` emit batched `Sprite2d` limb parts directly into `Renderer2d` (1 draw call on `NativeBindingArray` with full horizontal `flip_x` mirroring), `SpriteSwapTable2d` swaps gear/weapon/expression slots deterministically at runtime, `RigBlender2d` crossfades clips in `u64` ticks, and `solve_two_bone_ik_2d` solves analytic 2-bone IK to `< 0.01 px` accuracy.
- **Live viewport resize, clean handle destruction, and handle-preserving device-loss recovery (`renderer.rs`):** `Renderer2d::resize(gpu, w, h)` reallocates only viewport targets cleanly; `Renderer2d::destroy(gpu)` releases every handle with zero leaks; `GpuDevice::recreate_device_blocking()` recovers the live 2D renderer bit-identically without rebuilding it.

## What Is NOT Done Yet

- Not integrated into `engine_render`, `engine_ecs`, or Patina Studio.
- No MSDF/TrueType vector font rasterization or soft 2D penumbra/SDF shadows yet (crisp pixel-art bitmap fonts and hard 2D raycast shadows are implemented).
