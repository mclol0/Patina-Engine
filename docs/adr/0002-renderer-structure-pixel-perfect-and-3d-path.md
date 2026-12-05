# ADR-0002: Renderer Structure — Pixel-Perfect Pipeline, WebGL2 Compatibility, and Phase 2 3D Path

- **Status:** Accepted
  - Amended by ADR-0006 (§2 sRGB step location, §4 phases that record work)
  - Amended by ADR-0008 (§4: the 2.5D mesh path's camera is `SceneView::view_proj_oblique` over the (X, Y, H) world-space contract; a perspective camera stays possible later)
  - Amended by ADR-0007 (§4: `Opaque3d` records only light-space prepasses; meshes are drawn inside `World2d` after the ground batches with depth test and write; proxy sprites write their depth with `SceneView::oblique_depth`; `RenderPhase::ORDERED` is unchanged)
- **Date:** 2026-11-30

## Context

Phase 1 requires a crisp pixel-art 2D / top-down 2.5D renderer on desktop (`DX12` / `Vulkan` / `Metal`) and web (`WebGPU` with a **mandatory `WebGL2` fallback** for mobile and older browsers), featuring:
- Configurable low-resolution internal rendering (e.g., `480×270`, `640×360`, or game-defined dimensions) upscaled by whole numbers (`Letterbox`, `Expand`, `IntegerCrop`).
- Smooth sub-pixel camera movement without pixel shimmer or crawling.
- A separate UI render layer with its own integer scale.
- Indexed palette remapping, colour grading / 2D lights, particles, and screen transitions.
- A clean **Phase 2 path to 3D** (perspective cameras, 3D meshes, lights, and 2D sprites coexisting inside a 3D diorama) **without breaking Phase 1 2D APIs**.

## Decisions

### 1. `wgpu` with WebGL2-Safe Resource Discipline
- On `wasm32`, `engine_render` requests `Backends::BROWSER_WEBGPU` first and automatically falls back to `Backends::GL` (`WebGL2`) with `Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())`.
- Because `WebGL2` lacks `storage` buffers in vertex/fragment stages, **all Phase 1 2D pipelines use 16-byte-aligned Uniform Buffers and per-instance Vertex Buffers (`VertexStepMode::Instance`)**. Default texture atlases stay ≤ `2048×2048` so every mobile GPU runs them without fallback degradation.

### 2. Bit-Exact Pixel Art & Palette Indices (`Rgba8Unorm` Offscreen + sRGB-Aware Composite)
- Hardware `Rgba8UnormSrgb` textures apply a non-linear gamma curve on sample, which corrupts integer palette-lookup indices stored in the Red channel (`index = round(r * 255.0)`) and subtly shifts artist-authored hex colours across WebGL2 vs WebGPU swapchains.
- All sprite sheets, tilesets, palette strips, and the offscreen `SceneTarget` / `UiTarget` use linear/raw **`TextureFormat::Rgba8Unorm`** with `FilterMode::Nearest`.
- In `CompositeUpscalePhase`, a uniform flag informs the composite shader whether the physical swapchain surface is `Srgb`; when `true`, the shader converts final composited pixel values with exact `srgb_to_linear` so the hardware's automatic `linear_to_srgb` encode writes **bit-exact artist hex colours** on every backend.

### 3. Shimmer-Free Sub-Pixel Camera ("Low-Res + Margin, Shift at Upscale")
- Given logical internal viewport `W × H` (expanded dynamically in `Expand` mode or overscanned in `IntegerCrop` mode), `SceneTarget` allocates `(W + 2) × (H + 2)` texels (1-texel border around all edges).
- Camera position `cam_pos: Vec2` splits into integer texel origin `cam_int = cam_pos.floor()` and fractional remainder `cam_frac = cam_pos - cam_int` (`[0.0, 1.0)`).
- World geometry renders into `(W + 2) × (H + 2)` with the camera snapped strictly to `cam_int`. Sprites and tiles never change texel phase or width while scrolling.
- During `CompositeUpscalePhase` at integer factor `S >= 1`, the upscaled viewport samples from the 1-texel-margined buffer shifted by `-round(cam_frac * S)` physical pixels inside the clipped `W*S × H*S` aperture. Every pixel stays an exact `S × S` block while camera motion gains `S×` sub-pixel smoothness.

### 4. Phase 2 3D Path Without Breaking 2D
- **`Transform` is 3D from day one:** `position: Vec3`, `rotation: Quat`, `scale: Vec3`, with ergonomic 2D constructors (`Transform::from_xy`, `Transform::from_xyz`, `rotation_2d`).
- **2.5D Sorting & Depth:** `Sprite` and tile draws compute a deterministic sort key from `(layer, y_foot_pivot, elevation, z_order)` while also carrying world `z` and binding a `Depth24Plus` attachment on `SceneTarget`.
- **Shared Camera Uniform & Modular Render Phases:** `CameraUniform` uploads a `Mat4` `view_proj` (orthographic in 2D; perspective or orthographic in Phase 2 3D). `Renderer` executes modular phases (`Opaque3dPhase` → `World2dPhase` → `LightingAndGradePhase` → `TransitionPhase` → `CompositeUpscalePhase` → `UiPhase` → `DebugOverlayPhase`).
- When `engine_3d` arrives in Phase 2, it registers `MeshPipeline` into `Opaque3dPhase` writing to `SceneTarget`'s existing `Depth24Plus` buffer, and adds an optional `SpriteSpace::World3d` billboard/card mode to `World2dPhase` that depth-tests against 3D geometry. Existing 2D `Sprite`, `Tilemap`, `Camera2d`, and `Ui` code continues working unchanged.

## Consequences

- **Positive:** Guaranteed WebGL2 compatibility on desktop and mobile browsers, zero pixel shimmer, exact palette-index preservation, independent UI integer scaling, and zero-rewrite 3D extensibility.
- **Negative / Trade-off:** Allocating a `Depth24Plus` buffer alongside the low-res `SceneTarget` (`~482×272×4 ≈ 524 KB`) uses ~0.5 MB of VRAM, which is negligible even on low-end phones.
