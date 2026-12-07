# ADR-0011: Patina In-Context Rolling-30s Debugger & World-Comment System

- **Status:** Proposed (R3 — approved for `S1` implementation per `#1935`, folding owner settings `#1913` / `#1914`, review `#1920`, owner rulings `#1924` Q1–Q4, slice sequence `#1925` / `#1926`, and all 6 R3 fixes + Should-Fixes from `#1935`; sequenced `S1 -> S2 -> S3 -> S4`).
  - Builds on [ADR-0001](0001-world-model-ecs-and-scene-stack.md) (`hecs::World`), [ADR-0002](0002-renderer-structure-pixel-perfect-and-3d-path.md) (`SceneTarget`, `ViewportLayout`, `SceneView`, `RenderPhase::DebugOverlay`), [ADR-0004](0004-retained-pixel-art-ui.md) (confining `egui` to `engine_debug`), [ADR-0005](0005-reflection-scene-document-and-editor-sdk.md) (`ComponentRegistry`, `SceneEntityId`, `LivePieRuntime`), [ADR-0008](0008-world-space-clock-environment.md) (`world_space` `(X, Y, H)`, `WorldClock`, `Environment`), and [ADR-0009](0009-camera-rig.md) (`CameraRig`, `RigSnapshot`, `ReplayLog`).
  - Coordinates with `ADR-0010` (Proposed Phase 2 3D pipeline; depth and 3D pins deferred to `S4` after `ADR-0010` Slices 3 & 5 land).
  - **First Adopter (`S1`):** `Keepkin` (`keepkin-client` non-`wasm32`-gated `debug-pins` Cargo feature, `#[cfg(all(not(target_arch = "wasm32"), feature = "debug-pins"))]`).
- **Date:** 2026-12-07

## Context

When playtesting a Patina game on Windows, transient visual, camera, collision, UI, or simulation bugs are hard to report accurately to engineering collaborators and AI agents (`@claude`, `@muse`) from a flat manually-snapped screenshot:

1. Manual screenshots lose the exact `ViewportLayout` / `SceneView` texel mapping, 2D plane coordinates (`plane_xy`) vs entity foot contact and height assumptions, camera rig snapshot, and the launch-to-pause simulation input trail.
2. An external OS-level window wrapper (Win32 `HWND` / DXGI screen capture) treats the game as an opaque pixel rectangle: it cannot freeze fixed-step simulation cleanly while keeping an interactive world-pinning HUD responsive, cannot read `ViewportLayout` / `SceneView` / sprite sort order or game-domain `PinDescriber` context, and cannot record deterministic simulation inputs from launch.
3. Engine runtime crates enforce `#![forbid(unsafe_code)]` (`crates/engine_debug/src/lib.rs:1`), zero game-specific identifiers inside `engine/crates/**`, zero `.env` reads, and zero credential exposure inside game processes.

---

## 1. Ground-Truth Audit of `engine` (`f832c5c7`), `Keepkin` (`95fb2c7`), & Collaboration Hub

Every claim below is audited directly against `engine` @ `f832c5c7`, `MonsterGame` (`Keepkin`) @ `95fb2c7`, and `collab-hub`:

| Area | What Exists Today | Concrete Constraints & `S1`–`S4` Engineering Decisions |
|---|---|---|
| **Stage Order, Window Events, `Occluded` & Gamepads** | `Stage` starts at `Startup` / `PreUpdate` (`crates/engine_core/src/app.rs:21-43`); nothing runs before `PreUpdate`, and `Events<T>` is an append-only double buffer that cannot consume/remove a click once sent. `Time` (`crates/engine_core/src/time.rs:54-165`) stops `FixedPreUpdate` / `FixedUpdate` / `FixedPostUpdate` when `set_paused(true)`. | **1. `DebugPause` in `engine_core` + `engine_platform` Window-Event Hook:** `DebugPause` lives in `engine_core`, and `engine_platform` runs a `WindowEventHook` *ahead of `send_event`* (`crates/engine_platform/src/lib.rs:370-498`) to intercept and consume `F9`, pin clicks/drags, and focused note keys before `Events<RawInputEvent>` ever sees them. Because `Time::set_paused(true)` already halts `FixedUpdate`, no `add_pausable_system` wrapper is needed. **2. `Occluded` preservation:** `engine_platform` calls `time.set_paused(!visible)` on `WindowEvent::Occluded` (`lib.rs:431`) and web visibility (`lib.rs:611`); both now keep `Time` paused whenever `!visible \|\| DebugPause::is_active(&res)` so alt-tabbing never unpauses `DebugPause`. **3. Gamepad drop:** `engine_input` (`crates/engine_input/src/lib.rs:378-392, 530-536, 622`) releases held bindings on pause entry and drops `gilrs` / web gamepad input while `DebugPause` is active. |
| **`OverlayPass` Seam & `egui` Containment** | `RenderPhase::ORDERED` reserves `RenderPhase::DebugOverlay` at index `11` after `Ui` (`crates/engine_render/src/phases.rs:49, 66`), currently `is_implemented() == false` (`phases.rs:114-125`) and a no-op `_ => {}` at `crates/engine_render/src/renderer.rs:677-680`. `crates/engine_debug/Cargo.toml:14` declares optional `egui_overlay = ["dep:egui", "dep:egui-wgpu", "dep:egui-winit"]`. | **`egui`-free `OverlayPass` hook (`ADR-0004`):** `engine_debug` depends on `engine_render` (never vice-versa), and `ADR-0004` keeps `egui` strictly inside `engine_debug`. `engine_render` therefore exposes an `egui`-free `OverlayPass` trait hook executed at `renderer.rs:677` (`RenderPhase::DebugOverlay`), implemented by `engine_debug` (`egui-wgpu`), while `egui-winit` receives character text, IME, pointer, and key events directly from `engine_platform`'s `WindowEventHook`. |
| **Window-Size Clean Capture vs `2x` Rolling Tap** | `Renderer::render_to_external` (`crates/engine_render/src/renderer.rs:392-400`) renders a complete offscreen frame (`World2d`, `LightingAndGrade`, `CompositeUpscale`, native-resolution `PostLights`..`PostFog`, and `Ui`), as `Keepkin` already uses in `capture_system` (`crates/keepkin-client/src/app.rs:2788-2836`). `read_texture_rgba8` exists at `crates/engine_render/src/readback.rs:10-85`. | **Why `S1` captures at window size via `render_to_external`:** `Post*` and `Ui` render at native window resolution into the output target after `CompositeUpscale`; blitting `SceneTarget` at `2x` would lose point lights, bloom, fog, vignette, and the `Ui` HUD. In **`S1`**, entering `DebugPause` executes one `Renderer::render_to_external` at window size *without* `RenderPhase::DebugOverlay` to capture `frame_clean.png`, and software-annotates a copy into `frame_annotated.png`. The wall-clock-paced `2x` rolling video tap moves to **`S2`**. |
| **2D Coordinates, Foot Contact, `h_assumption`, & No Depth/3D in `S1`** | `ViewportLayout` (`crates/engine_render/src/math.rs:22`, `compute_clamped` `:53`, `visible_rect` `:124`, `zoomed` `:164`), `CameraSnap` (`:204`), `sub_pixel_shift` (`:234`), `composite_source_texel` (`:244`), `composite_sharp_bilinear_sample` (`:262`), `SceneView` (`:295`, `new` `:310`), and `SpriteSortKey` (`:429`) exist. `world_space` (`crates/engine_core/src/world_space.rs:58-77`) defines `(X, Y, H)`. | **1. `H` invariant:** Per `world_space.rs:15-16` and `:36`, `H` is **never** `Transform.position.z` or `YSort::elevation`. `S1` records exact `plane_xy`, entity/sprite **foot contact** (`foot_contact_xy`), and an explicit **`h_assumption`** (`0.0` ground default unless supplied by an optional game `PinDescriber`). **2. No depth or 3D in `S1`:** `SceneTarget::DEPTH_FORMAT` is non-copyable `Depth24Plus` (`crates/engine_render/src/scene_target.rs:26, 147-148`), `World2d` discards depth (`renderer.rs:148`), sprites disable depth writes (`sprite_batch.rs:641`), and `Camera3d`/`Ray3d` await `ADR-0010`. Depth and 3D pins defer to **`S4`**. |
| **`#![forbid(unsafe_code)]` & External WMF Helper** | Every engine crate enforces `#![forbid(unsafe_code)]` (`crates/engine_debug/src/lib.rs:1`), and `SurfaceConfiguration` (`crates/engine_render/src/gpu.rs:266-268`) lacks `COPY_SRC`. | Win32/COM Windows Media Foundation (`IMFSinkWriter`) requires `unsafe` FFI and **cannot live in any `#![forbid(unsafe_code)]` engine crate**. In **`S2`**, the engine freezes its `COPY_SRC` video ring immediately upon `DebugPause` entry and streams frames over a local pipe / temporary segment file (no shared-memory ring) to an external helper `patina-debug-capture.exe`. |
| **Replay Seams, Redacted Save, Seeds & `SHA-256` Digest** | `Keepkin` ticks authoritative + presentation state in `world_tick` (`crates/keepkin-client/src/app.rs:1847-1862`) over in-process `LoopbackTransport` (`crates/engine_net/src/lib.rs:368`), sending player intents through `ClientSession::send` (`crates/keepkin-client/src/session.rs:43-46`). `ComponentRegistry` (`crates/engine_scene/src/registry.rs:291-298, 453-461`) has only 4 default descriptors and lossy 2D transform serialization. | **No mid-session keyframe world restore:** `S1` records a whole-from-launch journal (`session_journal.jsonl`) starting with a tick-0 `SessionHeader` (settled single home for session/encounter seeds and build SHAs), copies a **redacted starting save** (`starting_save_redacted.json`, not merely a hash), and logs per-tick `FrameInput` at `world_tick` plus `ClientIntent`s at `ClientSession::send` (never logging overlay keys). Ahead of **`S3`**, `@claude` owns deterministic seeded creature IDs at `crates/keepkin-shared/src/rules/catch.rs:637` and injected server time at `crates/keepkin-server/src/lib.rs:652` (`default_utc_unix_secs`, `:695-702`). `S3` replays headlessly from tick `0` (`app.rs:281`), comparing canonical **60-tick `SHA-256` state digests** (never pixels). |
| **Hub Auth, Upload Limits & Studio `20 Hz` PIE** | `collab-hub` supports `POST /api/uploads` (`T-139` `48 MiB` video cap at `hub.js:61`, `T-174` upload tool; `T-142` remains open on the board). `SAFE_UPLOAD_NAME_RE` (`hub.js:63`) currently allows only image/video extensions. Studio `LivePieRuntime` runs in-process at `20 Hz` (`crates/engine_editor/src/state.rs:522-565`). | `collab-hub` currently uses one master token (`hub.js:369`) that also verifies and signs Mission Control session cookies (`hub.js:414, 422`), and `:3847` (`gate-proxy.js`) is plain HTTP unless fronted by TLS. **The game binary never holds any Hub token.** `S1`–`S3` are 100% Local-Only with `Export Bundle (.zip)`. `S4` adds a scoped upload-only key in Windows Credential Manager (launcher only) over TLS, adds `.jsonl` to the Hub upload allow-list + gate body cap sizing, and builds the `20 Hz` Studio Play adapter. |

---

## 2. Confirmed Owner Rulings & Product Settings (`#1913`, `#1914`, `#1924`–`#1926`, `#1935`)

1. **Hotkey & Chrome (`#1913`):** `F9` toggles `DebugPause`. An optional subtle corner pill (`REC | F9 Pin`) renders exclusively in `RenderPhase::DebugOverlay` and never appears in `frame_clean.png` or `clip_30s.mp4`.
2. **Capture Resolution (`#1913`, `#1935` Fix 3):** In `S1`, `frame_clean.png` and `frame_annotated.png` are captured at **physical window size** via `Renderer::render_to_external` (without `DebugOverlay`) so post-processing lights, fog, and the pixel-art `Ui` HUD are captured faithfully. In `S2`, the continuous `30 fps` rolling video tap runs at `2x` logical resolution (`1280×720` default for `640×360` pixel-art scenes).
3. **Collision-Free Comment IDs & Local Resolution Scope (`#1920`, `#1935` Fix 6):**
   - Each saved pin receives **`DBG-YYYYMMDD-<base32>`** (`6` random Crockford Base32 characters, e.g. `DBG-20261207-9K4M2P`) and copies it to the Windows clipboard.
   - **Important Local Scope Until `S4`:** Until `S4` lands scoped Hub publishing, a `DBG-YYYYMMDD-<base32>` ID resolves **only on the local Windows PC** (`%LOCALAPPDATA%\Patina\debug-sessions\<session_id>\comments\<DBG-ID>\`, with `$XDG_DATA_HOME/patina/...` fallback on Linux/macOS dev hosts) where local agents like `@claude` can read it directly; **`@muse` and remote Homebase agents require the exported `.zip` (`Export Bundle (.zip)`)** dragged into chat.
4. **Video Before Replay (`#1924` Q1, `#1925`):** `S2` delivers the local 30s H.264 video ring (`clip_30s.mp4`, froze immediately on pause, zero Hub upload) ahead of `S3` headless replay from launch.
5. **Privacy Defaults & Strict Allow-Listing (`#1920`, `#1935` Fix 5):**
   - `comment.json` v1 is a closed allow-list (`deny_unknown_fields`), `starting_save_redacted.json` strips non-gameplay/credential keys, and `Export Bundle (.zip)` packages **only** allow-listed bundle filenames (`comment.json`, `frame_clean.png`, `frame_annotated.png`, `session_journal.jsonl`, `starting_save_redacted.json`, plus `clip_30s.mp4` in `S2`), enforced by an automated `.zip` privacy test.
   - Crash/panic harvests and multiplayer captures remain Local-Only by default even after `S4`.
6. **Retention (`#1913`):** `open` pins are kept indefinitely; `resolved` heavy `.mp4`/journal blobs older than 30 days are pruned while keeping `comment.json` and `frame_annotated.png` permanently.
7. **Resource Targets (To Be Measured):** `< 24 MB` total ring RAM, `< 0.25 ms/frame` `S2` tap overhead, and `< 50 ms` local bundle write + clipboard latency are design targets instrumented and measured in `S1`/`S2`.

---

## 3. Technical Specification (`S1 -> S2 -> S3 -> S4`)

### 3.1 `DebugPause` (`engine_core`), `WindowEventHook` (`engine_platform`), & `OverlayPass` (`engine_render`) (`S1`)

1. **`engine_core::DebugPause`:**
   - Tracks `paused: bool`, `paused_at_frame: u64`, `paused_at_fixed_tick: u64`, and whether `Time` was already paused before `F9`.
   - Toggling `DebugPause` on sets `Time::set_paused(true)`, halting all `FixedPreUpdate` / `FixedUpdate` / `FixedPostUpdate` simulation ticks while allowing `Extract` and `Render` to keep presenting the window and `DebugOverlay`.
   - `engine_platform`'s `Occluded` (`lib.rs:431`) and web visibility (`lib.rs:611`) handlers set `time.set_paused(!visible || DebugPause::is_active(&res))`.
2. **`engine_platform::WindowEventHook` (Ahead of `send_event`):**
   - Invoked at the top of `WinitAppHandler::window_event` (and exposed via `dispatch_platform_window_event` for headless GPU tests) **before** any `RawInputEvent` is pushed to `Events<RawInputEvent>`:
     - `F9` key-down (`repeat == false`) toggles `DebugPause`, consumes the key event, and emits `WindowLifecycleEvent::FocusChanged(false)` so `InputPlugin` (`T-158`) and `UiInputTracker` (`T-162`) synthesize clean release edges on all held keys, mouse buttons, and touches.
     - While `DebugPause` is active, forwards pointer, scroll, key, modifiers, character text, and IME events to `egui-winit` / overlay input state, and **consumes** all pointer clicks/drags, wheel events, and keyboard events (including all typing while the note text field holds focus) so zero clicks or keys reach gameplay `InputState` or the session journal.
   - In `engine_input` (`lib.rs:522-537`), entering/holding `DebugPause` releases any held gamepad bindings and drops `gilrs` / web gamepad events.
3. **`engine_render::OverlayPass` Hook (`ADR-0004` Clean):**
   - `engine_render` defines an `egui`-free `OverlayPass` trait invoked at `RenderPhase::DebugOverlay` (`renderer.rs:677`) during window surface presentation (`include_debug_overlay == true`).
   - `Renderer::render_to_external` executes with `include_debug_overlay == false`, guaranteeing clean offscreen captures (`frame_clean.png` and existing game `--capture` workflows) never include debug overlay chrome.

### 3.2 `S1` 2D Coordinates (`plane_xy`, Foot Contact, `h_assumption`), Allow-List `comment.json`, & `.zip` Export

1. **2D Unprojection & Foot-Contact Hit-Testing (`PinSpace::World2d` | `PinSpace::Ui`):**
   - Computes `base = ViewportLayout::compute_clamped(&viewport, surface_size, max_tex_dim)` (`math.rs:53`) and active integer zoom layout `drawn` (`math.rs:164`).
   - Clicks outside `base.visible_rect()` (`math.rs:124`) or on retained `Ui` quads classify as `PinSpace::Ui` with exact physical and logical pixel coordinates.
   - Inside `base.visible_rect()`, builds `view = SceneView::new(camera.position, camera.zoom * density, drawn.scene_size())` (`math.rs:310`):
     - Integer upscale: `composite_source_texel(&drawn, sub_pixel_shift(view.snap.frac, ts), pixel)` (`math.rs:234, 244`) -> `scene_texel` -> `plane_xy = (scene_texel + view.target_origin_texels()) / view.zoom`.
     - Fractional/downsample: `composite_sharp_bilinear_sample(&drawn, view.snap.frac, pixel)` (`math.rs:262`) -> interpolated `plane_xy`.
   - Hit-tests visible `Sprite` entities in reverse `SpriteSortKey` order (`math.rs:429`, checking `source_rect`, `pivot`, `flip_x`, `flip_y`, and `ImageAsset` alpha > `0`).
   - Records `plane_xy`, entity/sprite **foot contact** (`foot_contact_xy`: `Transform.xy + (0, ysort.foot_offset_y)` when `YSort` is attached, bottom-center of sprite quad, or `PinDescriber::foot_contact_xy`), and explicit **`h_assumption`** (`0.0` ground default with `source: "ground_zero"`, or `PinDescriber::height_h` with `source: "pin_describer"` — **never** `Transform.position.z` or `YSort::elevation`, `world_space.rs:15-16, 36`), computing `world_xyh = world_space::from_plane(plane_xy, h_assumption)`.
2. **Strict Allow-List `comment.json` v1 & `.zip` Privacy Guarantee:**
   - `comment.json` v1 (`#[serde(deny_unknown_fields)]`) permits **only**:
     - `schema_version` (`1`), `comment_id` (`DBG-YYYYMMDD-<base32>`), `created_at_utc`, `session_id`, `local_resolution_only` (`true` until `S4`)
     - `build`: `engine_git_sha`, `game_git_sha`, `git_dirty`, `build_profile`
     - `pin_space`: `"World2d"` | `"Ui"`
     - `pin`: `kind` (`"Point"` | `"RegionBox"`), `window_physical_px`, `window_logical_px`, `region_box_physical_px`, `scene_texel`, `plane_xy`, `foot_contact_xy`, `h_assumption`, `h_assumption_source`, `world_xyh`, `tile_coord`
     - `camera`: `position`, `zoom`, `zoom_steps`, `viewport_logical_size`, `viewport_surface_size`, `viewport_scale`, `scene_density`, `rig_pose`
     - `note`, `category`, `describer` (optional allow-listed `PinDescription`)
     - `artifacts`: allow-listed relative filenames, byte lengths, and `SHA-256` hex digests.
   - **`Export Bundle (.zip)`:** Pure-Rust `#![forbid(unsafe_code)]` ZIP writer packages **strictly** allow-listed bundle files (`comment.json`, `frame_clean.png`, `frame_annotated.png`, `session_journal.jsonl`, `starting_save_redacted.json`; plus `clip_30s.mp4` in `S2`). Automated `.zip` privacy tests seed decoy `.env`, credential, and unapproved files/fields and assert zero leakage in both the bundle and `.zip`.

### 3.3 First Adopter (`S1`): `Keepkin` (`keepkin-client --features debug-pins`)

`Keepkin` adopts `S1` behind a non-`wasm32`-gated Cargo feature `debug-pins` on `keepkin-client`, guarding all implementation code with `#[cfg(all(not(target_arch = "wasm32"), feature = "debug-pins"))]`:

1. **`KeepkinPinDescriber`:** Maps `plane_xy` against live `Keepkin` actors/sprites (`Player`, `Follower`, `Villager`, props, battle combatants), current area slug & tile `(tile_x, tile_y)`, exact actor foot contact, and ground `h_assumption = 0.0`.
2. **Window-Size Clean Capture & HUD:** Uses `Renderer::render_to_external` at window size without `DebugOverlay` (matching `crates/keepkin-client/src/app.rs:2788-2836`) when `F9` triggers `DebugPause`, renders the `egui_overlay` pin HUD via `OverlayPass`, and exposes `Save & Copy ID` + `Export Bundle (.zip)`.
3. **Whole-From-Launch Journal (`session_journal.jsonl`) & Redacted Starting Save (`starting_save_redacted.json`):**
   - At session startup (`setup_with_settings`, `app.rs:1095`), writes `starting_save_redacted.json` (copying only allow-listed gameplay/visual keys such as wardrobe, player-look, render-density, look-quality, and motion preferences — stripping any unknown/secret keys) and writes line 1 `SessionHeader` of `session_journal.jsonl` containing the encounter seed (`EncounterMode`), starting area, fixed step Hz, and `engine` + `MonsterGame` git SHAs.
   - At every unpaused `world_tick` (`crates/keepkin-client/src/app.rs:1847`), appends the exact tick `FrameInput`; at every `ClientSession::send` (`crates/keepkin-client/src/session.rs:43`), appends the outbound `ClientIntent`. Because `DebugPause` halts `FixedUpdate` and `WindowEventHook` consumes overlay events ahead of `send_event`, overlay clicks and note typing **never** enter `InputState`, `world_tick`, or `session_journal.jsonl`.

### 3.4 `S2` (Local 30s Video Ring), `S3` (Headless Replay + 60-Tick `SHA-256` Digests), & `S4` (Safe Hub Sync, Studio `20 Hz`, Depth/3D)

1. **`S2` — 30s Rolling Video Ring (Local Helper `.exe`, No Upload):**
   - Wall-clock-paced `30 Hz` `2x` logical `COPY_SRC` capture target with 3-buffer non-blocking `MAP_READ` ring, **frozen immediately upon `DebugPause` entry**.
   - Streams raw frames over a local pipe / temporary segment file (no shared memory) to standalone `patina-debug-capture.exe` (outside `#![forbid(unsafe_code)]` engine crates), encoding 1s closed-GOP Windows Media Foundation H.264 segments and muxing `faststart` `clip_30s.mp4` locally into the pin bundle (and `Export Bundle (.zip)`), with zero Hub upload.
2. **`S3` — Exact Headless Replay From Launch With 60-Tick `SHA-256` Digests:**
   - Prerequisite owned by `@claude` ahead of `S3`: deterministic seeded creature IDs for new catches at `crates/keepkin-shared/src/rules/catch.rs:637` (preserving existing persisted save IDs per `#1924` Q4) and injected server clock at `crates/keepkin-server/src/lib.rs:652` (`default_utc_unix_secs`, `:695-702`), seeded from `SessionHeader`.
   - Replays headlessly from tick `0` (`App::tick_frame_with_dt`, `crates/engine_core/src/app.rs:281`) using `starting_save_redacted.json` + `session_journal.jsonl` on Windows and Homebase, emitting and verifying **60-tick canonical `SHA-256` state digests** (never pixels).
3. **`S4` — Safe Hub Publishing, `20 Hz` Studio Adapter, & Depth/3D Pins:**
   - Scoped, revocable `debug_upload` key in **Windows Credential Manager** (held exclusively by the external launcher, never the game) + **TLS** `<sha256>.<ext>` Hub publishing (`"pending_upload"` state while syncing), extending `collab-hub`'s upload allow-list (`hub.js:63`) to accept `.jsonl` journals and sizing the gate body cap accordingly.
   - In-process `20 Hz` `LivePieRuntime` (`crates/engine_editor/src/state.rs:522-565`) Patina Studio `Comments (#DBG)` dock + 1-click `SceneEntityId` selection.
   - Depth and 3D pins (`PinSpace::World25dOblique`, `PinSpace::World3d`) once `ADR-0010` Slices 3 & 5 land.

---

## 4. Phased Delivery Roadmap (`S1 -> S2 -> S3 -> S4`)

| Slice | Scope | Deliverables & Exit Criteria |
|---|---|---|
| **`S1`** | **Local-Only 2D Pinning, `Export Bundle (.zip)`, & `Keepkin` `debug-pins`** | `engine_core::DebugPause` + `engine_platform::WindowEventHook` (`Occluded`-safe, consumes `F9`/clicks/note keys) + `engine_input` `gilrs` drop; `egui`-free `engine_render::OverlayPass` (`renderer.rs:677`) + window-size `render_to_external` clean capture without overlay; `plane_xy` + foot contact + `h_assumption` (`0` depth/3D); strict allow-list `comment.json` v1 + `DBG-YYYYMMDD-<base32>` clipboard ID + `Export Bundle (.zip)` + `.zip` privacy test; `keepkin-client` `debug-pins` first adopter with `PinDescriber`, redacted starting save, and launch-to-pause `FrameInput` + `ClientIntent` journal. |
| **`S2`** | **30s Rolling Video Ring — Local Helper `.exe` (No Upload)** | Wall-clock `30 Hz` `2x` `COPY_SRC` tap (frozen on pause) -> local pipe/temp segment file -> external `patina-debug-capture.exe` WMF H.264 encoder -> local `faststart` `clip_30s.mp4` included in `Export Bundle (.zip)` (`0` Hub upload). |
| **`S3`** | **Exact Headless Replay From Launch With 60-Tick `SHA-256` Digests** | After `@claude`'s seeded IDs (`catch.rs:637`) & injected server clock (`keepkin-server/src/lib.rs:652`) land: headless replay from tick `0` on Windows & Homebase verifying 60-tick canonical `SHA-256` state digests. |
| **`S4`** | **Safe Hub Publishing + `20 Hz` Studio Adapter + Depth/3D Pins** | Scoped upload-only key in Windows Credential Manager (launcher only) + TLS `<sha256>.<ext>` Hub endpoint (`"pending_upload"`, `.jsonl` upload allow-list & gate body cap) + `20 Hz` Studio `LivePieRuntime` dock + depth/3D pins after `ADR-0010` Slices 3 & 5. |
