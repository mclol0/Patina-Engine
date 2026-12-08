# ADR-0010: Phase 2 3D Rendering Pipeline — `engine_mesh`, Unified Light Model, and Incremental `M1`–`M9` Delivery

- **Status:** Accepted (`M1` landed on `main` at `a5530c7b`, `M2` landed on `main` at `0076b861`; `M3`–`M9` delivered incrementally behind per-milestone review gates)
- **Amends:**
  - **ADR-0002 §2 & §4** (`0002-renderer-structure-pixel-perfect-and-3d-path.md:24-28, 35-39`): §2 kept all textures raw `Rgba8Unorm` with `FilterMode::Nearest`; under `mesh3d`, 3D base-colour and emissive textures use CPU-mipmapped `Rgba8UnormSrgb` views with trilinear filtering while 2D sprite sheets, palettes, `SceneTarget`, and `UiTarget` stay raw `Rgba8Unorm`. §4 (`:35-39`) splits GPU-free mesh/glTF/projection math into `crates/engine_mesh` and gates GPU passes behind `engine_render`'s `mesh3d` feature across both `PixelArtSceneTarget` and `Native` routes.
  - **ADR-0006 §2, §4 & §7** (`0006-look-stack.md:17-20, 27-30, 40-41`): §2 evaluated native post effects strictly per 2D art texel via `PostView`; `M7` (`Native` 3D) adds a native-pixel `PostView3d` / `fs_bloom_bright_native` path when `Camera3d` owns the frame without a 2D `SceneTarget` grid. §4 (`:27-30`) graded `SceneTarget` before `CompositeUpscale`; in Route B (`Native` 3D + 2D overlay), `LightingAndGrade` is skipped on transparent `SceneTarget` (avoiding `LUT(0)` tinting transparent texels, `grade.wgsl:69-85`), and `OverlayComposite` plus post-overlay `PostTarget` 3D LUT grading execute inside the existing `RenderPhase::CompositeUpscale` phase slot (`RenderPhase::ORDERED` stays unchanged). §7 fused 2D screen-plane fog into `PostFog` (`post_resolve`); when `Camera3d` is active, 3D world-space height fog (`M6`) runs per 3D fragment and `PostResolve` leaves 2D plane fog off (`FOG_OFF`).
  - **ADR-0007 §2, §8 & §11** (`0007-lighting-v1.md:29-50, 95-100, 122-124`): defines `ShadingModel3d::StylizedBanded` directly from §2's wrapped-diffuse, `g * light_band`, and `E_ref` reference-ratio equation (`:37-46`); keeps `RenderPhase::ORDERED` (`:96`, `phases.rs:54-67`) unchanged while amending §8 (`:97`) so `Opaque3d` executes `Camera3d` 3D passes in True 3D mode (keeping L10 oblique `Mesh3d` draws inside `World2d` when only `Camera2d` is present); amends §11 (`:122`) under `mesh3d` in `M4` to permit WebGL2-safe `Depth24Plus` + `sampler_comparison` directional shadow maps for 3D while 2D v1 pipelines remain comparison-sampler-free. Sequenced with the `T-136` lighting track (`L4`/`L10`) via `@muse`.
  - **ADR-0008 §1** (`0008-world-space-clock-environment.md:18-27`): §1 reserved `Transform.position.z` for 2D draw-order depth (`DEPTH_RANGE`, never `H`). For `Mesh3d` and `Camera3d` entities only, `Transform` is right-handed Y-up metres `(x = east, y = height, z = south)`, bridged to 2D `(X, Y, H)` world pixels via `PixelsPerMeter` and the `det = -1` `XYH_YUP_REFLECTION_MATRIX`. 2D `Sprite` and `Camera2d` entities keep `ADR-0008 §1` unchanged.
  - **ADR-0009 Deferred** (`0009-camera-rig.md:153`): **begins** the perspective-eye and 3D projection architecture deferred by `ADR-0009`.
  - **`RenderPhase::resolution()`** (`crates/engine_render/src/phases.rs:97-101`): keeps `RenderPhase::ORDERED` and `const fn resolution(self)` returning `PhaseResolution::Internal` for `const` callers, marks `RenderPhase::Opaque3d` implemented when `mesh3d` is enabled, and adds mode-aware resolution reporting in `M7` (`Internal` for `PixelArtSceneTarget`, `Native` for `Native`).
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
   - `RenderPhase::Opaque3d` (`crates/engine_render/src/phases.rs:24-26, 54-67, 97-101, 115-125`) sits at index `0` of the fixed 12-phase `RenderPhase::ORDERED` table.
   - `begin_world_2d_pass` (`crates/engine_render/src/renderer.rs:122-156`) clears `SceneTarget` colour (`LoadOp::Clear`) and depth (`LoadOp::Clear(1.0)`) and discards depth (`StoreOp::Discard`); 2D sprite pipelines (`crates/engine_render/src/sprite_batch.rs:641`) draw with `depth_compare: Always` and `depth_write_enabled: false`.
   - `ViewportLayout::scene_size()` (`crates/engine_render/src/math.rs:96-100`) returns the interior `W*D × H*D` scene resolution, while `ViewportLayout::scene_target_size()` (`math.rs:111-114`, `SceneView::target_size()` at `math.rs:323-325`, `SceneTarget::size()` at `scene_target.rs:78-80, 124-150`) allocates `(W*D + 2) × (H*D + 2)` texels (1-texel border margin around the inner `W*D × H*D` view at offset `(1, 1)`), with its `Depth24Plus` attachment set to `TextureUsages::RENDER_ATTACHMENT` only.
   - `CompositePass` (`crates/engine_render/src/composite.rs:177-181, 327`, `crates/engine_render/src/renderer.rs:634-642`) clears its destination (`PostTarget` or swapchain surface) with `LoadOp::Clear`, uses `blend: None`, and writes `alpha = 1.0` with opaque letterbox bars everywhere; `GradePass` (`crates/engine_render/src/shaders/grade.wgsl:69-85`) maps `(0, 0, 0)` RGB through `LUT(0)`.
4. **Lighting & Colour Stack (`ADR-0006`, `ADR-0007` L1):**
   - `engine_render::lighting` defines `DirectionalLight`, `SkyLight`, `LightReference`, `SpotLight` (`crates/engine_render/src/lighting/components.rs:20-262`), `PointLight2d`, `LightHeight`, and `LightGlow`, while `extract_lighting` (`crates/engine_render/src/lighting/extract.rs:171-176`) returns early when the 2D `LightingTier` is `Off`.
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

## 3. Crate Split, Primitives, `.glb` Trust Scope & `StandardMaterial3d`

### 3.1 GPU-Free `crates/engine_mesh` + Optional `mesh3d` GPU Feature
- **`crates/engine_mesh` (`#![forbid(unsafe_code)]`, `0` new workspace dependencies, no `wgpu`):**
  - Owns `Vertex3d` (`64 B`), `MeshInstanceGpu` (`128 B`: `model_col0..3` + inverse-transpose `normal_col0..2` with `det_sign` in `normal_col0.w` + linear `tint_rgba`, `5 + 8 = 13 <= 16` WebGL2 attributes, `0` storage buffers, `0` non-zero `base_instance`/`base_vertex` draws), `IndexBuffer3d` (`U16`/`U32`), `SubMesh3d`, `Aabb3d`, `BoundingSphere3d`, `MeshAsset`, `Mesh3d`, and `StandardMaterial3d` (`MaterialUniform3d`, `96 B`; `M8` weather fields omitted until `T-137 P5` atmosphere rules settle).
  - Owns 8 MikkTSpace procedural primitives (`box_mesh`, `uv_sphere`, `icosphere` with unwrapped `u = 0/1` seam & per-sector pole UVs, `capsule`, `cylinder`, `torus` with non-mirrored `T.w = +1.0` UV chart, `plane`, `subdivided_grid`), `[0, 1]`-depth `Projection3d` & `Frustum3d`, `oblique_view_proj_xyh` (pinned bit-for-bit against `engine_render::SceneView::view_proj_oblique` in `M2`), and `.glb` decoding.
- **Zero 2D Wasm Bloat:** GPU pipelines in `M2+` sit behind `engine_render/mesh3d` (`engine` feature `mesh3d = ["dep:engine_mesh", "render", "engine_render/mesh3d"]`, off by default for 2D builds). Every milestone pins `+0 B` 2D wasm delta.

### 3.2 Iterative `.glb`-with-PNG Loader (Untrusted-Input Cumulative Pre-Read Caps Completed in `M3`) & Mirrored `FrontFace::Cw` Variant
- Targets self-contained binary `.glb` with embedded `image/png` textures (`AssetServer::load_with_decoder` at `crates/engine_assets/src/lib.rs:743-751` is single-asset). JPEG/WebP/KTX2 return `GltfError::UnsupportedImageMime`; external file URIs return `GltfError::ExternalUriUnsupported`.
- **Untrusted-Input Pre-Allocation Caps (`M1` + `M3`):**
  - Container & hierarchy caps: `MAX_GLTF_JSON_BYTES = 16 MiB`, `MAX_GLTF_BUFFER_BYTES = 128 MiB`, `MAX_GLTF_IMAGES = 1,024`, `MAX_GLTF_MATERIALS = 2,048`, `MAX_GLTF_MESHES = 1,024`, `MAX_GLTF_PRIMITIVES_PER_MESH = 256`, per-primitive `1,000,000` vertices / `3,000,000` indices, and iterative heap-stack `propagate_nodes_iterative` at `MAX_GLTF_NODES = 4,096` and `MAX_GLTF_HIERARCHY_DEPTH = 256` with 3-colour `GltfError::NodeCycle` detection (`O(1)` OS call-stack usage).
  - **Document-Wide Pre-Read / Pre-Decode Amplification Defense (`M3`):** Before `png::Decoder` allocates pixels, a pre-decode `validate_png_ihdr_limits` pass over all `images[*]` enforces `<= 4,096×4,096`, `<= 64 MiB` per image, and `MAX_GLTF_TOTAL_IMAGE_BYTES = 128 MiB` cumulative RGBA across reused `bufferView`s. Before any vertex or index accessor slice is read or allocated, `validate_mesh_cumulative_budgets_pre_read` enforces `MAX_GLTF_TOTAL_PRIMITIVES = 2,048`, `MAX_GLTF_TOTAL_VERTICES = 2,000,000`, `MAX_GLTF_TOTAL_INDICES = 6,000,000`, and secondary-attribute count parity with `POSITION`, while node parsing enforces `MAX_GLTF_SCENE_SUBMESH_INSTANCES = 16,384` (pinned on both native and `wasm32-wasip1` by reused-accessor and reused-bufferView amplification negative tests).
- **Mirrored glTF Node Hierarchies (`FrontFace::Cw` vs `FrontFace::Ccw`):** Nodes with `is_mirrored_winding(world_matrix)` (`det(M_3x3) < 0.0`, odd reflection count) route to a twin `wgpu::FrontFace::Cw` pipeline variant while preserving outward `(M_3x3^-1)^T * N` normals and multiplying `tangent.w` by `sign(det)`; an even reflection count (e.g. mirrored child under mirrored parent, `det > 0.0`) restores `FrontFace::Ccw`.

### 3.3 Exact `ShadingModel3d::StylizedBanded` Definition (`ADR-0007` §2 Continuity)
`StandardMaterial3d` supports both `ShadingModel3d::Pbr` (punctual-calibrated Cook-Torrance GGX + Schlick Fresnel + hemisphere `SkyLight`) and `ShadingModel3d::StylizedBanded { bands, wrap, rim_strength }`. To match `ADR-0007`-lit 2D receivers (`0007-lighting-v1.md:37-46`, `lighting/cpu/shade.rs:141-150, 201-304`), `StylizedBanded` evaluates the `ADR-0007` §2 wrapped-diffuse, global lamp scale `g * light_band`, reference irradiance `E_ref` (`Sky_ref` summed first), ratio, and emissive stages:
```text
wrap_w(x) = clamp((x + w) / (1 + w), 0, 1)
Band_s(x) = ceil(x * s) / s,                                              // s = max(bands, 1)
Sky(N)    = mix(ground_bounce, sky, 0.5 + 0.5 * N.y) * sky_intensity      // N.y in Y-up == N.h
E_env     = Σ_k C_k * I_k * v_k * Band_s(wrap_w(N · L_k)) + Sky(N) * (1 - ao_t)
E         = E_env + Σ_j g * C_j * I_j * light_band(|P_j - P|, r_j, b_j) * cone_j * Band_s(wrap_w(N · l_j))
E_ref     = Sky_ref(N_ref) + Σ C_ref * I_ref * Band_{s_ref}(wrap_{w_ref}(N_ref · L_ref))
ratio     = min(E / (E_ref * exposure), max_gain)                         // Unlit: 1
lin       = a * max(ratio, e)                                             // untinted scalar emissive (or a * ratio + e_rgb for 3D HDR RGB emissive)
lin       = a * ratio * (1 - e_t) + G_t * luma709(a) * tint_u * e_t       // tinted emissive, e_t = clamp(e, 0, 1)
```
where:
- `g` is the global lamp scale (`LookSettings::lights.intensity`) and `light_band` is the radial distance quantizer over `b_j` steps (`0007-lighting-v1.md:38, 46`, `M5`);
- per `ADR-0007:45-46` and `LitMode::Absolute` (`lighting/components.rs:318`, `lighting/cpu/shade.rs:143-150, 262-267`), 3D meshes evaluate `E_ref` at `N_ref = +Y` (up-facing ground reference) using the rig's ground reference wrap `w_ref = LightingSettings::wrap` and `s_ref = LightingSettings::sun_bands` when `LightReference` is present (falling back to the material's `wrap` and `bands` if `LookSettings` is absent, and defaulting `E_ref = Vec3::ONE` when no `LightReference` resource is configured);
- when `rim_strength > 0.0`, the 3D view-grazing Fresnel rim highlight `rim_strength * pow(clamp(1 - N · V, 0, 1), 3)` lifts `E`, followed by `encode_srgb(lin)` into the raw-sRGB LDR target (§5.2).

---

## 4. Camera Precedence, Target Frame Graphs (`Route A` vs `Route B`) & WebGL2 MSAA Safety

### 4.0 Coexistence Precedence When `Camera2d` and `Camera3d` Are Both Present
1. **Active `Camera3d` Present (Wins Primary 3D Route):** The visible `Camera3d` with `Camera3d::active == true` and lowest `(order, Entity::to_bits())` selects the frame route from its `RenderResolution3d`:
   - `RenderResolution3d::PixelArtSceneTarget` -> **Route A2** (§4.1.2). The 2D camera selected by `find_camera` (`crates/engine_render/src/extract.rs:303-317`: lowest-`Entity` `Camera2d` component, else `Camera2d` resource, else `Camera2d::default()` at `Vec2::ZERO, zoom = 1`, mirrored by `renderer.rs:448-461` when `ExtractedView` is absent; `Camera2d` has no `active` field) drives only the optional `World2d` painter's-order 2D sprite overlay.
   - `RenderResolution3d::Native` -> **Route B** (§4.2). The `Camera2d` resolved by `extract.rs:303-317` drives the transparent `World2d` sprite overlay composited via `OverlayComposite`.
2. **No Active `Camera3d`, `Mesh3d` Entities Present:** `Camera2d` (`extract.rs:303-317`) selects **Route A1** (§4.1.1, `ADR-0007` L10 oblique 2.5D hybrid).
3. **No Active `Camera3d` and No `Mesh3d` Entities:** Pure 2D Off-Pin (zero 3D passes/allocations, byte-identical to today).

### 4.1 Route A — Low-Resolution `SceneTarget` (`M2`–`M6`)

1. **Sub-Mode A1 — 2.5D Hybrid (`Camera2d` Only + L10 `Mesh3d` Entities):**
   - **Owner, Viewport & Composite Shift:** `Camera2d` (driven by `CameraRig` when present) owns `SceneView` (`target_origin_texels` snapped to whole texels) and `CompositeUpscale`'s sub-pixel `shift = sub_pixel_shift(view.snap.frac, texel_upscale)`. Draws target the **full margined `plan.layout.scene_target_size() = (W*D + 2) × (H*D + 2)` `SceneTarget`** (`math.rs:111-114, 323-325`) so sub-pixel `shift` has valid 1-texel border samples on all edges.
   - **Layer Split, Depth Sharing & Upright Card Depth (`ADR-0007:71`):** `Opaque3d` records light-space prepasses only (`ADR-0007` §8). `World2d` clears `SceneTarget` colour and clears `Depth24Plus` to `1.0`:
     - Ground/below-actor receiver batches (`layer < look.settings.lighting.ground_layers_below`, defaulting to `RenderLayer::ACTORS` matching `shadows.receivers_below` at `renderer.rs:532-536` and `lighting/settings.rs:90-91`) draw first via `SceneView::view_proj` (`depth_compare: Always`, `depth_write_enabled: false`, `sprite_batch.rs:641`).
     - L10 `Mesh3d` batches draw after ground batches via `SceneView::view_proj_oblique` (`oblique_view_proj_yup_meters`) with `depth_compare: LessEqual` and `depth_write_enabled: true` (`false` for alpha-blended submeshes).
     - World-space Y-sorted actor/prop sprites (`ground_layers_below <= layer < unlit_from`): sprites with a 3D `LightProxy` write their reconstructed oblique proxy depth (`ADR-0007 §5`, `lighting/cpu/receive.rs:103-138`) after alpha discard. Sprites **without** a 3D proxy stand as upright cards on ground `Y_foot = foot_plane_y + base_h` (`ADR-0008:25`) with per-vertex/per-texel card height `H = base_h + max(0, foot_plane_y - texel_plane_y)` (`ADR-0007:71`, `lighting/cpu/receive.rs:103-105, 430`), giving oblique depth key **`depth_key = Y_foot + H = Y_foot + base_h + max(0, foot_plane_y - texel_plane_y)`** mapped through `SceneView::oblique_depth(depth_key)` (`math.rs:393-396`) with `depth_compare: LessEqual` and `depth_write_enabled: true` after alpha discard — ensuring a 3D mesh `d` px behind a sprite's foot never hides upper sprite texels while meshes in front occlude the sprite accurately. Layers `>= unlit_from` (VFX / screen overlays) keep `depth_write_enabled: false` (opting out to `depth_compare: Always` for screen overlays).
   - **Downstream Phases:** `LightingAndGrade` -> `CompositeUpscale` -> `PostLights`..`PostFog` -> `Ui` run in their existing slots.
2. **Sub-Mode A2 — Standalone Pixel-Art 3D (`Camera3d` with `RenderResolution3d::PixelArtSceneTarget`, `M2`):**
   - **Owner, Inner `(1, 1)` Viewport & Composite Shift:** `Camera3d` owns `SceneTarget`, whose interior logical size is `plan.layout.scene_size() = W*D × H*D` (`math.rs:96-100`) and whose allocated texture size is `plan.layout.scene_target_size() = (W*D + 2) × (H*D + 2)` (`math.rs:111-114`, `SceneTarget::size()`). `Opaque3d` clears the entire `(W*D + 2) × (H*D + 2)` `SceneTarget` colour (clearing the `1 px` margin ring) and `Depth24Plus` (`1.0`), then sets its render pass **viewport and scissor to the inner `W*D × H*D` region at texel offset `(1, 1)`** (matching `CompositeUpscale`'s unshifted `(1, 1)` sample origin and exact `W:H` aspect ratio), and `CompositeUpscale` runs with `shift = IVec2::ZERO` (`sub_texel_frac = Vec2::ZERO`).
   - **`World2d` Overlay Coexistence:** If `ExtractedSprites` has no draws, `World2d` is skipped. If 2D overlay sprites are present, `World2d` loads `SceneTarget` colour (`LoadOp::Load`) and projects them through the `Camera2d` resolved by `extract.rs:303-317` (falling back to `Camera2d::default()` at `Vec2::ZERO, zoom = 1` when no `Camera2d` entity or resource exists) via `SceneView::view_proj` with `depth_compare: Always, depth_write_enabled: false` (painter's overlay, never depth-tested against perspective 3D depth).
   - **Downstream Phases:** `LightingAndGrade` -> `CompositeUpscale` -> `PostLights` (if any 2D lights exist) -> `PostBloom` -> `PostFog` -> `Ui`.

### 4.2 Route B — `RenderResolution3d::Native { scale_factor, msaa_samples }` (`M7`)
Today `CompositePass` (`composite.rs:177-181, 327`) uses `LoadOp::Clear`, `blend: None`, and writes `alpha = 1.0` with opaque bars, while `GradePass` (`grade.wgsl:69-85`) maps RGB `(0, 0, 0)` to `LUT(0)` (which would tint transparent overlay texels and contaminate all 3D pixels). Route B keeps **`RenderPhase::ORDERED` (`ADR-0007:96`, `phases.rs:54-67`) completely unchanged** (adding zero `RenderPhase` enum variants) by running `OverlayComposite` and post-overlay `PostTarget` grading inside the existing `RenderPhase::CompositeUpscale` slot:
1. When an active `Camera3d` selects `Native`, `Renderer` forces `PostTarget` active (`use_post = true`, native `output_size` `Rgba8Unorm` at `post.rs:49`).
2. In `RenderPhase::Opaque3d`, 3D renders directly into `PostTarget` (`msaa_samples == 1`) or into a cached `RENDER_ATTACHMENT`-only MSAA colour target with **`resolve_target: Some(post_target.view())`** (`msaa_samples == 4`), scissored to the layout's `visible_rect` when aspect-locked (bars come from pass clears).
3. **`World2d`, `CompositeUpscale` (`OverlayComposite` + Post-Overlay Grade), & `PostLights`:**
   - **Pure 3D (`ExtractedSprites` empty):** `World2d`, `SceneTarget` `LightingAndGrade`, `SceneTarget` composite, and 2D `PostLights` are **all skipped** (`PostTarget` keeps the resolved 3D scene untouched; 2D screen-space radial lights never double-tint 3D geometry). If `LookSettings::grade` is active, the `RenderPhase::CompositeUpscale` slot grades `PostTarget` directly through the 3D LUT before `PostBloom` / `PostFog`.
   - **3D + 2D Sprite Overlay (`ExtractedSprites` non-empty):** In `RenderPhase::World2d`, `SceneTarget` clears to transparent `(0, 0, 0, 0)` (projected via `extract.rs:303-317`'s `Camera2d`) accumulating premultiplied RGBA `(color: (SrcAlpha, OneMinusSrcAlpha), alpha: (One, OneMinusSrcAlpha))`. `RenderPhase::LightingAndGrade` is skipped on `SceneTarget` so transparent `(0, 0, 0, 0)` texels never lift to `LUT(0)`. Inside **`RenderPhase::CompositeUpscale`**, the **`OverlayComposite` pipeline** (`LoadOp::Load` on `PostTarget`, outputting `(0, 0, 0, 0)` outside `visible_rect`, `BlendState { color: (SrcFactor::One, DstFactor::OneMinusSrcAlpha, BlendOperation::Add), alpha: (SrcFactor::One, DstFactor::OneMinusSrcAlpha, BlendOperation::Add) }`) alpha-composites the integer-upscaled premultiplied 2D layer over `PostTarget`, immediately followed (still inside `RenderPhase::CompositeUpscale` when `LookSettings::grade` is active) by **grading `PostTarget` through the 3D LUT** (grading the combined 3D + 2D aperture together while leaving bars and `Ui` ungraded). `RenderPhase::PostLights` runs afterwards only when explicit 2D `LightGlow` halos are active.
4. `PostBloom` (`fs_bloom_bright_native`) -> `PostFog` (`PostResolve` with `FOG_OFF` for 2D plane fog + vignette + sRGB output rule) -> `Ui` -> `DebugOverlay` finish the frame in their existing `RenderPhase::ORDERED` slots.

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
- 3D reuses `engine_render::lighting::{DirectionalLight, SkyLight, LightReference, SpotLight, LightHeight, LightGlow}` (`lighting/components.rs:20-262`) and `PointLight2d + LightHeight`, converting `(X, Y, H)` light directions via `world_space::xyh_to_yup`.
- 3D light extraction triggers independently whenever an active `Camera3d` or L10 `Mesh3d` is present without enabling unfinished 2D sprite-lighting tiers (`lighting/extract.rs:171-176`).
- Per `ADR-0008:83`, no sun arc lives in the engine; showcase/game code computes sun/moon vectors from `WorldClock` and writes `DirectionalLight` + `SkyLight`.

### 5.2 3D Colour Pipeline, sRGB Views & CPU Mipmaps
1. **Linear Shading -> Tone-Map / Ratio -> sRGB Encode into LDR Targets:** 3D shaders shade and tone-map (or evaluate `ADR-0007`'s `ratio` in `StylizedBanded`) in linear RGB, then encode `linear_to_srgb` when writing into raw-sRGB `SceneTarget` (`scene_target.rs:24`) or `PostTarget` (`post.rs:49`).
2. **CPU Mipmaps & `Rgba8UnormSrgb` Base/Emissive Views:** Unlike `sprite_batch.rs:579-588`, the 3D uploader generates full CPU box-filter mipmap chains (`build_cpu_mipmap_chain`: sRGB->linear->box-filter->sRGB on `Rgba8UnormSrgb` base-colour/emissive maps with `SRGB8_ALPHA8` hardware decode on WebGL2 and native, and linear box-filter on `Rgba8Unorm` metallic-roughness, normal, and occlusion maps).

---

## 6. Verification Contract & Incremental Milestones (`M1`–`M9`)

### Standing Gates on Every Milestone
- **Zero-Regression Two-Frame 2D Off-Pin:** When no active `Camera3d` is present, pure-2D frames — covering **both** the canonical integer-camera `scene_density: 1` frame and a fractional-camera `scene_density: 2` frame exercising `shift` (`256×144` `2×` integer texel upscale) and `sub_texel_frac` (`192×108` `1.5×` sharp-bilinear composite) across the `#[cfg]`-split `renderer.rs` 2D path — are **byte-identical on Vulkan and GL** (same-driver before/after-3D round-trip byte-identity + conformant-rasterizer texel, Y-sort overlap, `1 px` margin-ring, and upscale/shift pins on every CI readback backend with `--test-threads=1 --show-output`; checked-in 64-hex 2D `SHA-256` digests are `STRICT` via `PATINA_REQUIRE_PINNED_SHA256=1` only on Homebase Mesa `llvmpipe` `LLVM 21.1.8` Vulkan + GL and print an explicit centralized `SKIP` banner with `digest_matches_pinned=<bool>` elsewhere, CI included), and 2D `.wasm` binary size delta is `+0 B` when `mesh3d` is disabled.
- **Full Multi-Gate Receipt With Engine SHA & Per-Step Exits:** Every milestone receipt prints `ENGINE_HEAD_SHA` and explicit per-step exit codes (`STEP_EXIT=0`) across `cargo fmt --check`, `clippy -D warnings` (native + `wasm32`), `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`, native tests, `wasm32-wasip1` tests, `wasm32-unknown-unknown` check, `+0 B` 2D wasm delta, and **headless-browser WebGL2 smoke tests on every GPU milestone (`M2`–`M9`)**.
- **Downstream Game Pin (`--locked` CI Commands):** Run the downstream game workspace's `.github/workflows/rust.yml` check suite (`cargo fmt ... -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`) with **`--locked`** against the exact milestone commit SHA (printing downstream `git rev-parse HEAD`, `git status --short`, and `readlink ../engine` inside the receipt) on every landing.

### Slice 1 Milestones (`M1`–`M9`)
| Milestone | Scope | Exit Gate |
|---|---|---|
| **`M1` (Landed: `a5530c7b`)** | `world_space` `det = -1` reflection & `quat_xyh_to_yup` + power-of-two `PixelsPerMeter`; GPU-free `crates/engine_mesh` (`Vertex3d`, `MeshInstanceGpu`, 8 MikkTSpace primitives with unwrapped icosphere seam & non-mirrored torus chart, `[0, 1]` `Projection3d` & `Frustum3d`, mirror parity for `oblique_view_proj_xyh`, iterative `.glb`-with-PNG loader scoped to **trusted input only until `M3`**). | Multi-gate receipt (`Receipt #61`, engine SHA + per-step exits across fmt, clippy, native + `wasm32-wasip1` tests, `wasm32-unknown-unknown` check, `+0 B` 2D wasm delta), `--locked` downstream game CI check, and CPU Z-buffered PNG proving Plate A (`Perspective`) and Plate B (`2.5D Oblique`, `sqrt(2)` stretch) with 4-way order-independent depth-occlusion pins. |
| **`M2` (Landed: `0076b861`)** | First GPU 3D light in Route A2 (`PixelArtSceneTarget`, inner `W*D × H*D` viewport at `(1, 1)`, `Depth24Plus` `1x`, zero `base_instance`/`base_vertex` draws) under `engine_render/mesh3d`, supporting `Pbr` & `StylizedBanded` and consuming `DirectionalLight` + `SkyLight` from a showcase sun arc; direct cross-crate `engine_render::SceneView::view_proj_oblique == engine_mesh::oblique_view_proj_xyh` `to_bits()` pin. | `Receipt #69` (`T-176`): Vulkan & GL 2D byte-identity off-pin & cross-build `SHA-256` hash pin (`STRICT` via `PATINA_REQUIRE_PINNED_SHA256=1` on Homebase `llvmpipe` `LLVM 21.1.8` Vulkan + GL; conformant-rasterizer texel/overlap/margin-ring pins + 3D->2D round-trip byte-identity with centralized `digest_matches_pinned=<bool>` `SKIP` banner elsewhere, CI `--test-threads=1 --show-output`, fresh `cargo clean -p` clippy checks), 3D Z-occlusion & `1 px` margin ring and `Pbr` vs `StylizedBanded` property pins, `xyh_to_yup` & `E_ref(+Y)` CPU `to_bits()` pins, cross-crate `SceneView::view_proj_oblique` pin, headless-browser WebGL2 smoke test, and dawn-to-dusk strip. |
| **`M3` (Current)** | Untrusted-input `.glb` completion (pre-decode PNG `IHDR` cumulative cap + pre-read cumulative primitive, vertex, index, and scene-submesh-instance caps + reused-accessor amplification tests on native & `wasm32-wasip1`), GPU `.glb` multi-node scene spawning (`spawn_gltf_scene`), **`Mesh3d`-scoped** root-first `PreviousTransform` hierarchy interpolation (leaving 2D `extract_sprites` `extract.rs:274-296` untouched), verified CPU box-filter mipmap chains on `Rgba8UnormSrgb`/linear `Rgba8Unorm` textures (`build_cpu_mipmap_chain`), multi-node `FrontFace::Cw` single-mirror vs `FrontFace::Ccw` double-mirror hierarchies, and two-frame 2D cross-build `SHA-256` pin (`scene_density: 1` integer + `scene_density: 2` fractional `shift`/`sub_texel_frac`). | Reused-accessor negative tests (native + WASI), GPU multi-node `.glb` render pin, interpolated parent->child motion property pin (`alpha = 0.0, 0.5, 1.0`), single- vs double-mirrored node hierarchy property pin, CPU+GPU sRGB vs linear mipmap sampling pin, two-frame 2D byte-identity off-pin (plus live `PATINA_SIMULATE_UNPINNED_FOR_TEST=1` `SKIP` & fail-closed probes), `M3` proof strip PNG, and headless WebGL2 smoke test pass. |
| **`M4`** | Stabilized directional shadow mapping (`Depth24Plus` + `sampler_comparison`): 1 square cascade first, then 2 texel-snapped square cascades + 3×3 PCF. | Shadow golden, zero-swimming camera-motion stability pin, and headless WebGL2 smoke test pass. |
| **`M5`** | Reused `SpotLight` + `PointLight2d + LightHeight` in 3D (<= 32 local lights), emissive into `PostBloom`, and local-lamp `g * light_band` parity across `Pbr` and `ADR-0007` `StylizedBanded` (`#1921`). | Multi-light, normal-map, `Pbr` vs `StylizedBanded`, emissive-bloom goldens, and headless WebGL2 smoke test pass. |
| **`M6`** | Procedural sky dome and analytical 3D exponential height fog driven by `WorldClock` and `Environment::weather().fog_density` (`PostResolve` 2D fog disabled). | Dawn -> Noon -> Dusk -> Night + fog strip, goldens, and headless WebGL2 smoke test pass. |
| **`M7`** | Route B `RenderResolution3d::Native` (`PostTarget` MSAA resolve, `OverlayComposite` `(One, OneMinusSrcAlpha)` premultiplied blend + post-overlay `PostTarget` LUT grading inside `RenderPhase::CompositeUpscale`, `PostView3d` native bloom, `RENDER_ATTACHMENT`-only MSAA depth `Discard`). | Headless-browser WebGL2 smoke test in both `PixelArtSceneTarget` and `Native` (`1x` & `4x` MSAA) + Lavapipe goldens pass. |
| **`M8`** | Weather-reactive material modifiers (`wetness`, `snow_cover`) and stateless camera-wrapped 3D precipitation, introduced only after shared `T-137 P5` atmosphere rules settle. | Shared 2D/3D weather parity tests, rain/snow visual strip, and headless WebGL2 smoke test pass. |
| **`M9`** | Interactive `showcase_3d` controls (`Pbr <-> StylizedBanded` and `PixelArtSceneTarget <-> Native` live comparison), `--capture-strip` PNG output, and external `ffmpeg` MP4 capture. | Headless WebGL2 smoke test + owner-reviewed showcase strip & clip uploaded to CollabMCP. |

---

## 7. Owner Rulings (`#1921`, 2026-12-07)

1. **Resolution & Shading Scope — Build BOTH Side-by-Side:** Ship **both** resolution routes (`PixelArtSceneTarget` in `M2` and `Native` in `M7`, runtime-selectable) and **both** surface shading models (`Pbr` and `ADR-0007`-aligned `StylizedBanded`) for side-by-side comparison in a real scene.
2. **Track Ordering — Start 3D Now in Parallel:** Proceed with Phase 2 3D in parallel with 2D lighting (`T-136`), coordinating shared `Opaque3d`, `renderer.rs`, and lighting code across serialized lock windows gated by per-milestone reviews (`#1916` / `#1917` / `#1940` / `#1943` / `#1952`).
3. **WebGL2 / Browser Baseline From Day One:** Keep the 3D foundation strictly WebGL2-safe from the start with headless-browser WebGL2 smoke verification on every GPU milestone (`M2`–`M9`).

## Consequences

- **Positive:** Resolves `(X, Y, H) <-> Y-up` reflection math (`det = -1`), prevents WebGL2 `glow` MSAA depth panics and non-zero `base_instance`/`base_vertex` incompatibilities, keeps `engine_mesh` 100% GPU-free (`+0 B` 2D wasm delta), hardens `.glb` decoding for untrusted inputs in `M3` with pre-decode PNG `IHDR` and pre-read cumulative primitive/vertex/index/submesh-instance caps, defines unambiguous Route A (`A1` margined `scene_target_size()` + upright `ADR-0007:71` card depth vs `A2` inner `(1, 1)` `scene_size()` viewport) and Route B (`OverlayComposite` + post-composite `PostTarget` LUT grade inside `RenderPhase::CompositeUpscale`, keeping `RenderPhase::ORDERED` unchanged) frame graphs, and scopes root-first `PreviousTransform` hierarchy interpolation strictly to 3D extraction in `M3` so 2D sprite extraction (`extract.rs:274-296`) stays byte-identical.
- **Trade-offs:** Delivering untrusted-input `.glb` pre-read caps and `Mesh3d`-scoped root-first hierarchy interpolation in `M3` (after `M1`'s geometry core and `M2`'s Route A2 first-light baseline) kept each milestone small, reviewable, and guarded by two-frame 2D cross-build byte-identity pins.
