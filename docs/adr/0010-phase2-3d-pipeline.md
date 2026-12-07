# ADR-0010: Phase 2 3D Rendering Pipeline — `engine_mesh`, Unified Light Model, and Incremental `M1`–`M9` Delivery

- **Status:** Proposed (owner & team-lead gate required before locking `crates/engine_render/src/{renderer,phases}.rs` or shared lighting files; `M1` GPU-free `crates/engine_mesh` foundation approved to land independently)
- **Amends:**
  - **ADR-0002 §4** (`0002-renderer-structure-pixel-perfect-and-3d-path.md:61-74`): splits GPU-free mesh/glTF/projection data into `crates/engine_mesh` and gates GPU passes behind `engine_render`'s `mesh3d` feature; defines both `PixelArtSceneTarget` and `Native` 3D target routes.
  - **ADR-0007 §8 & §11** (`0007-lighting-v1.md:97, 122`): `Opaque3d` was restricted to light-space prepasses (`:97`) and v1 excluded `sampler_comparison` (`:122`). Under `mesh3d`, `Opaque3d` executes `Camera3d` 3D passes when a `Camera3d` is active (while preserving `ADR-0007` L10 oblique draws inside `World2d` when `Camera2d` is active), and `M4` introduces WebGL2-safe `Depth24Plus` + `sampler_comparison` directional shadow maps for 3D without altering 2D v1 pipelines. Sequenced with the `T-136` lighting track (`L4`/`L10`) via `@muse`.
  - **ADR-0009 Deferred** (`0009-camera-rig.md:153`): supplies the dedicated perspective-eye and 3D projection specification deferred by `ADR-0009`.
  - **`RenderPhase::resolution()`** (`crates/engine_render/src/phases.rs:97-101`): currently a `const fn` returning `PhaseResolution::Internal` for `RenderPhase::Opaque3d`; in `M7` (`Native` 3D route) `RenderPhase::resolution_for(active_3d_mode)` complements `resolution()` so diagnostics report `Internal` in `PixelArtSceneTarget` mode and `Native` in `Native` mode without breaking `const` callers.
- **Integrates with:** ADR-0006 (`PostTarget` LDR `Rgba8Unorm` resolve), ADR-0008 (`world_space`, `WorldClock`, `Environment`).
- **Date:** 2026-12-07

---

## 1. Context & Ground-Truth Audit (`f832c5c7`)

Auditing `engine` at `f832c5c7` confirms what already exists and what blocks 3D rendering:

1. **Transforms & Interpolation (`engine_core`, `engine_ecs`, `engine_render`):**
   - `Transform { position: Vec3, rotation: Quat, scale: Vec3 }`, `PreviousTransform`, and `GlobalTransform(Mat4)` exist today.
   - *Gap (`crates/engine_render/src/extract.rs:286-293`):* `extract_sprites` currently interpolates only root translations and adds `local.position - t.position` onto `GlobalTransform.w_axis`. Multi-node 3D hierarchies (`M3`) require interpolating local `(PreviousTransform, Transform)` at `Time::fixed_alpha()` **before** propagating transforms down `Parent` chains so rotating/scaling child nodes never step at the fixed tick rate.
2. **World Space, Clock & Environment (`ADR-0008`, `engine_core`):**
   - `world_space` defines `(X = east, Y = south/screen-down, H = height/up)`, `WorldClock` (`i64` day + `f64` seconds), and `Environment` (`ClockSnapshot` + `WeatherState`).
   - Per `ADR-0008 §8` (`0008-world-space-clock-environment.md:83`), **games own their sun arc and weather presets**; the engine provides coordinate bridges and generic defaults only.
3. **Render Phases, Targets & Composite (`engine_render`):**
   - `RenderPhase::Opaque3d` (`crates/engine_render/src/phases.rs:24-26, 97-101, 115-125`) is reserved at index `0` (`is_implemented() == false`).
   - `begin_world_2d_pass` (`crates/engine_render/src/renderer.rs:122-156`) unconditionally clears `SceneTarget` colour (`LoadOp::Clear`) and depth (`LoadOp::Clear(1.0)`) and discards depth (`StoreOp::Discard`).
   - `SceneTarget`'s `Depth24Plus` attachment (`crates/engine_render/src/scene_target.rs:141-150`) has `TextureUsages::RENDER_ATTACHMENT` only.
   - `CompositeUpscale` (`crates/engine_render/src/composite.rs:327`, `crates/engine_render/src/renderer.rs:634-642`) clears its destination (`PostTarget` or swapchain surface) and writes opaque pixels across the entire viewport. Any native-resolution 3D route must explicitly integrate with `PostTarget` and `CompositeUpscale` or its output would be overwritten.
4. **Lighting & Colour Stack (`ADR-0006`, `ADR-0007` L1):**
   - `engine_render::lighting` already defines `DirectionalLight`, `SkyLight`, `SpotLight` (`crates/engine_render/src/lighting/components.rs:247-262`), `PointLight2d`, `LightHeight`, and `LightGlow`, but `extract_lighting` (`crates/engine_render/src/lighting/extract.rs:171-176`) returns early when the 2D `LightingTier` is `Off`.
   - `PostTarget` is LDR `Rgba8Unorm` holding raw sRGB-encoded bytes (`crates/engine_render/src/post.rs:49`); `fs_bloom_bright` (`crates/engine_render/src/shaders/bloom.wgsl:21-35`) samples one pixel per 2D `SceneTarget` texel; `upload_texture` (`crates/engine_render/src/sprite_batch.rs:579-588`) uploads `mip_level_count: 1` raw `Rgba8Unorm` textures for nearest-filtered pixel art.

---

## 2. Coordinate Space, Reflection Algebra (`det = -1`) & Unit Scale

### 2.1 Handedness Reflection Between 2D `(X, Y, H)` and 3D Right-Handed Y-Up
- All 3D meshes (`MeshAsset`, `Mesh3d`) and `Camera3d` use **glTF 2.0 native right-handed Y-up** coordinates `(x = east, y = up/height, z = south/toward-viewer, -z = forward/north)` in **metres** (`1.0 unit = 1.0 m`), with counter-clockwise front faces (`wgpu::FrontFace::Ccw`) and WebGPU `[0, 1]` clip depth (`Mat4::perspective_rh` / `Mat4::orthographic_rh`).
- `ADR-0008`'s 2D lighting space `(X = east, Y = south/screen-down, H = height/up)` is **left-handed**: `(1, 0, 0) × (0, 1, 0) = (0, 0, 1)` points screen-into-page rather than `+H` when `+Y` is screen-down.
- Therefore, the coordinate permutation `xyh_to_yup(X, Y, H) = (X, H, Y)` and its self-inverse `yup_to_xyh(x, y, z) = (x, z, y)` correspond to the symmetric permutation matrix:
  ```text
      [ 1  0  0 ]
  P = [ 0  0  1 ],   det(P) = -1,   P^-1 = P^T = P
      [ 0  1  0 ]
  ```
  **`P` is an axis reflection (`det = -1`), NOT a proper rotation.**

### 2.2 Consequences Enforced in Code (`world_space` & `engine_mesh`)
1. **No Cross Products or TBN Construction in `(X, Y, H)`:** Cross products, surface normals, and **MikkTSpace** tangent frames (`T.w` bitangent sign) are authored, generated, and transformed **exclusively in right-handed Y-up space**.
2. **Quaternion Conjugation Across `P`:** Converting a rotation `R` from `(X, Y, H)` to right-handed Y-up conjugates by `R_yup = P * R_xyh * P`. Because `det(P) = -1`, the rotation axis pseudovector both permutes `(y <-> z)` and negates sign:
   - `quat_xyh_to_yup(q) = Quat::from_xyzw(-q.x, -q.z, -q.y, q.w)`
   - `quat_yup_to_xyh(q) = Quat::from_xyzw(-q.x, -q.z, -q.y, q.w)`
   Pinned by unit tests verifying `Mat3::from_quat(quat_xyh_to_yup(q)) == P * Mat3::from_quat(q) * P` for arbitrary unit quaternions.
3. **Why `FrontFace::Ccw` Holds in Both Projections (Pinned in NDC):**
   - **Mode 1 (`Projection3d::Perspective` / `Orthographic` in Y-up):** Right-handed Y-up view + right-handed `[0, 1]` projection preserves `Ccw` front-face winding in NDC (`signed_area_ndc > 0`).
   - **Mode 2 (`SceneView::view_proj_oblique` in `ADR-0007` L10 2.5D hybrid, `crates/engine_render/src/math.rs:293-409`):** Mapping a Y-up mesh vertex `(x, y, z)` to `(X, Y, H) = (x, z, y)` applies one reflection (`det(P) = -1`), and `SceneView::view_proj_oblique` flips screen-down `+Y` to clip-up `+Y` (`-2.0 / h` on column 1 at `math.rs:352`), applying a second reflection (`det = -1`). The composition has planar orientation `(-1) * (-1) = +1`, so front-facing Y-up `Ccw` triangles project to **`Ccw` in NDC in both Mode 1 and Mode 2** without duplicating index buffers. `M1` pins NDC signed-area `> 0` across both projections.
4. **Power-of-Two `PixelsPerMeter` Bridge Resource:**
   - `Transform` on `Mesh3d` and `Camera3d` entities is always in **Y-up metres**.
   - `engine_core::world_space::PixelsPerMeter` (`NonZeroU32`, validated `is_power_of_two()`, default `32`) is a single engine resource scaling 3D metre coordinates into 2.5D world pixels without IEEE-754 mantissa rounding drift.

---

## 3. Crate Split, WebGL2 Discipline, glTF Scope & Mirrored Winding

### 3.1 GPU-Free `crates/engine_mesh` + Optional `mesh3d` GPU Feature
- **`crates/engine_mesh` (`#![forbid(unsafe_code)]`, `0` new workspace dependencies, no `wgpu`):**
  - Owns `Vertex3d` (`64 B`: `position: [f32; 3]`, `normal: [f32; 3]`, `uv0: [f32; 2]`, `tangent: [f32; 4]`, `color0: [f32; 4]`), `MeshInstanceGpu` (`128 B`: `model_col0..3` + precomputed inverse-transpose `normal_col0..2` with `det_sign` in `normal_col0.w` + linear `tint_rgba`, totalling `5 + 8 = 13 <= 16` WebGL2 vertex attributes with zero storage buffers), `IndexBuffer3d` (`U16`/`U32`), `SubMesh3d`, `Aabb3d` + `BoundingSphere3d`, `MeshAsset` (`impl Asset`), `Mesh3d`, and `StandardMaterial3d`.
  - Owns procedural primitives (`box_mesh`, `uv_sphere`, `icosphere`, `capsule`, `cylinder`, `plane`, `subdivided_grid`, `torus`) with analytical normals and **MikkTSpace-convention** unit tangents (`|N| = 1`, `|T.xyz| = 1`, `N · T.xyz = 0`, `T.w in {-1, +1}`).
  - Owns `[0, 1]`-depth `Projection3d` (`Perspective`, `Orthographic`), 6-plane Gribb-Hartmann `Frustum3d` culler, `.glb` parser, and deterministic CPU software depth-buffered preview rasterizer (`wasm32-wasip1` & `wasm32-unknown-unknown` compatible).
- **Zero 2D Wasm Bloat:** GPU pipelines in `M2+` sit behind `engine_render/mesh3d` (`engine` feature `mesh3d = ["dep:engine_mesh", "engine_render/mesh3d"]`, off by default for pure-2D web builds). Every milestone reports the `wasm32-unknown-unknown` binary size delta.

### 3.2 `.glb`-with-PNG Loader Scope & Mirrored-Node `FrontFace::Cw` Variant
- Because `AssetServer::load_with_decoder` (`crates/engine_assets/src/lib.rs:743-751`) decodes a single asset payload without sub-asset spawning and Patina adds **zero new external crates**, Slice 1 (`M1`/`M3`) targets self-contained **binary glTF 2.0 (`.glb`) with embedded `image/png` textures** (plus in-crate RFC 4648 base64 decoding for embedded `data:image/png;base64,` URIs).
- JPEG/WebP/KTX2 bufferViews return `GltfError::UnsupportedImageMime(String)`, and external `.bin`/image file URIs return `GltfError::ExternalUriUnsupported(String)`. Missing tangents use MikkTSpace-convention triangle tangent accumulation (never Lengyel).
- **Negative-Determinant Mirrored Nodes:** glTF nodes with odd negative scale axes (`world_matrix.determinant() < 0.0`) invert triangle winding in NDC. `engine_mesh` exposes `is_mirrored_winding(Mat4) -> bool`; in `M3`, mirrored instances batch into a twin **`wgpu::FrontFace::Cw` pipeline variant** sharing the same WGSL module while multiplying `tangent.w` by `sign(det(M_3x3))` in the vertex stage.

---

## 4. Target Frame Graphs (`PixelArtSceneTarget` vs `Native`) & WebGL2 MSAA Safety

### 4.1 Route A — `RenderResolution3d::PixelArtSceneTarget` (Ships First in `M2`–`M6`)
1. `Opaque3d` renders at `1x` directly into the active `SceneTarget` (`Rgba8Unorm` colour + `Depth24Plus` depth at `scene_target.rs:141-150`, `1x` sample count).
2. In `World2d`:
   - If `ExtractedSprites` is empty, `World2d` is skipped so `begin_world_2d_pass` (`renderer.rs:122-156`) does not clear the 3D render.
   - If 2D sprites coexist, `begin_world_2d_pass` switches colour (and depth when oblique depth-tested sprites are active) from `LoadOp::Clear` to `LoadOp::Load`.
3. `LightingAndGrade` (32³ LUT) -> `CompositeUpscale` -> `PostStack` -> `Ui` -> `DebugOverlay` execute without structural change.

### 4.2 Route B — `RenderResolution3d::Native { scale_factor, msaa_samples }` (`M7`)
To prevent `CompositeUpscale` (`composite.rs:327`, `renderer.rs:634-642`) from clearing and overwriting native-resolution 3D frames:
1. When an active `Camera3d` selects `Native`, `Renderer` forces `PostTarget` active (`use_post = true`, native `output_size` `Rgba8Unorm` at `post.rs:49`).
2. `Opaque3d` renders directly into `PostTarget` (when `msaa_samples == 1`) or into a cached multisampled `Rgba8Unorm` colour attachment with **`resolve_target: Some(post_target.view())`** (when `msaa_samples == 4`).
3. In `CompositeUpscale`:
   - If `World2d` has zero sprites (and no `LightingAndGrade` 2D pass), **`CompositeUpscale` is skipped** so `PostTarget` retains the resolved 3D scene.
   - If `World2d` drew 2D overlay sprites, `SceneTarget` clears to transparent `(0, 0, 0, 0)` and `CompositeUpscale` blits onto `PostTarget` with `LoadOp::Load` and alpha blending (`SrcAlpha, OneMinusSrcAlpha`).
4. `PostBloom` (using a native-pixel `fs_bloom_bright_native` variant in `M7`) -> `PostFog` (`encode_resolve` writing to swapchain/external `output` with sRGB awareness) -> integer-scaled `Ui` -> `DebugOverlay` deliver the final frame.

### 4.3 Mandatory WebGL2 MSAA Attachment Rule (`glow` `panic!` Prevention)
- In `wgpu-hal` (`gles/device.rs:1003-1013`), creating a multisampled (`sample_count > 1`) depth texture with `TextureUsages::TEXTURE_BINDING` invokes `tex_storage_2d_multisample`, which `glow 0.17` implements on `wasm32`/`web_sys` as an unconditional `panic!` (`web_sys.rs:4307`). Desktop Linux `llvmpipe` (`GLES 3.2`) supports `glTexStorage2DMultisample` and therefore **does not catch this crash**.
- **Hard Engine Invariant:**
  1. All multisampled (`sample_count > 1`) colour and depth textures MUST use `TextureUsages::RENDER_ATTACHMENT` **only** (never `TEXTURE_BINDING` or `COPY_SRC`).
  2. Multisampled depth attachments MUST set `store: wgpu::StoreOp::Discard`.
  3. Any effect requiring readable depth (`TEXTURE_BINDING` / `COPY_SRC`) operates exclusively on `sample_count == 1` depth targets.
  4. Both `M2` and `M7` require a **headless-browser WebGL2 runtime smoke test** gate in addition to `naga` `#version 300 es` validation and Lavapipe Vulkan/GL CI tests.

---

## 5. Single Light Model & 3D Colour / Texture Pipeline

### 5.1 One Light Model (`engine_render::lighting` Reuse + Game-Owned Sun Arc)
- 3D reuses `engine_render::lighting::{DirectionalLight, SkyLight, SpotLight, LightHeight, LightGlow}` (`lighting/components.rs:20-262`) and `PointLight2d + LightHeight`. Optional 3D extension components carry only 3D-specific parameters (such as physical 3D range/source-radius overrides when decoupled from 2D world-pixel radii).
- Light directions stored in `(X, Y, H)` (`DirectionalLight::direction`, `SpotLight::direction`) convert to 3D Y-up via `world_space::xyh_to_yup` (`light_direction_yup`).
- **Independent 3D Extraction Gate:** `extract_lighting` (`lighting/extract.rs:171-176`) remains gated on 2D `LightingTier != Off` for 2D passes, while 3D light extraction triggers whenever an active `Camera3d` (or `World2d` oblique `Mesh3d`) is present — avoiding activating unfinished 2D sprite-lighting passes.
- **Game-Owned Sun Arc (`ADR-0008:83`):** No sun-arc schedule is hardcoded in `engine_render`. Examples (`showcase_3d`) and games compute sun/moon azimuth, elevation, and colour temperature from `WorldClock` and write `DirectionalLight` + `SkyLight`, driving 2D and 3D identically.

### 5.2 3D Colour Pipeline, sRGB Views, CPU Mipmaps & Native Bloom
1. **Linear Shading -> Tone-Map -> sRGB Encode into LDR Targets:** Because `SceneTarget` (`scene_target.rs:62`) and `PostTarget` (`post.rs:49`) are LDR `Rgba8Unorm` buffers storing sRGB-encoded bytes, 3D shaders evaluate lighting in linear RGB, apply exposure + tone-mapping (PBR Neutral / ACES fitted) in linear RGB, and encode `linear_to_srgb` on output into `SceneTarget` / `PostTarget` so downstream `LightingAndGrade`, `CompositeUpscale`, and `PostResolve` observe consistent sRGB byte semantics.
2. **sRGB Base-Colour/Emissive Views & CPU Mipmap Generation:** Unlike 2D `upload_texture` (`sprite_batch.rs:579-588`, 1-mip raw `Rgba8Unorm`), the 3D material texture uploader generates full mip chains on the CPU (gamma-correct sRGB->linear box/Kaiser downsample->sRGB for colour maps; renormalized vectors for normal maps) and creates `Rgba8UnormSrgb` textures for base-colour and emissive maps (enabling hardware linear trilinear filtering on Vulkan, DX12, Metal, WebGPU, and WebGL2 `SRGB8_ALPHA8`) and linear `Rgba8Unorm` mipmapped textures for metallic-roughness, normal, and occlusion maps.
3. **3D `PostView` / `PostBloom`:** `PixelArtSceneTarget` (`M2`–`M6`) reuses the existing `SceneTarget`-texel-grid `PostBloom` (`bloom.wgsl:21-35`) directly. `Native` (`M7`) adds a `PostView3d` / `fs_bloom_bright_native` downsample path reading native `PostTarget` pixels directly, while 3D world-space height fog (`M6`) replaces 2D screen-plane fog drift when `Camera3d` is active.

---

## 6. Verification Contract & Incremental Milestones (`M1`–`M9`)

### Standing Gates on Every Milestone
- **Zero-Regression 2D Off-Pin:** When no `Camera3d` / `Mesh3d` is present, frames are **byte-identical on Vulkan and GL** (the CI readback backends).
- **Wasm & WebGL2 Discipline:** `#![forbid(unsafe_code)]`, `naga` `#version 300 es` + GLSL ES builtin deny-list validation, `wasm32-unknown-unknown` & `wasm32-wasip1` checks, reported `.wasm` size delta, and headless-browser WebGL2 smoke tests on `M2` and `M7`.
- **Downstream Game Pin:** Clean downstream game workspace build check on every landing.

### Slice 1 Milestones (`M1`–`M9`)
| Milestone | Scope | Exit Gate |
|---|---|---|
| **`M1` (Current)** | `world_space` `det = -1` reflection & `quat_xyh_to_yup` + power-of-two `PixelsPerMeter`; GPU-free `crates/engine_mesh` (`Vertex3d`, MikkTSpace primitives, `[0, 1]`-depth `Projection3d` & `Frustum3d`, `.glb`-with-PNG parser & typed errors, `is_mirrored_winding`). | Native + `wasm32-wasip1` + `wasm32-unknown-unknown` tests pass, `0 B` 2D wasm delta, downstream game workspace builds cleanly, and a deterministic CPU-rasterized PNG proves all primitives + `.glb` fixture in both `Perspective` and `2.5D Oblique` projections with NDC `Ccw` winding pinned. |
| **`M2`** | First GPU 3D light in `PixelArtSceneTarget` (`Depth24Plus` at `1x`) under `engine_render/mesh3d`, consuming `DirectionalLight` + `SkyLight` driven by a showcase sun arc; desktop + browser example (including headless WebGL2 smoke). | Vulkan & GL 2D byte-identity off-pin passes, 3D Z-occlusion golden passes, and a dawn-to-dusk rendered strip is posted. |
| **`M3`** | GPU `.glb` multi-node instantiation with self-made `.glb` fixtures, local-before-hierarchy `PreviousTransform` interpolation fix (`extract.rs:286-293`), CPU mipmapped `Rgba8UnormSrgb` / linear textures, and `FrontFace::Cw` mirrored-node pipeline variant. | Goldens pass for interpolated child motion and negative-scale mirrored glTF nodes. |
| **`M4`** | Stabilized directional shadow mapping (`Depth24Plus` + `sampler_comparison`): 1 square cascade first, then 2 texel-snapped square cascades (`shadow3d.wgsl`) + 3×3 PCF. | Shadow projection golden + zero-swimming texel-snap stability test under continuous camera motion. |
| **`M5`** | Reused `SpotLight` + `PointLight2d + LightHeight` in 3D (up to 32 frustum-culled local lights), emissive feeding `PostBloom`, and both `StandardMaterial3d` shading models (`Pbr` and `StylizedBanded`, per owner ruling `#1921`) side-by-side. | Multi-light attenuation, normal-map, `Pbr` vs `StylizedBanded`, and emissive-bloom goldens pass on Vulkan & GL. |
| **`M6`** | Procedural sky dome (`sky3d.wgsl`) and analytical 3D exponential height fog driven by `WorldClock` and `Environment::weather().fog_density`. | Dawn -> Noon -> Dusk -> Night + fog-density visual strip & golden pins. |
| **`M7`** | `RenderResolution3d::Native` route (`PostTarget` MSAA resolve, `CompositeUpscale` skip/alpha-overlay, `PostView3d` native bloom, `RENDER_ATTACHMENT`-only MSAA depth `Discard`) runtime-selectable alongside `PixelArtSceneTarget` (per owner ruling `#1921`). | Headless-browser WebGL2 smoke test passes in both `PixelArtSceneTarget` and `Native` (1x & 4x MSAA) modes + Lavapipe goldens. |
| **`M8`** | Weather-reactive surface modifiers (`wetness`, `snow_cover`) and stateless camera-wrapped 3D precipitation (`precip3d.wgsl`), built on shared `T-137 P5` atmosphere rules. | Shared 2D/3D weather state parity tests + rain/wet & snow accumulation visual strip. |
| **`M9`** | Interactive `showcase_3d` controls (live `Pbr <-> StylizedBanded` and `PixelArtSceneTarget <-> Native` side-by-side comparison toggles), `--capture-strip` PNG contact-sheet output, and external `ffmpeg` MP4 showcase capture. | Owner-reviewed showcase strip & clip uploaded to CollabMCP. |

---

## 7. Owner Rulings (`#1921`, 2026-12-07)

1. **Resolution & Shading Scope — Build BOTH Side-by-Side:** Ship **both** resolution paths (`RenderResolution3d::PixelArtSceneTarget` in `M2` and `RenderResolution3d::Native` in `M7`, runtime-selectable) and **both** surface shading models (`ShadingModel3d::Pbr` clean stylized PBR and `ShadingModel3d::StylizedBanded` cel/toon-banded on `StandardMaterial3d`) so they can be compared side-by-side in a real rendered 3D scene.
2. **Track Ordering — Start 3D Now in Parallel:** Proceed with Phase 2 3D immediately rather than waiting for 2D lighting (`T-136`) to finish first, coordinating shared `Opaque3d`, `renderer.rs`, and lighting code across serialized lock windows gated by this ADR's review (`#1916` / `#1917`).
3. **WebGL2 / Browser Baseline From Day One:** Keep the 3D foundation strictly WebGL2-safe (`16`-byte uniform buffers, instanced vertex streams, `RENDER_ATTACHMENT`-only MSAA depth with `Discard`, headless-browser WebGL2 smoke gates) from the start, calibrating quality/tier budgets once real 3D scenes are running and measured.

## Consequences

- **Positive:** Resolves the `(X, Y, H) <-> Y-up` reflection math (`det = -1`) rigorously, prevents a guaranteed `wasm32` WebGL2 `glow` MSAA depth panic before any GPU code lands, keeps `engine_mesh` 100% GPU-free (`0 B` 2D wasm bloat), unifies 2D and 3D on one light model and game-owned sun arc, and stages `M1`–`M9` into reviewable, golden-pinned increments.
- **Trade-offs:** Restricting `M1`/`M3` to self-contained `.glb` with embedded PNG avoids adding JPEG/URI sub-asset complexity until `AssetServer` gains multi-asset bundle loading; unclustered WebGL2 uniform buffers cap local 3D lights at `32` per draw until froxel/tiled culling lands post-Slice 1.
