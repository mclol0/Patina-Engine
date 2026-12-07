# ADR-0010: Phase 2 3D Rendering Pipeline — `engine_mesh`, Unified Light Model, and Incremental `M1`–`M9` Delivery

- **Status:** Proposed groundwork pending clearance (owner & reviewer gate required before fast-forwarding onto `main` or locking `crates/engine_render/src/{renderer,phases}.rs` and shared lighting files)
- **Amends:**
  - **ADR-0002 §2 & §4** (`0002-renderer-structure-pixel-perfect-and-3d-path.md:24-28, 35-39`): §2 kept all textures raw `Rgba8Unorm` with `FilterMode::Nearest`; under `mesh3d`, 3D base-colour and emissive textures use CPU-mipmapped `Rgba8UnormSrgb` views with trilinear filtering while 2D sprite sheets, palettes, `SceneTarget`, and `UiTarget` stay raw `Rgba8Unorm`. §4 (`:35-39`) splits GPU-free mesh/glTF/projection math into `crates/engine_mesh` and gates GPU passes behind `engine_render`'s `mesh3d` feature across both `PixelArtSceneTarget` and `Native` routes.
  - **ADR-0006 §2 & §7** (`0006-look-stack.md:17-20, 40-41`): §2 evaluated native post effects strictly per 2D art texel via `PostView`; `M7` (`Native` 3D) adds a native-pixel `PostView3d` / `fs_bloom_bright_native` path when `Camera3d` owns the frame without a 2D `SceneTarget` grid. §7 fused 2D screen-plane fog into `PostFog` (`post_resolve`); when `Camera3d` is active, 3D world-space height fog (`M6`) runs per 3D fragment and `PostResolve` leaves 2D plane fog off (`FOG_OFF`).
  - **ADR-0007 §2, §8 & §11** (`0007-lighting-v1.md:29-50, 95-100, 122-124`): defines `ShadingModel3d::StylizedBanded` directly from §2's wrapped-diffuse and `Band_s` equation; amends §8 (`:97`) so `Opaque3d` executes `Camera3d` 3D passes in True 3D mode (while keeping L10 oblique `Mesh3d` draws inside `World2d` when `Camera2d` is active); amends §11 (`:122`) under `mesh3d` in `M4` to permit WebGL2-safe `Depth24Plus` + `sampler_comparison` directional shadow maps for 3D while 2D v1 pipelines remain comparison-sampler-free. Sequenced with the `T-136` lighting track (`L4`/`L10`) via `@muse`.
  - **ADR-0008 §1** (`0008-world-space-clock-environment.md:18-27`): §1 reserved `Transform.position.z` for 2D draw-order depth (`DEPTH_RANGE`, never `H`). For `Mesh3d` and `Camera3d` entities only, `Transform` is right-handed Y-up metres `(x = east, y = height, z = south)`, bridged to 2D `(X, Y, H)` world pixels via `PixelsPerMeter` and the `det = -1` `XYH_YUP_REFLECTION_MATRIX`. 2D `Sprite` and `Camera2d` entities keep `ADR-0008 §1` unchanged.
  - **ADR-0009 Deferred** (`0009-camera-rig.md:153`): **begins** the perspective-eye and 3D projection architecture deferred by `ADR-0009`.
  - **`RenderPhase::resolution()`** (`crates/engine_render/src/phases.rs:97-101`): keeps `const fn resolution(self)` returning `PhaseResolution::Internal` for `const` callers and adds mode-aware resolution reporting in `M7` (`Internal` for `PixelArtSceneTarget`, `Native` for `Native`).
- **Date:** 2026-12-07

---

## 1. Context & Ground-Truth Audit (`f832c5c7`)

Auditing `engine` at `f832c5c7` establishes the exact baseline constraints:

1. **Transforms & Shared 2D Extract (`engine_core`, `engine_ecs`, `engine_render`):**
   - `Transform { position: Vec3, rotation: Quat, scale: Vec3 }`, `PreviousTransform`, and `GlobalTransform(Mat4)` exist today.
   - *Gap (`crates/engine_render/src/extract.rs:274-296`):* `extract_sprites` interpolates only root translations (`m.w_axis += delta.extend(0.0)`). Because 2D sprite goldens share `extract.rs:274-296`, changing it globally would break the 2D byte-identity gate. Multi-node 3D interpolation in `M3` must therefore be **scoped strictly to `Mesh3d` / `Camera3d` hierarchies** inside 3D extraction (interpolating local `(PreviousTransform, Transform)` at `Time::fixed_alpha()` before propagating down `Parent` chains) without touching 2D sprite extraction.
2. **World Space, Clock & Environment (`ADR-0008`, `engine_core`):**
   - `world_space` defines `(X = east, Y = south/screen-down, H = height/up)`, `WorldClock` (`i64` day + `f64` seconds), and `Environment` (`ClockSnapshot` + `WeatherState`).
   - Per `ADR-0008 §8` (`0008-world-space-clock-environment.md:83`), **games own their sun arc and weather presets**; the engine provides coordinate bridges and generic defaults only.
3. **Render Phases, Targets & Composite (`engine_render`):**
   - `RenderPhase::Opaque3d` (`crates/engine_render/src/phases.rs:24-26, 97-101, 115-125`) is reserved at index `0` (`is_implemented() == false`).
   - `begin_world_2d_pass` (`crates/engine_render/src/renderer.rs:122-156`) clears `SceneTarget` colour (`LoadOp::Clear`) and depth (`LoadOp::Clear(1.0)`) and discards depth (`StoreOp::Discard`); 2D sprite pipelines (`crates/engine_render/src/sprite_batch.rs:641`) draw with `depth_compare: Always` and `depth_write_enabled: false`.
   - `SceneTarget`'s `Depth24Plus` attachment (`crates/engine_render/src/scene_target.rs:141-150`) has `TextureUsages::RENDER_ATTACHMENT` only.
   - `CompositePass` (`crates/engine_render/src/composite.rs:177-181, 327`, `crates/engine_render/src/renderer.rs:634-642`) clears its destination (`PostTarget` or swapchain surface) with `LoadOp::Clear`, uses `blend: None`, and writes `alpha = 1.0` with opaque letterbox bars everywhere.
4. **Lighting & Colour Stack (`ADR-0006`, `ADR-0007` L1):**
   - `engine_render::lighting` defines `DirectionalLight`, `SkyLight`, `SpotLight` (`crates/engine_render/src/lighting/components.rs:247-262`), `PointLight2d`, `LightHeight`, and `LightGlow`, while `extract_lighting` (`crates/engine_render/src/lighting/extract.rs:171-176`) returns early when the 2D `LightingTier` is `Off`.
   - `PostTarget` is LDR `Rgba8Unorm` holding raw sRGB-encoded bytes (`crates/engine_render/src/post.rs:49`); `fs_bloom_bright` (`crates/engine_render/src/shaders/bloom.wgsl:21-35`) samples one pixel per 2D `SceneTarget` texel; `upload_texture` (`crates/engine_render/src/sprite_batch.rs:579-588`) uploads `mip_level_count: 1` raw `Rgba8Unorm` textures.

---

## 2. Coordinate Space, Reflection Algebra (`det = -1`) & Oblique Foreshortening

### 2.1 Handedness Reflection Between 2D `(X, Y, H)` and 3D Right-Handed Y-Up
- All 3D meshes (`MeshAsset`, `Mesh3d`) and `Camera3d` use **glTF 2.0 native right-handed Y-up** coordinates `(x = east, y = up/height, z = south/toward-viewer, -z = forward/north)` in **metres** (`1.0 unit = 1.0 m`), with counter-clockwise front faces (`wgpu::FrontFace::Ccw`) and WebGPU `[0, 1]` clip depth (`Mat4::perspective_rh` / `Mat4::orthographic_rh`).
- `ADR-0008`'s 2D lighting space `(X = east, Y = south/screen-down, H = height/up)` is **left-handed**, so `xyh_to_yup(X, Y, H) = (X, H, Y)` and `yup_to_xyh(x, y, z) = (x, z, y)` correspond to the symmetric reflection matrix:
  ```text
      [ 1  0  0 ]
  P = [ 0  0  1 ],   det(P) = -1,   P^-1 = P^T = P
      [ 0  1  0 ]
  ```

### 2.2 Consequences Enforced in Code (`world_space` & `engine_mesh`)
1. **No Cross Products or TBN Construction in `(X, Y, H)`:** Cross products, surface normals, and **MikkTSpace** tangent frames (`B = (N × T.xyz) * T.w`) are authored, generated, and transformed **exclusively in right-handed Y-up space**.
2. **Quaternion Conjugation Across `P`:** Converting a rotation `R` across `P` (`R_yup = P * R_xyh * P`) both swaps `(y <-> z)` and negates the pseudovector axis sign:
   - `quat_xyh_to_yup(q) = Quat::from_xyzw(-q.x, -q.z, -q.y, q.w)`
   - `quat_yup_to_xyh(q) = Quat::from_xyzw(-q.x, -q.z, -q.y, q.w)`
3. **Why `FrontFace::Ccw` Holds in Both Projections & Mode 2's `sqrt(2)` Vertical Scale:**
   - **Mode 1 (`Projection3d::Perspective` / `Orthographic` in Y-up, Plate A):** Right-handed Y-up view + right-handed `[0, 1]` projection preserves `Ccw` front-face winding in NDC (`signed_area_ndc > 0`).
   - **Mode 2 (`SceneView::view_proj_oblique` in `ADR-0007` L10 2.5D hybrid, `crates/engine_render/src/math.rs:293-409`, Plate B):** Mapping Y-up `(x, y, z)` to `(X, Y, H) = (x, z, y)` applies one reflection (`det(P) = -1`), and `SceneView::view_proj_oblique` flips screen-down `+Y` to clip-up `+Y` (`-2.0 * z / size.y` at `math.rs:352`), applying a second reflection (`det = -1`). Their composition preserves planar orientation `(-1) * (-1) = +1`, keeping front-facing Y-up `Ccw` triangles **`Ccw` in NDC in both Mode 1 and Mode 2**.
   - **Mode 2 `sqrt(2)` Vertical Stretch Preview:** Because `view_proj_oblique` maps `plane_y = Y - H` (`1:1` pixel displacement per world pixel of `+Y` ground depth and `1:1` per world pixel of `+H` height, rather than `cos(45°) = 1/sqrt(2)` foreshortening), unscaled 3D assets exhibit a `sqrt(2)` vertical stretch relative to a 45° true orthographic camera. `M1` renders Plate B (`Mode 2`) directly alongside Plate A (`Mode 1`) so the owner can inspect the `sqrt(2)` oblique proportion before 2.5D hybrid mesh assets are authored.
4. **Power-of-Two `PixelsPerMeter` Bridge Resource:**
   - `Transform` on `Mesh3d` and `Camera3d` entities is always in **Y-up metres**.
   - `engine_core::world_space::PixelsPerMeter` (`NonZeroU32`, validated `is_power_of_two()`, default `32`; `16`-px tile games configure `PixelsPerMeter::new(16)`) scales 3D metres to 2.5D world pixels losslessly.

---

## 3. Crate Split, Primitives, `.glb` Hard Caps & `StandardMaterial3d`

### 3.1 GPU-Free `crates/engine_mesh` + Optional `mesh3d` GPU Feature
- **`crates/engine_mesh` (`#![forbid(unsafe_code)]`, `0` new workspace dependencies, no `wgpu`):**
  - Owns `Vertex3d` (`64 B`), `MeshInstanceGpu` (`128 B`: `model_col0..3` + inverse-transpose `normal_col0..2` with `det_sign` in `normal_col0.w` + linear `tint_rgba`, `5 + 8 = 13 <= 16` WebGL2 attributes, `0` storage buffers), `IndexBuffer3d` (`U16`/`U32`), `SubMesh3d`, `Aabb3d`, `BoundingSphere3d`, `MeshAsset`, `Mesh3d`, and `StandardMaterial3d` (`MaterialUniform3d`, `96 B`; premature `M8` weather fields omitted until `T-137 P5` atmosphere rules settle).
  - Owns 8 MikkTSpace procedural primitives (`box_mesh`, `uv_sphere`, `icosphere` with unwrapped `u = 0/1` seam & per-sector pole UVs, `capsule`, `cylinder`, `torus` with non-mirrored `T.w = +1.0` UV chart, `plane`, `subdivided_grid`), `[0, 1]`-depth `Projection3d` & `Frustum3d`, bit-exact `oblique_view_proj_xyh`, and `.glb` decoding.
- **Zero 2D Wasm Bloat:** GPU pipelines in `M2+` sit behind `engine_render/mesh3d` (`engine` feature `mesh3d = ["dep:engine_mesh", "engine_render/mesh3d"]`, off by default for 2D builds). Every milestone pins `+0 B` 2D wasm delta.

### 3.2 Hard-Capped Iterative `.glb`-with-PNG Loader & Mirrored `FrontFace::Cw` Variant
- Targets self-contained binary `.glb` with embedded `image/png` textures (`AssetServer::load_with_decoder` at `crates/engine_assets/src/lib.rs:743-751` is single-asset). JPEG/WebP/KTX2 return `GltfError::UnsupportedImageMime`; external file URIs return `GltfError::ExternalUriUnsupported`.
- **Untrusted-Input Resource Caps (`GltfError::LimitExceeded`):**
  - `validate_png_ihdr_limits` inspects the 8-byte PNG signature + 13-byte `IHDR` header *before* `png::Decoder` allocates, enforcing `MAX_GLTF_IMAGE_DIMENSION = 4,096` (`64 MiB` per RGBA image, `128 MiB` cumulative).
  - `propagate_nodes_iterative` uses an explicit heap work-stack (zero call-stack recursion) enforcing `MAX_GLTF_NODES = 4,096`, `MAX_GLTF_HIERARCHY_DEPTH = 256`, and 3-colour cycle rejection (`GltfError::NodeCycle`).
  - Primitive/buffer caps enforce `MAX_GLTF_JSON_BYTES = 16 MiB`, `MAX_GLTF_BUFFER_BYTES = 128 MiB`, `MAX_GLTF_VERTICES_PER_PRIMITIVE = 1,000,000`, and `MAX_GLTF_INDICES_PER_PRIMITIVE = 3,000,000`.
- **Mirrored glTF Nodes (`FrontFace::Cw`):** Nodes with `is_mirrored_winding(world_matrix)` (`det(M_3x3) < 0.0`) route to a twin `wgpu::FrontFace::Cw` pipeline variant in `M3` while multiplying `tangent.w` by `sign(det)`.

### 3.3 Exact `ShadingModel3d::StylizedBanded` Definition (`ADR-0007` §2 Continuity)
`StandardMaterial3d` supports both `ShadingModel3d::Pbr` (Cook-Torrance GGX + Schlick Fresnel + hemisphere `SkyLight`) and `ShadingModel3d::StylizedBanded { bands, wrap, rim_strength }`, where `StylizedBanded` evaluates `ADR-0007` §2's exact wrapped-diffuse and ceiling-quantized band formula (`0007-lighting-v1.md:37-46`):
```text
wrap(x)   = clamp((x + w) / (1 + w), 0, 1)
Band_s(x) = ceil(x * s) / s,                  where s = max(bands, 1)
Sky(N)    = mix(ground_bounce, sky, 0.5 + 0.5 * N.y) * sky_intensity
E_env     = Σ_k C_k * I_k * v_k * Band_s(wrap(N · L_k)) + Sky(N) * (1 - ao_t)
E         = E_env + Σ_j C_j * I_j * atten_j * cone_j * Band_s(wrap(N · l_j))
```
augmented in 3D only by an optional view-grazing Fresnel rim term `rim_strength * pow(clamp(1 - N · V, 0, 1), 3)` (`0.0` when `rim_strength == 0.0`).

---

## 4. Target Frame Graphs (`Route A` vs `Route B`) & WebGL2 MSAA Safety

### 4.1 Route A — Low-Resolution `SceneTarget` (`M2`–`M6`)
Route A covers two distinct camera ownership modes without ambiguity:

1. **Sub-Mode A1 — 2.5D Hybrid (`Camera2d` active, `ADR-0007` L10):**
   - **Owner & Composite Shift:** `Camera2d` (driven by `CameraRig` when present) owns `SceneView` (`target_origin_texels` snapped to whole texels) and `CompositeUpscale`'s sub-pixel `shift = sub_pixel_shift(view.snap.frac, texel_upscale)`.
   - **Depth & Draw Order:** `Opaque3d` records light-space prepasses only (`ADR-0007` §8). `World2d` clears `SceneTarget` colour and clears `Depth24Plus` to `1.0`:
     - Ground/receiver 2D sprite batches draw first via `SceneView::view_proj` (`depth_compare: Always`, `depth_write_enabled: false`, `sprite_batch.rs:641`).
     - L10 `Mesh3d` batches draw after ground batches via `SceneView::view_proj_oblique` (`oblique_view_proj_yup_meters`) with `depth_compare: LessEqual` and `depth_write_enabled: true`.
     - `SpriteSpace::World3d` / depth-participating proxy sprites write `SceneView::oblique_depth(Y + H)` (`math.rs:393-396`) with `depth_compare: LessEqual`; standard 2D overlay sprites keep `SceneView::view_proj` without depth testing in layer order.
   - **Downstream Phases:** `LightingAndGrade` -> `CompositeUpscale` -> `PostLights`..`PostFog` -> `Ui` run in their existing slots.
2. **Sub-Mode A2 — Standalone Pixel-Art 3D (`Camera3d` with `RenderResolution3d::PixelArtSceneTarget`, no `Camera2d`):**
   - **Owner & Composite Shift:** `Camera3d` owns `SceneTarget` (sized to `plan.layout.scene_size()`). Because perspective projection has no uniform 2D screen-texel translation, `CompositeUpscale` runs with `shift = IVec2::ZERO` (`sub_texel_frac = Vec2::ZERO`).
   - **Depth & `World2d` Coexistence:** `Opaque3d` clears `SceneTarget` colour and `Depth24Plus` (`1.0`) and renders 3D geometry + sky at `1x`. If `ExtractedSprites` is empty, `World2d` is skipped; if 2D overlay sprites are present, `World2d` loads `SceneTarget` colour (`LoadOp::Load`) and draws them via `SceneView::view_proj` with `depth_compare: Always, depth_write_enabled: false` (painter's overlay, never depth-tested against perspective 3D depth).
   - **Downstream Phases:** `LightingAndGrade` -> `CompositeUpscale` -> `PostLights` (if any 2D glow lights exist) -> `PostBloom` -> `PostFog` -> `Ui`.

### 4.2 Route B — `RenderResolution3d::Native { scale_factor, msaa_samples }` (`M7`)
Today `CompositePass` (`composite.rs:177-181, 327`) uses `LoadOp::Clear`, `blend: None`, and writes `alpha = 1.0` with opaque bars. Route B therefore defines an explicit `PostTarget` + `OverlayComposite` frame graph:
1. When an active `Camera3d` selects `Native`, `Renderer` forces `PostTarget` active (`use_post = true`, native `output_size` `Rgba8Unorm` at `post.rs:49`).
2. `Opaque3d` renders directly into `PostTarget` (`msaa_samples == 1`) or into a cached `RENDER_ATTACHMENT`-only MSAA colour target with **`resolve_target: Some(post_target.view())`** (`msaa_samples == 4`), scissored to the layout's `visible_rect` when aspect-locked (bars come from pass clears).
3. **`World2d`, `OverlayComposite` & `PostLights`:**
   - **Pure 3D (`ExtractedSprites` empty):** `World2d`, `LightingAndGrade`, `CompositeUpscale`, and 2D `PostLights` are **all skipped** (`PostTarget` keeps the resolved 3D scene untouched; 2D screen-space radial lights never double-tint 3D geometry).
   - **3D + 2D Sprite Overlay (`ExtractedSprites` non-empty):** `World2d` clears `SceneTarget` to transparent `(0, 0, 0, 0)` accumulating premultiplied RGBA `(color: (SrcAlpha, OneMinusSrcAlpha), alpha: (One, OneMinusSrcAlpha))` (or straight-to-premultiplied in `OverlayComposite`); `LightingAndGrade` preserves `SceneTarget.a`; a dedicated **`OverlayComposite` pipeline** (`LoadOp::Load` on `PostTarget`, outputting `(0, 0, 0, 0)` outside `visible_rect`, `BlendState { color: (SrcFactor::One, DstFactor::OneMinusSrcAlpha, BlendOperation::Add), alpha: (SrcFactor::One, DstFactor::OneMinusSrcAlpha, BlendOperation::Add) }`) alpha-composites the integer-upscaled 2D layer over `PostTarget`. `PostLights` runs after `OverlayComposite` only when explicit 2D `LightGlow` halos are active.
4. `PostBloom` (`fs_bloom_bright_native`) -> `PostFog` (`PostResolve` with `FOG_OFF` for 2D plane fog + vignette + sRGB output rule) -> `Ui` -> `DebugOverlay` finish the frame.

### 4.3 Mandatory WebGL2 MSAA Attachment Rule (`glow` `panic!` Prevention)
- `wgpu-hal` (`gles/device.rs:1003-1013`) routes `sample_count > 1` depth textures with `TEXTURE_BINDING` to `tex_storage_2d_multisample`, which `glow 0.17` implements on `wasm32`/`web_sys` as `panic!` (`web_sys.rs:4307`) — uncaught by Linux `llvmpipe` (`GLES 3.2`).
- **Hard Invariants:**
  1. Every multisampled (`sample_count > 1`) colour and depth texture MUST use `TextureUsages::RENDER_ATTACHMENT` **only** (never `TEXTURE_BINDING` or `COPY_SRC`).
  2. Multisampled depth attachments MUST set `store: wgpu::StoreOp::Discard`.
  3. Readable depth (`TEXTURE_BINDING` / `COPY_SRC`) is restricted strictly to `sample_count == 1` targets.
  4. **Every GPU milestone (`M2`–`M9`)** runs a headless-browser WebGL2 runtime smoke test gate alongside `naga` `#version 300 es` validation and Lavapipe Vulkan/GL CI tests.

---

## 5. Single Light Model & 3D Colour / Texture Pipeline

### 5.1 One Light Model (`engine_render::lighting` Reuse + Game-Owned Sun Arc)
- 3D reuses `engine_render::lighting::{DirectionalLight, SkyLight, SpotLight, LightHeight, LightGlow}` (`lighting/components.rs:20-262`) and `PointLight2d + LightHeight`, converting `(X, Y, H)` light directions via `world_space::xyh_to_yup`.
- 3D light extraction triggers independently whenever a `Camera3d` or L10 `Mesh3d` is active without enabling unfinished 2D sprite-lighting tiers (`lighting/extract.rs:171-176`).
- Per `ADR-0008:83`, no sun arc lives in the engine; showcase/game code computes sun/moon vectors from `WorldClock` and writes `DirectionalLight` + `SkyLight`.

### 5.2 3D Colour Pipeline, sRGB Views & CPU Mipmaps
1. **Linear Shading -> Tone-Map -> sRGB Encode into LDR Targets:** 3D shaders shade and tone-map in linear RGB, then encode `linear_to_srgb` when writing into raw-sRGB `SceneTarget` (`scene_target.rs:62`) or `PostTarget` (`post.rs:49`).
2. **CPU Mipmaps & `Rgba8UnormSrgb` Base/Emissive Views:** Unlike `sprite_batch.rs:579-588`, the 3D uploader generates CPU mip chains and binds `Rgba8UnormSrgb` views for base-colour/emissive maps (`SRGB8_ALPHA8` hardware trilinear decode on WebGL2 and native) and linear `Rgba8Unorm` mipmapped views for metallic-roughness, normal, and occlusion maps.

---

## 6. Verification Contract & Incremental Milestones (`M1`–`M9`)

### Standing Gates on Every Milestone
- **Zero-Regression 2D Off-Pin:** When no `Camera3d` / `Mesh3d` is present, frames are **byte-identical on Vulkan and GL** (CI readback backends), and 2D `.wasm` binary size delta is `+0 B` when `mesh3d` is disabled.
- **Full Multi-Gate Receipt:** Commit-bound receipt covering `cargo fmt --check`, `clippy -D warnings` (native + `wasm32`), native tests, `wasm32-wasip1` tests, `wasm32-unknown-unknown` check, `+0 B` 2D wasm delta, and **headless-browser WebGL2 smoke tests on every GPU milestone (`M2`–`M9`)**.
- **Downstream Game Pin:** Verify downstream game workspace compatibility against the exact milestone commit SHA on every landing.

### Slice 1 Milestones (`M1`–`M9`)
| Milestone | Scope | Exit Gate |
|---|---|---|
| **`M1` (Current)** | `world_space` `det = -1` reflection & `quat_xyh_to_yup` + power-of-two `PixelsPerMeter`; GPU-free `crates/engine_mesh` (`Vertex3d`, `MeshInstanceGpu`, 8 MikkTSpace primitives with unwrapped icosphere seam & non-mirrored torus chart, `[0, 1]` `Projection3d` & `Frustum3d`, bit-exact `oblique_view_proj_xyh` parity, hard-capped iterative `.glb`-with-PNG loader + negative crash tests). | Full multi-gate receipt (fmt, clippy, native + `wasm32-wasip1` tests, `wasm32-unknown-unknown` check, `+0 B` 2D wasm delta), downstream game check, and CPU Z-buffered PNG proving all primitives + `.glb` in Plate A (`Perspective`) and Plate B (`2.5D Oblique`, showing `sqrt(2)` stretch) with 4-way order-independent depth-occlusion pins. |
| **`M2`** | First GPU 3D light in Route A2 (`PixelArtSceneTarget`, `Depth24Plus` `1x`) under `engine_render/mesh3d`, consuming `DirectionalLight` + `SkyLight` from a showcase sun arc; cross-crate `SceneView::view_proj_oblique == engine_mesh::oblique_view_proj_xyh` pin. | Vulkan & GL 2D byte-identity off-pin, 3D Z-occlusion golden, headless-browser WebGL2 smoke test, and dawn-to-dusk strip posted. |
| **`M3`** | GPU `.glb` multi-node instantiation, **`Mesh3d`-scoped** root-first `PreviousTransform` hierarchy interpolation (leaving `extract_sprites` `extract.rs:274-296` untouched), CPU mipmapped `Rgba8UnormSrgb`/linear textures, and `FrontFace::Cw` mirrored-node pipeline. | Interpolated child motion golden, mirrored-node golden, 2D byte-identity off-pin, and headless WebGL2 smoke test pass. |
| **`M4`** | Stabilized directional shadow mapping (`Depth24Plus` + `sampler_comparison`): 1 square cascade first, then 2 texel-snapped square cascades + 3×3 PCF. | Shadow golden, zero-swimming camera-motion stability pin, and headless WebGL2 smoke test pass. |
| **`M5`** | Reused `SpotLight` + `PointLight2d + LightHeight` in 3D (<= 32 local lights), emissive into `PostBloom`, and both `Pbr` and `ADR-0007`-exact `StylizedBanded` models side-by-side (`#1921`). | Multi-light, normal-map, `Pbr` vs `StylizedBanded`, emissive-bloom goldens, and headless WebGL2 smoke test pass. |
| **`M6`** | Procedural sky dome and analytical 3D exponential height fog driven by `WorldClock` and `Environment::weather().fog_density` (`PostResolve` 2D fog disabled). | Dawn -> Noon -> Dusk -> Night + fog strip, goldens, and headless WebGL2 smoke test pass. |
| **`M7`** | Route B `RenderResolution3d::Native` (`PostTarget` MSAA resolve, `OverlayComposite` `(One, OneMinusSrcAlpha)` premultiplied blend / empty-`World2d` skip, `PostView3d` native bloom, `RENDER_ATTACHMENT`-only MSAA depth `Discard`). | Headless-browser WebGL2 smoke test in both `PixelArtSceneTarget` and `Native` (`1x` & `4x` MSAA) + Lavapipe goldens pass. |
| **`M8`** | Weather-reactive material modifiers (`wetness`, `snow_cover`) and stateless camera-wrapped 3D precipitation, introduced only after shared `T-137 P5` atmosphere rules settle. | Shared 2D/3D weather parity tests, rain/snow visual strip, and headless WebGL2 smoke test pass. |
| **`M9`** | Interactive `showcase_3d` controls (`Pbr <-> StylizedBanded` and `PixelArtSceneTarget <-> Native` live comparison), `--capture-strip` PNG output, and external `ffmpeg` MP4 capture. | Headless WebGL2 smoke test + owner-reviewed showcase strip & clip uploaded to CollabMCP. |

---

## 7. Owner Rulings (`#1921`, 2026-12-07)

1. **Resolution & Shading Scope — Build BOTH Side-by-Side:** Ship **both** resolution routes (`PixelArtSceneTarget` in `M2` and `Native` in `M7`, runtime-selectable) and **both** surface shading models (`Pbr` and `ADR-0007`-aligned `StylizedBanded`) for side-by-side comparison in a real scene.
2. **Track Ordering — Start 3D Now in Parallel:** Proceed with Phase 2 3D in parallel with 2D lighting (`T-136`), coordinating shared `Opaque3d`, `renderer.rs`, and lighting code across serialized lock windows gated by this ADR's clearance (`#1916` / `#1917` / `#1940`).
3. **WebGL2 / Browser Baseline From Day One:** Keep the 3D foundation strictly WebGL2-safe from the start with headless-browser WebGL2 smoke verification on every GPU milestone (`M2`–`M9`).

## Consequences

- **Positive:** Closes both `.glb` untrusted-input resource attacks (stack-overflow node chains and multi-GB PNG `IHDR` bombs) in `M1`, removes premature `M8` weather coupling, eliminates icosphere UV seam tearing and torus UV chart mirroring, defines conflict-free Route A (`A1`/`A2`) and Route B (`OverlayComposite`) frame graphs, preserves 2D sprite extraction byte-identity in `M3`, and enforces WebGL2 browser smoke gates on every GPU milestone.
- **Trade-offs:** Scoping `M3`'s root-first hierarchy interpolation to `Mesh3d`/`Camera3d` avoids invalidating existing 2D sprite goldens at the cost of a small dedicated 3D hierarchy transform pass during extract.
