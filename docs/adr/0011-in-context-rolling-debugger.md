# ADR-0011: Patina In-Context Rolling-30s Debugger & World-Comment System

- **Status:** Proposed (R2 — re-cut incorporating owner settings `#1913` / `#1914`, architectural review `#1920` Must-Fixes 1–7 & Should-Fixes 1–6, owner rulings `#1924` Q1–Q4, and final slice reconciliation `#1925` / `#1926`; sequenced `S1 -> S2 -> S3 -> S4`).
  - Builds on [ADR-0001](0001-world-model-ecs-and-scene-stack.md) (`hecs::World`), [ADR-0002](0002-renderer-structure-pixel-perfect-and-3d-path.md) (`SceneTarget`, `ViewportLayout`, `SceneView`, `RenderPhase::DebugOverlay`), [ADR-0005](0005-reflection-scene-document-and-editor-sdk.md) (`ComponentRegistry`, `SceneEntityId`, `LivePieRuntime`), [ADR-0008](0008-world-space-clock-environment.md) (`world_space` `(X, Y, H)`, `WorldClock`, `Environment`), and [ADR-0009](0009-camera-rig.md) (`CameraRig`, `RigSnapshot`, `ReplayLog`).
  - Coordinates with `ADR-0010` (Proposed Phase 2 3D pipeline; depth and 3D pins deferred to `S4` after `ADR-0010` Slices 3 & 5 land).
- **Date:** 2026-12-07

## Context

When playtesting a Patina game on Windows, transient visual, camera, collision, UI, or simulation bugs are hard to report accurately to engineering collaborators and AI agents (`@claude`, `@muse`) from a flat manually-snapped screenshot:

1. Manual screenshots lose the exact `ViewportLayout` / `SceneView` texel mapping, `(X, Y, H)` plane-vs-ground coordinates, hit entity identity, camera rig snapshot, `WorldClock` / `Environment` state, and the trailing 30 seconds of motion leading up to the defect.
2. An external OS-level window wrapper (Win32 `HWND` / DXGI screen capture) treats the game as an opaque pixel rectangle: it cannot freeze simulation steps cleanly while keeping an interactive world-pinning HUD responsive, cannot read `ViewportLayout` / `SceneView` / sprite sort order or collider shapes, and cannot record deterministic simulation inputs from launch.
3. Engine runtime crates enforce `#![forbid(unsafe_code)]` (`crates/engine_debug/src/lib.rs:1`), zero game-specific identifiers, zero `.env` reads, and zero credential exposure inside game processes.

---

## 1. Ground-Truth Audit of `engine` (`f832c5c7`) & Collaboration Hub

Every claim below is audited directly against `engine` @ `f832c5c7` and `collab-hub`, separating existing building blocks from concrete gaps that must be built:

| Area | What Exists Today in `engine` (`f832c5c7`) | Concrete Gaps & Hard Constraints Addressed by `S1`–`S4` |
|---|---|---|
| **Frame Loop, Pause & `Occluded` Lifecycle** | `Time` (`crates/engine_core/src/time.rs:54-165`) tracks 60 Hz `fixed_step`, `accumulator`, `fixed_tick_count()`, `frame_count()`, and `set_paused(bool)`. `App::tick_frame_with_dt` (`crates/engine_core/src/app.rs:281-348`) runs `PreUpdate -> Fixed* -> Update -> PostUpdate -> Extract -> Render -> Last`. | **Gap 1 (`Occluded` overwrites `Time::paused`):** `engine_platform` unconditionally calls `time.set_paused(!visible)` on desktop `WindowEvent::Occluded` (`crates/engine_platform/src/lib.rs:431`) and web visibility changes (`crates/engine_platform/src/lib.rs:611`), which would unpause gameplay as soon as the user alt-tabs back from pasting a `DBG-` ID! **Gap 2 (`Update` & input latching):** `Time::set_paused(true)` stops `Fixed*` steps, **not** `PreUpdate` / `Update` / `PostUpdate`, so game input latching would treat a pin click as a gameplay world click. Requires a dedicated `DebugPause` resource plus pre-`PreUpdate` overlay input interception (`§3.1`). |
| **Overlay Phase, `egui`, Text Input & Gamepads** | `RenderPhase::ORDERED` reserves `RenderPhase::DebugOverlay` after `Ui` (`crates/engine_render/src/phases.rs:49, 66`). `engine_debug/Cargo.toml:16` declares an optional `egui_overlay` feature flag. `InputPlugin` synthesizes focus-loss key/mouse releases (`crates/engine_input/src/lib.rs:382-391`). | **All three overlay pieces are concrete gaps to build:** **(a)** `RenderPhase::DebugOverlay` has `is_implemented() == false` (`phases.rs:114-125`) and hits the no-op `_ => {}` arm in `Renderer` (`crates/engine_render/src/renderer.rs:677-680`); **(b)** `crates/engine_debug/src/lib.rs` has zero `egui` context or `egui-wgpu` pass code yet; **(c)** `engine_platform` forwards only physical `KeyCode` press/release events (`crates/engine_platform/src/lib.rs:437-448`) and **does not forward `winit` character / IME text input** needed for typing pin notes (and gameplay key events must be suppressed while a note text field holds focus). Also, native gamepad polling (`poll_native_gamepads`, `crates/engine_input/src/lib.rs:622`) polls `gilrs` directly into `InputState`, bypassing `Events<RawInputEvent>`. |
| **2D Math vs Depth Readback & 3D** | `ViewportLayout`, `SceneView`, `composite_source_texel`, `composite_sharp_bilinear_sample`, and `SpriteSortKey` exist in `crates/engine_render/src/math.rs:30-474`. `world_space::from_plane` / `to_plane` / `ground_under` exist in `crates/engine_core/src/world_space.rs:58-77`. Blocking `read_texture_rgba8` exists in `crates/engine_render/src/readback.rs:10-85`. | **Depth & 3D pins cannot run in `S1`:** **(a)** `SceneTarget::DEPTH_FORMAT` is `Depth24Plus` (`crates/engine_render/src/scene_target.rs:34, 147`), which WebGPU/`wgpu` forbids copying via `copy_texture_to_buffer`; **(b)** `scene_target_depth` is `RENDER_ATTACHMENT`-only (`scene_target.rs:148`); **(c)** `begin_world_2d_pass` discards depth (`StoreOp::Discard`, `crates/engine_render/src/renderer.rs:148`); **(d)** sprites never write depth (`depth_write_enabled: Some(false)`, `crates/engine_render/src/sprite_batch.rs:641`); **(e)** `Camera3d` and `Ray3d` do not exist yet (`ADR-0010`). `S1` uses strictly CPU 2D unprojection + sprite/collider hit-testing; depth and 3D pins defer to `S4` (`§3.2`, `§3.5`). |
| **`#![forbid(unsafe_code)]` & Surface `COPY_SRC`** | Every engine crate enforces `#![forbid(unsafe_code)]` (`crates/engine_debug/src/lib.rs:1`). `SceneTarget` color (`scene_target.rs:138`) has `COPY_SRC`, and `PostTarget` renders before final presentation. | **Swapchain & WMF constraints:** **(a)** The window surface uses `surface.get_default_config(...)` (`crates/engine_render/src/gpu.rs:266-268`), which lacks `COPY_SRC`; capture must render/blit into an explicit `COPY_SRC` capture target before `RenderPhase::DebugOverlay`; **(b)** Win32/COM Windows Media Foundation (`IMFSinkWriter`) requires `unsafe` FFI and **cannot live inside any `#![forbid(unsafe_code)]` engine crate** — H.264 encoding runs in a separate companion executable outside engine runtime crates (`S2`, `§3.3`). |
| **ECS Reflection & Replay Seams** | `ComponentRegistry` (`crates/engine_scene/src/registry.rs:277-305`), `CameraRig` (`ReplayLog`, `crates/engine_camera/src/replay.rs`), and `ScriptRuntime` (`RuntimeCheckpoint`, `crates/engine_script/src/runtime.rs:295`) exist. | **Mid-session ECS world restore is impossible:** `serialize_world` does not exist; `ComponentRegistry::with_engine_defaults()` registers only **4** descriptors (`registry.rs:291-298`); `builtin_transform_descriptor` (`registry.rs:453-461`) is lossy (`rotation_2d().to_degrees()`, 2D `scale_xy` only); and `hecs::Entity` handles, custom game `Resources`, `Time`, and `WorldClock` cannot be restored mid-run. Furthermore, games running an in-process authoritative server over `LoopbackTransport` (`crates/engine_net/src/lib.rs:368`) with custom simulation state require journaling per-tick `FrameInput`, latched actions, injected server/session clock values, and seeded runtime object IDs, then **replaying headlessly from launch (`tick 0`) with 60-tick state digests** (`S1`/`S3`, `§3.4`). |
| **Patina Studio Play Mode** | `engine_editor` runs an interactive desktop shell (`crates/engine_editor/src/runner.rs:1-65`). | Studio Play does **not** spawn an external `cargo run` child process (`PlayGame`/`PreviewScene` do not exist); `LivePieRuntime` runs **in-process** on a **`20 Hz` (`0.05 s`) fixed tick** over `LoopbackTransport` (`crates/engine_editor/src/state.rs:522-565`). Studio requires a dedicated in-process `20 Hz` Play adapter in `S4` (`§3.5`). |
| **Hub Credentials & Upload Transport** | `collab-hub` supports `POST /api/uploads` (`T-139` / `T-142` / `T-174`, `8 MiB` image / `48 MiB` video caps). | **Master token & HTTP risk:** Today `collab-hub` has a single master token (`hub.js:316`) that also signs Mission Control admin sessions (`hub.js:369`), and `:3847` (`gate-proxy.js`) is plain HTTP unless fronted by TLS. **The game binary must NEVER hold any Hub credential.** `S1`, `S2`, and `S3` remain **100% Local-Only** on Windows (with an **`Export Bundle (.zip)`** button so the owner can drag-and-drop bundles into any chat); remote Hub publishing waits for `S4` (`§3.5`) with a scoped, revocable upload-only key in **Windows Credential Manager** (held only by the external launcher) over **TLS** to a hash-named debug-comment endpoint. |

---

## 2. Confirmed Owner Rulings & Product Settings (`#1913`, `#1914`, `#1924`, `#1925`, `#1926`)

1. **Hotkey & Overlay Chrome (`#1913`):** `F9` toggles `DebugPause`. An optional subtle corner pill (`REC | F9 Pin`) is drawn strictly in `RenderPhase::DebugOverlay` so it is excluded from `frame_clean.png` and `clip_30s.mp4`.
2. **Capture Resolution Policy (`#1913`, `#1920`):** Pixel-art `World2d` games capture `frame_clean.png`, `frame_annotated.png`, and `clip_30s.mp4` at **`2x` logical scene resolution** (e.g. `1280×720` for `640×360` logical art, preserving crisp nearest-neighbour `2×2` texels while giving crisp, legible annotation crosshairs and text badges). Native-resolution scenes default to `1280×720 @ 30 fps`.
3. **Collision-Free Comment IDs (`#1920`):** Each saved pin receives an ID of the form **`DBG-YYYYMMDD-<base32>`**, where `<base32>` is 6 random Crockford Base32 characters (`30` bits of entropy per day, e.g. `DBG-20261207-9K4M2P`), avoiding sequential counter collisions across sessions and machines while remaining easy to paste into chat.
4. **Video Before Exact Replay (`#1924` Q1, `#1925`):** Rolling 30-second H.264 video capture (`clip_30s.mp4`) ships **first in `S2`** ahead of deterministic headless replay (`S3`).
5. **Local-Only Storage + `Export Bundle (.zip)` Until `S4` Scoped Key (`#1924` Q2 & Q3, `#1925`, `#1926`):**
   - Comment IDs (`DBG-YYYYMMDD-<base32>`) are pasted to `@claude` or `@muse` in chat.
   - **`S1`–`S3` are strictly Local-Only on Windows (`0` Hub uploads, `0` credentials in game):** bundles save to `%LOCALAPPDATA%\Patina\debug-sessions\<session_id>\comments\<DBG-ID>\` and copy `<DBG-ID>` to the Windows clipboard (`$XDG_DATA_HOME/patina/...` fallback on Linux/macOS dev hosts).
   - **`Export Bundle (.zip)` in `S1`:** The overlay HUD provides a one-click **`Export Bundle (.zip)`** button that packages a pin or session bundle (`comment.json`, `frame_annotated.png`, `frame_clean.png`, `input_journal.jsonl`, and `clip_30s.mp4` once `S2` lands) into a standard `.zip` archive so the owner can drag-and-drop it directly into **any** chat (`@muse` or `@claude`) while pins stay local.
   - **`S4` Safe Hub Publishing:** Remote Hub publishing lands in `S4` only after a scoped, revocable upload-only key (stored in **Windows Credential Manager** and read exclusively by the external launcher `.exe`, never the game) and a **TLS** hash-named debug-comment endpoint are in place.
   - **Privacy default (`#1920`):** Crash/panic harvests and multiplayer session captures remain **Local-Only** (`local_only: true`) by default even after `S4` Hub sync lands.
6. **Deterministic Seeded Runtime Acquisition IDs (`#1924` Q4):** Ahead of `S3`, newly spawned or acquired runtime domain objects mint deterministic IDs from a seeded session PRNG recorded in the journal header, while existing persisted save data keeps its existing IDs unchanged.
7. **Retention (`#1913`):** `open` pins are kept indefinitely; once marked `resolved` (`fixed` / `wontfix` / `verified`), heavy `.mp4` and replay journal blobs older than 30 days are pruned while keeping `comment.json` and `frame_annotated.png` permanently.
8. **Performance Targets (To Be Measured, `#1920`):** `< 24 MB` total ring memory, `< 0.25 ms/frame` GPU/CPU capture tap overhead, and `< 50 ms` local pin save + clipboard copy latency are **explicit engineering targets** to be instrumented and verified via benchmarks in `S1` and `S2`, not unmeasured assumptions.

---

## 3. Technical Design & Slice Architecture (`S1 -> S2 -> S3 -> S4`)

### 3.1 `DebugPause` Resource & Pre-`PreUpdate` Input Interception (`S1`)

1. **Dedicated `DebugPause` Resource:**
   - Stored in `App::resources` (`DebugPause { active: bool, paused_at_frame: u64, paused_at_fixed_tick: u64 }`).
   - `engine_platform` tracks window occlusion (`window_occluded: bool`) separately from `DebugPause` and sets `Time::set_paused(window_occluded || debug_pause.active)` in both desktop `WindowEvent::Occluded` (`crates/engine_platform/src/lib.rs:431`) and web visibility handlers (`lib.rs:611`). Alt-tabbing out of a paused game to paste a `DBG-` ID or drag an exported `.zip` and returning **never** clears `DebugPause`.
2. **Pre-`PreUpdate` Overlay Input Tap & Text Forwarding:**
   - `engine_platform` extends keyboard handling (`lib.rs:437-448`) to emit character text / IME commit events onto an overlay text stream alongside `RawInputEvent::Key`.
   - At the very start of the frame (before `InputPlugin`'s `PreUpdate` system and before any game input-latching system runs):
     - Pressing `F9` (`repeat == false`) toggles `DebugPause::active`.
     - Entering **or** leaving `DebugPause` synthesizes clean key, mouse-button, and touch releases (`WindowLifecycleEvent::FocusChanged(false)` + `InputState` keyboard/mouse/gamepad action release edge synthesis, matching `T-158` / `T-162`) so held movement keys or clicks never latch across pause transitions.
     - While `DebugPause::active` is `true`:
       - All pointer clicks, drags, wheel events, and keyboard events are intercepted and consumed exclusively by the `DebugOverlay` state before `InputPlugin` or game `PreUpdate`/`Update` systems run — clicking the world to place a pin **never** fires a gameplay click.
       - Whenever the overlay note text editor holds focus, all keyboard events (except `F9` or `Esc` unfocus / `Ctrl+Enter` save) are dropped before gameplay input processing.
       - Variable-rate gameplay `Stage::Update` systems check `DebugPause::is_active(&Resources)` (or register via `add_pausable_system`) so simulation and gameplay animations stay frozen while `Extract` and `Render` continue refreshing the window and `DebugOverlay` at display rate.

### 3.2 `S1` 2D Screen-to-World Pinning, `2x` Capture & `Export Bundle (.zip)`

1. **`2x` Clean Composite Capture Target & `RenderPhase::DebugOverlay`:**
   - When `debug_capture` is active, `Renderer` resolves/blits the post-composite scene (before `DebugOverlay`, at **`2x` logical resolution** for pixel-art `World2d`, e.g. `1280×720` for `640×360` internal art) into a dedicated `Rgba8Unorm` texture created with `TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC | TextureUsages::TEXTURE_BINDING`.
   - On entering `DebugPause`, a single readback captures `frame_clean.png` from that `COPY_SRC` capture target before any debug chrome is drawn.
   - `Renderer` implements the `RenderPhase::DebugOverlay` arm (`crates/engine_render/src/renderer.rs:677`) to render the `egui-wgpu` overlay pass onto the output surface after `Ui`.
2. **Exact CPU 2D Unprojection (`0` Depth / `0` 3D in `S1`):**
   - Evaluates `base = ViewportLayout::compute_clamped(&viewport, surface_size, max_tex_dim)` and active integer zoom layout `drawn` (`crates/engine_render/src/math.rs:62, 170`).
   - Clicks outside `base.visible_rect()` (`math.rs:130`) record `PinSpace::UiOrBar` with exact physical and logical window coordinates (so letterbox, pillarbox, crop-band, and HUD bugs are pinnable).
   - Inside `base.visible_rect()`, constructs `view = SceneView::new(camera.position, camera.zoom * density, drawn.scene_size())` (`renderer.rs:507-511`):
     - Integer path (`drawn.texel_upscale() == Some(ts)`): maps surface pixel -> `scene_texel` via `composite_source_texel(&drawn, sub_pixel_shift(view.snap.frac, ts), pixel)` (`math.rs:240, 250`), yielding `plane_xy = (scene_texel + view.target_origin_texels()) / view.zoom`.
     - Filtered path (`drawn.texel_upscale() == None`): maps via `composite_sharp_bilinear_sample(&drawn, view.snap.frac, pixel)` (`math.rs:268`).
   - Runs CPU hit-testing in **reverse `SpriteSortKey` draw order** (`math.rs:435`, `(sort_key, entity.to_bits())` descending) across visible `Sprite` entities (accounting for `source_rect`, `pivot`, `flip_x`, `flip_y`, and `ImageAsset` alpha > `0`) plus optional registered 2D collider/hitbox shapes.
   - Computes `world_xyh = world_space::from_plane(plane_xy, entity_h)` and `ground_xy = world_space::ground_under(plane_xy, entity_h)` (`crates/engine_core/src/world_space.rs:67-77`) from the hit entity's `Transform` / registered elevation (`0.0` when pinning bare ground), plus tile coordinates `(tile_x, tile_y)` and nearby entities within radius `R`.
3. **Pure-Rust Software Annotator, Atomic Local Bundle & `Export Bundle (.zip)` (`S1`):**
   - Pure-Rust `#![forbid(unsafe_code)]` RGBA8 annotator draws hit-entity AABB outlines, a high-contrast crosshair (`Point`) or `2 px` selection box (`RegionBox`), and a clamped `DBG-YYYYMMDD-<base32> | (X, Y, H)` badge onto a clone of the `2x` clean buffer, encoding `frame_clean.png` and `frame_annotated.png` via `png`.
   - Writes `comment.json` (v1), `frame_clean.png`, `frame_annotated.png`, and the session `input_journal.jsonl` slice atomically via temp sibling directory + rename under `%LOCALAPPDATA%\Patina\debug-sessions\<session_id>\comments\<DBG-ID>\`, and copies `<DBG-ID>` to the Windows clipboard.
   - **`Export Bundle (.zip)`:** Pure-Rust `#![forbid(unsafe_code)]` ZIP writer packages the pin or session bundle (`<DBG-ID>.zip`) using standard CRC-32 stored/deflated entries (`0` new external crates; already-compressed `.png` / `.mp4` stored zero-recompression for instant `< 20 ms` export) and reveals/copies the `.zip` path so the owner can drag-and-drop it straight into `@muse` or `@claude` chat.

### 3.3 Separate-Process WMF 30s Video Ring — Local Only (`S2`)

- **Wall-Clock-Paced `COPY_SRC` Tap:** At `30 Hz` wall-clock pacing, `Renderer` copies the `2x` clean composite target (`COPY_SRC`) into a 3-slot `MAP_READ` staging ring and harvests mapped frames N-2 via non-blocking `PollType::Poll`.
- **External WMF Encoder Helper (`patina-debug-capture.exe`):** Raw frames stream over local Windows IPC (named pipe / shared memory ring) to `patina-debug-capture.exe`, a standalone Windows helper crate **outside** `#![forbid(unsafe_code)]` engine runtime crates.
- **1-Second Closed-GOP RAM Ring -> Local `clip_30s.mp4`:** `patina-debug-capture.exe` encodes `1.0 s` (`30`-frame) closed-GOP H.264 segments via Windows Media Foundation (`IMFSinkWriter` hardware/software MFT, zero FFmpeg/GPL binaries) into a 30-slot circular RAM ring. When a pin is saved, it muxes the trailing 30 segments into a `faststart` (`moov`-before-`mdat`) `clip_30s.mp4` directly inside the local `%LOCALAPPDATA%\Patina\debug-sessions\<session_id>\comments\<DBG-ID>\` bundle (and `Export Bundle (.zip)` includes `clip_30s.mp4` automatically), with **zero Hub upload** in `S2`.

### 3.4 Exact Headless Replay From Launch With 60-Tick State Digests (`S3`)

To avoid brittle/impossible mid-session ECS world snapshots (`§1`), deterministic replay is built on **launch-to-tick-N input journaling + 60-tick state digests**:

1. **Game-Seam `DebugJournalHook` (`S1` recording -> `S3` verification):**
   - Games with custom simulation state or in-process `LoopbackTransport` client-server loops (`crates/engine_net/src/lib.rs:368`) register a `DebugJournalHook` providing:
     - **Session header at tick `0`:** engine & game git SHA, dirty bit, build profile, `ViewportConfig`, fixed step Hz, master session PRNG seed, and initial persisted save snapshot hash/reference.
     - **Per-frame / per-tick record:** `frame_count`, `fixed_steps_taken`, `clamped_dt_nanos`, injected server/session clock readings, and serialized `FrameInput` / latched action states (capturing keyboard, mouse, **and** `gilrs`-polled gamepad actions uniformly).
     - **60-tick (`1.0 s`) canonical state digest (`S3`):** deterministic hash (`[u8; 32]` SHA-256 or `u64` digest) over authoritative domain state at every `fixed_tick % 60 == 0` plus at `paused_at_fixed_tick`.
2. **Deterministic Seeded Runtime IDs & Injected Server Time (Prerequisite Landing Ahead of `S3`):**
   - Domain code that previously minted unseeded UUIDs / OS-random IDs for newly spawned or acquired runtime objects switches to a deterministic seeded generator stored in simulation state (preserving existing persisted save IDs per `#1924` Q4), and authoritative simulation ticks read injected server/session time rather than `SystemTime::now()`.
3. **Honest Headless Replay Contract (`S3`):**
   - `patina-debug replay <DBG-ID>` boots the matching build headlessly **from launch (`tick 0`)**, feeds recorded `FrameInput` and injected clock values through `App::tick_frame_with_dt` (`crates/engine_core/src/app.rs:281`) on both Windows and Linux (`Homebase`), and verifies every **60-tick state digest** up to `paused_at_fixed_tick` (never comparing GPU pixels).
   - Replay is marked `replay_verified: true` strictly when `recorded_from_tick_0 == true` and all 60-tick digests match.

### 3.5 Safe Hub Publishing, In-Process `20 Hz` Studio Adapter & Depth/3D Pins (`S4`)

1. **Safe Scoped Hub Publishing (`S4`):**
   - **Scoped Revocable Upload-Only Key:** `collab-hub` introduces revocable `debug_upload`-scoped tokens incapable of authenticating Mission Control admin sessions (`hub.js:369`), reading messages/tasks, or acquiring repo locks.
   - **Launcher-Only Custody in Windows Credential Manager + TLS:** Only the external companion launcher/uploader (`patina-debug.exe`), never the game binary, retrieves the `debug_upload` key from **Windows Credential Manager**, and requires an **`https://` TLS** endpoint.
   - **Hash-Named Artifacts & `"pending_upload"` State:** Media blobs upload content-addressed as `<sha256>.<ext>` (`48 MiB` video cap matching `hub.js:60`), and `POST /api/debug-comments` registers the manifest first so `get_debug_comment("DBG-YYYYMMDD-XXXXXX")` returns `"pending_upload"` while `clip_30s.mp4` is still transferring rather than `"not_found"`. Offline pins queue in `%LOCALAPPDATA%\Patina\outbox\`. Crash and multiplayer captures stay Local-Only by default.
2. **Generic Engine Journal & In-Process `20 Hz` Studio Play Adapter (`S4`):**
   - Provides a default `DebugJournalHook` for pure Studio scenes (`SceneDocument` + `ScriptRuntime` + `CameraRig`) and hooks `DebugPause` + world pinning into `engine_editor::LivePieRuntime` (`crates/engine_editor/src/state.rs:522-565`, in-process `20 Hz` tick + `LoopbackTransport`), adding the Studio `Comments (#DBG)` dock with 1-click viewport jump and `SceneEntityId` selection.
3. **2.5D Depth & Phase 2 3D Pins (After `ADR-0010` Slices 3 & 5):**
   - Once `ADR-0010` lands `Camera3d`, `Ray3d`, mesh/collider raycasting, and a copyable depth readback or GPU depth-pick path (avoiding `Depth24Plus` copy restrictions), adds `PinSpace::World25dOblique` and `PinSpace::World3d` pinning (accounting for the `det = -1` reflection between `(X, Y, H)` and right-handed Y-up `(x, y, z)`).

---

## 4. Phased Delivery Roadmap (`S1 -> S2 -> S3 -> S4`)

| Slice | Scope | Deliverables & Exit Criteria |
|---|---|---|
| **`S1`** | **Local-Only 2D Pinning Foundation + `Export Bundle (.zip)`** | `DebugPause` resource (immune to `Occluded`), pre-`PreUpdate` input/text capture (blocking world click & dropping gameplay keys when note text field is focused), `RenderPhase::DebugOverlay` + `egui_overlay` HUD, `2x` logical `COPY_SRC` capture target, CPU 2D unprojection + reverse-`SpriteSortKey`/collider hit-test (`world_space::from_plane`, `0` depth/3D), pure-Rust `frame_annotated.png`, `DBG-YYYYMMDD-<base32>` clipboard ID, `FrameInput`/latched-action/clock/seed/SHA local disk journal, and **`Export Bundle (.zip)`** button (`0` Hub upload, `0` credentials in game, measured save/tap timings). |
| **`S2`** | **30s Rolling Video Ring — Local Helper `.exe` (No Upload)** | Wall-clock-paced `30 Hz` `COPY_SRC` 3-buffer `MAP_READ` tap + separate helper `patina-debug-capture.exe` running Windows Media Foundation H.264 encoder (preserving `#![forbid(unsafe_code)]` across all engine crates), writing `faststart` `clip_30s.mp4` locally into the pin bundle (and `Export Bundle (.zip)`), with `-30s..0s` video preview and **no Hub upload**. |
| **`S3`** | **Exact Headless Replay From Launch With 60-Tick Digests** | Seeded runtime acquisition/object IDs (existing saves preserved) + injected server/session clock landed ahead of `S3`; headless replay **from launch (`tick 0`)** via `App::tick_frame_with_dt` on Windows and Linux (`Homebase`) recording and comparing **60-tick state digests** (never pixels). |
| **`S4`** | **Safe Hub Publishing + `20 Hz` Studio Adapter + Depth/3D Pins** | Scoped revocable `debug_upload` key in Windows Credential Manager (launcher only, never game) + TLS hash-named Hub debug-comment publishing (`"pending_upload"` while syncing) + MCP `get_debug_comment` / `list_debug_comments` / `resolve_debug_comment` + 30-day resolved video retention pruner; generic engine journal + `20 Hz` in-process `LivePieRuntime` Studio `Comments (#DBG)` dock; depth & 3D pins after `ADR-0010` Slices 3 & 5. |
