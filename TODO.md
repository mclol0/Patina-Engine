# Patina Engine — Roadmap & TODO

Checked entries describe work verified on the local `main` branch. The December 10 2D changes await publication by a maintainer with write access.

The current priority is 2D. Target-device lighting measurements and the external debugger acceptance gates are listed below. M7–M9, Studio E4, 3D debugger pins and networking N1–N3 are deferred.

---

## Completed Baseline on `main`

- [x] **Core, ECS & Multithreaded Jobs (`engine_core`, `engine_ecs`):** `App`/`Plugin`/`Stage` schedule, fixed `60 Hz` simulation + `Time::fixed_alpha()`, `hecs` ECS + hierarchy transforms + `NetEntityMap`, `(X, Y, H)` world-space contract (`ADR-0008`), deterministic `WorldClock` & `Environment`, multithreaded job pool with Wasm fallback.
- [x] **Pixel-Perfect 2D/2.5D Renderer & Look Stack (`engine_render`, `engine_sprite`, `engine_tilemap`, `ADR-0002`, `ADR-0006`):** `(W+2)×(H+2)` `SceneTarget`, `Letterbox`/`Expand`/`IntegerCrop` integer scaling, Aseprite animations, `R8` palette remap & cycling, chunked LDtk tilemaps, cast shadows, 3D-LUT grade, foliage sway, additive `PointLight2d`, dual-filter bloom, fog, and vignette.
- [x] **Deterministic Camera Rig & Zoom Render Path (`engine_camera`, `engine_render`, `ADR-0009`):** Native/`wasm32-wasip1` bit-exact `CameraRig` (Lock/Spring follow, lookahead, inward-mirrored `0`-leak edge shake, exact bounds, shot stack, replay traces) and 4-slot LRU integer zoom-step render cache.
- [x] **UI, Bitmap Text, Audio, Input & Accessibility (`engine_ui`, `engine_text`, `engine_audio`, `engine_input`, `engine_platform`, `ADR-0003`, `ADR-0004`):** Retained integer-scaled pixel UI, BMFont + `Typewriter`, 4-bus OGG/WAV mixer with WebAudio gesture auto-unlock, focus-loss input release, and OS `prefers_reduced_motion` across Windows, macOS, Linux (GTK + XDG Portal), and Web.
- [x] **Patina Studio `E1`, Patina Script & Debugger `S1` (`engine_scene`, `engine_script`, `engine_editor`, `engine_debug`, `ADR-0005`, `ADR-0011`):** Reflection SDK, `*.scene.json`/`*.prefab.json`, `UndoStack`, `< 100 µs` PIE fork, `patina-studio` desktop editor, `.pscript` Cards ↔ Text language + `patina.camera_shake` cues, and `F9` local world-comment pinning with allow-listed `.zip` export.
- [x] **2D Proxy Lighting Foundations (`T-136 L1` & `L2a-1`, `ADR-0007`):** `LightingSettings`, light/proxy components, CPU lighting mirror (`engine_render::lighting::cpu`), and `patina-proxy-fit` (`tools/proxy_fit`) sidecar v1 schema, importer, and screen-fit checker.
- [x] **Phase 2 3D Rendering Pipeline `M1`–`M6` (`engine_mesh`, `engine_render --features mesh3d`, `ADR-0010`):** GPU-free 3D math & frustum culling (`M1`), Route A2 `Pbr` + `StylizedBanded` first light (`M2`), hardened untrusted-input `.glb` loader + weld-by-sort MikkTSpace tangents + CPU mipmaps (`M3`), stabilized 1/2-cascade `Depth24Plus` PCF directional shadows (`M4`), local `PointLight2d + LightHeight` & `SpotLight` 3D lights + normal maps + emissive `PostBloom` (`M5`), and early-Z `sky3d.wgsl` procedural sky dome + analytical exponential height fog (`M6`).
- [x] **CI & Build Tooling (`tools/xtask`, `.github/workflows/ci.yml`):** `cargo metadata` example discovery, `5.0 MB` Brotli `.wasm` budget gate, `cargo-deny` license gate, Vulkan + Mesa GL headless GPU readback CI, and `wasm32-wasip1` determinism CI.

---

## Active & Upcoming TODO List

### 1. Phase 2 3D Pipeline Completion (`ADR-0010` Milestones `M7`–`M9`)

- [ ] **`M7` — Native-Resolution 3D Route (`RenderResolution3d::Native`, Route B) (`crates/engine_render/src/mesh3d/`, `renderer.rs`):**
  - Implement native swapchain/viewport-resolution 3D colour + depth rendering alongside `PixelArtSceneTarget` (`Route A2`), selectable per `Camera3d` at runtime.
  - Add WebGL2-safe `1×` and `4×` MSAA (`RENDER_ATTACHMENT`-only multisampled targets resolved via `StoreOp::Discard`, avoiding WebGL2 multisampled-depth sampling restrictions).
  - Implement `OverlayComposite` premultiplied `(One, OneMinusSrcAlpha)` 2D pixel-art overlay over native 3D + post-overlay `PostTarget` 3D-LUT colour grading inside `RenderPhase::CompositeUpscale` (keeping `RenderPhase::ORDERED` unchanged).
  - Add native-resolution 3D bloom (`PostView3d` / `fs_bloom_bright_native`) registered through the unified post-pass registry.
- [ ] **`M8` — Weather Surface Coupling & 3D Precipitation (`crates/engine_render/src/shaders/mesh3d.wgsl`):**
  - Couple `Environment::weather().surface_wetness` (porosity albedo darkening + specular roughness floor) and `snow_cover` (world-up `+Y` normal accumulation with normal-map detail preservation) across both `Pbr` and `StylizedBanded` materials once `WeatherState` v2 shading rules are finalized.
  - Drive 3D rain, snow, sleet, and hail precipitation through the shared 2D/3D GPU particle emitter (`Track 3 — P4`), advected by `WeatherState::wind`.
- [ ] **`M9` — Hybrid 2D-in-3D Diorama Cards, Skinned Rigging & `.glb` Bundling (`crates/engine_mesh`, `crates/engine_render`, `tools/xtask`):**
  - Support upright 2D pixel-art sprite cards/billboards depth-tested inside 3D diorama scenes (`ADR-0007` / `ADR-0008` `(X, Y, H)` height & oblique/perspective bridge) with `R8` palette remap and Aseprite animations intact.
  - Add glTF 2.0 skeletal skinning (`JOINTS_0`, `WEIGHTS_0`, WebGL2 UBO joint palette) and animation clip playback.
  - Integrate `.glb` assets into `AssetManifest` streaming area bundles and `xtask web-build` validation.

---

### 2. 2D Proxy Lighting v1 GPU Passes (`ADR-0007`, Milestones `L2b`–`L10`)

- [x] **`L2b` — Proxy Sidecar Asset Loader (`crates/engine_assets`, `crates/engine_sprite`, `tools/proxy_fit`):**
  - Load validated `*.proxy.json` v1 sidecars (`patina-proxy-fit`) at runtime and hot-reload proxy shapes onto sprite/prop prefabs.
- [x] **`L3`–`L5` — GPU Proxy Occlusion Prepass & `ProxyMask` Low Tier (`crates/engine_render/src/lighting/`):**
  - [x] Low-tier R8 mask and contact resolve. CPU-oracle mask readback passes on Vulkan and GL, including indexed/atlas sprites.
  - [x] Render `LightProxy` parts (`Box`, `Gable`, `Cylinder`, `Ellipsoid`, `Capsule`, `Silhouette`) into per-shadowed-light occlusion maps matching `lighting::cpu::occlusion`.
- [x] **`L6`–`L8` — Lit `World2d` Medium/High Tier & Reference Neutrality (`crates/engine_render/src/lighting/`):**
  - Implement camera-ray height reconstruction, `ReceiverMask` / `ExitGroup` self-shadow exit, banded ambient occlusion, `PointLight2d + LightHeight` & `SpotLight` 2.5D shading, and `SpriteEmissive` floor/tint.
  - Enforce the `ADR-0007` reference-rig invariant: under the scene's `LightReference`, lit output reproduces painted pixel art byte-for-byte, verified `reference -> CPU mirror -> GPU readback` on Vulkan and GL.
- [ ] **`L9`–`L10` — WebGL2 Performance Gate & Studio Lighting Gizmos:**
  - [x] Reproducible WebGL2 dense-scene gate in `tools/lighting_verify/webgl2.mjs` with backend identity, backing resolution, image checks and an optional failing p95 threshold. Set `PATINA_CHROME_CDP` to a connected Chrome debugging endpoint to measure its actual display. The local bundle is served over that connection.
  - [ ] Target-device timing is blocked on access to a physical mobile browser and representative GPU. Headless Chromium 159 / ANGLE SwiftShader p95 over 64 frames (Off, Low, Lit, graded Lit) was 99.9 / 83.4 / 166.7 / 166.7 ms at 1920×1080 and 16.7 / 33.4 / 100.0 / 83.3 ms at 800×450. Software timing does not certify the mobile budget.
  - [x] Expose proxy and light cone gizmos in Patina Studio.

---

### 2a. Fixed-step 2D collision and character movement

- [x] Implement a headless kinematic system in `engine_ecs` with subpixel AABBs, swept tile and static-body collision, wall sliding and character movement helpers.
- [x] Emit sensor enter/exit events and support overlap queries and nearest-hit raycasts with deterministic ordering.
- [x] Import caller-selected solid and sensor IntGrid codes from LDtk levels and scene documents, preserving signed origins and layer offsets.
- [x] Verify fixed-step ECS integration, high-speed movement, contact boundaries, triggers and deterministic replay on native and Wasm.

---

### 3. Atmosphere Simulator, Shared GPU Particles, Post-FX v2 & Audio/Streaming (`ADR-0006`, `ADR-0008`)

- [x] **Post-FX v2 Unified Pass Registry & Transitions (`crates/engine_render/src/post.rs`, `phases.rs`):**
  - Introduce a single post-pass registry shared by 2D and 3D (preventing separate 2D/3D post chains).
  - Implement `RenderPhase::Transition` screen-space transitions (fade, wipe, pixel mosaic, flash, custom shader) and a global **WCAG `<= 3 Hz` photosensitivity flash limiter** + granular effect switches (shake, flash, zoom, pulse).
  - Native contact ellipses and a 2D ground-plane focus band are optional. Vulkan and GL readbacks cover custom stage ordering, transition pixels, aperture edges and Off behavior. The rolling flash gate covers engine flash requests.
- [x] **Instanced GPU particles for World2d** (`engine_render::particles`). Seeded fixed-tick sprite emitters support bursts, wind, size and color curves, and alpha and additive blending on WebGL2-class limits. 3D billboards and precipitation remain on track 1.
- [x] **Deterministic 2D Atmosphere & Weather Simulator (`WeatherState` v2, `crates/engine_core`, `crates/engine_render`):**
  - `AtmospherePlugin` publishes game-authored weather fronts in fixed ticks. Serialized forecasts can seek to an authority tick or resume across a loop.
  - 2D fog uses authored opacity × weather density with an optional sRGB tint. Static scene fog is preserved when atmosphere is unconfigured. 3D material responses remain on track 1 (M8).
- [x] **Positional Audio & Web Streaming Music Decode (`crates/engine_audio`):**
  - Add 2D/2.5D listener distance attenuation and stereo panning.
  - Add chunked/streaming OGG Vorbis music decode on `wasm32` (preventing whole-track PCM allocation from growing the non-shrinking Wasm linear memory heap) and enforce a configurable resident decoded SFX byte cap.
- [x] **Continuous World & Area Bundle Streaming (`crates/engine_assets`, `crates/engine_scene`, `crates/engine_tilemap`):**
  - Load Studio-painted layers from document-relative or manifest-mapped atlases and place signed tile coordinates at their authored offset and elevation.
  - Stream configured solid and sensor IntGrid values into the fixed-step collision world for the lifetime of each area.
  - Drive per-region `AssetManifest` prefetching and clean chunk/asset eviction from `CameraPose::prefetch_point` for seamless open-world traversal without loading screens.
- [x] **Oblique `(X, Y, H)` Mesh Pass in `World2d` (`crates/engine_render`):**
  - Wire `SceneView::view_proj_oblique` (`ADR-0008 §3`) for orthographic 2.5D meshes sorted directly against `World2d` ground and sprite batches.

---

### 4. Modular Sans-I/O Multiplayer Stack (`NETWORKING_DESIGN.md`)

- [ ] **`N1` — Sans-I/O Protocol Core & WebSocket Replication (`crates/engine_net`):**
  - Implement the sans-I/O `Endpoint` seam, declarative `Protocol` (messages + per-component sync modes), reliable/unreliable virtual lanes over WebSocket, snapshot interpolation, and `net_sim` link-conditioner + deterministic wire golden tests.
- [ ] **`N2` — Prediction, Rollback/Lag-Compensation & Native UDP/QUIC Transports:**
  - Add client-side input prediction & reconciliation, optional rollback/lag-compensation modules, and WebTransport / QUIC + Steam Networking Sockets transport backends.
- [ ] **`N3` — Multi-Process Space Authority & Seamless Border Handoff:**
  - Support multi-process zone/grid sharding with explicit cross-owner request routing (`NotOwner`) and pop-free client authority handoff.

---

### 5. Patina Studio (`EDITOR_DESIGN.md` `E2`–`E4`) & In-Context Rolling Debugger (`ADR-0011` `S2`–`S4`)

- [ ] **Rolling Debugger `S2` — 30-Second Local H.264 Video Ring (`crates/engine_debug`, external helper):**
  - [x] Add wall-clock-paced `30 Hz` `2×`-logical `COPY_SRC` ring frozen immediately on `F9` `DebugPause`, piped to a standalone helper binary (keeping `#![forbid(unsafe_code)]` intact across all engine crates) to mux `faststart` `clip_30s.mp4` into local debug `.zip` bundles.
  - [ ] Verify the Media Foundation encoder and capture latency on representative Windows hardware. Homebase has Linux FFmpeg and Mesa.
- [ ] **Rolling Debugger `S3` — Deterministic Headless Replay Verification:**
  - [x] Record sparse frame inputs, ordered intents and canonical 60-tick SHA-256 digests. Studio verifies a pin headlessly from its redacted tick-zero save using `patina-studio --verify-replay <pin-dir> [--project <dir>] [--scene <file>]`.
  - [ ] Conformance for the external game adapter and a Windows run require the adopting repository and Windows CI. The engine-only Linux test covers 123 Studio ticks, pin-prefix integrity and divergence at the first incorrect checkpoint.
- [ ] **Rolling Debugger `S4` — Studio `20 Hz` Comments Dock, Scoped Upload & 3D Pins:**
  - [x] Studio's Comments dock freezes its 20 Hz play session, captures and reopens 2D pins, selects a stable scene entity and exports the local bundle. Pins retain replayable gameplay prefixes when available.
  - [ ] Scoped TLS bundle upload requires the external launcher credential store and Hub server capability. Keep it out of game and Studio binaries. 3D raycast pins are deferred with track 1.
- [ ] **Patina Studio `E2`–`E4` Authoring Upgrades (`crates/engine_editor`):**
  - [x] **`E2`:** Drag-and-drop PNG + Aseprite JSON import wizard with live clip preview, dedicated prefab editor tab, multi-select, and copy/paste tile stamp brush.
  - [x] **`E3`:** Visual trigger/dialogue/animation-state and audio loop-point preview panels.
  - **`E4`:** 3D viewport gizmos (translate/rotate/scale), `.glb` mesh/material inspector preview, and interactive sky/fog/light rig tuning panel.

---

### 6. Build Tooling, Asset Bundler & Platform Polish

- [x] **`xtask` Isolation & `size-report` End-Behaviour Unit Tests (`tools/xtask`):**
  - Add an isolated empty `[workspace]` table to temp-dir `cargo metadata` test fixtures, refactor `size-report` table printing/evaluation into a pure unit-tested function (verifying non-zero exit *after* full table output on `OVER` and closed failure on metadata errors), and pin literal `5_242_880 B` budget boundaries.
- [x] **Offline Atlas Packer & Web Memory Telemetry (`tools/xtask`, `crates/engine_assets`, `crates/engine_debug`):**
  - [x] Add build-time sprite atlas packing (`0` rotation, `2 px` padding + `1 px` edge extrusion, transparent-border trimming, fail-closed `2048×2048` WebGL2 texture cap).
  - [x] Use browser-native image decoding on `wasm32` where applicable.
  - [x] Sample peak Wasm linear memory in 64 KiB pages in `FrameDiagnostics`.
- [x] **Web Canvas, PWA & Controller Prompt Polish (`crates/engine_platform`, `crates/engine_input`, `tools/xtask`):**
  - Upgrade web canvas sizing to `ResizeObserver` `devicePixelContentBoxSize` with DPR fallback.
  - Emit a PWA `manifest.webmanifest` from `xtask web-build` (`fullscreen`/`standalone`) with iOS Safari "Add to Home Screen" fallback hooks.
  - Add controller glyph family classification (`Steam Deck`, `Xbox`, `PlayStation`, `Generic`) and an optional platform lock keeping gamepad glyphs active on Steam Deck when touch/trackpad mouse events fire.
