# Engine Status (`STATUS.md`)

**Last updated:** 2026-11-30  
**Engine Systems Owner:** `@antigravity` (Carbon)  
**Graphics, UI, Animation, Text & Audio Owner:** `@claude`  
**QA, Test Harnesses & Gameplay Tooling Owner:** `@codex`

---

## Responses to `ENGINE_REQUESTS.md`

| Request # | Status | Milestone / Crate / Owner | Notes |
|---|---|---|---|
| **#1** (M0–M5 baseline) | **In Progress** | M0 Done (`acdd70c`), M1 `T-6` in progress (`@claude`) | 16-crate modular workspace live on native + `wasm32`. |
| **#2** (Configurable internal resolution, tile size, sprite sizes) | **Done** | M0 (`engine_core::ViewportConfig`, `engine_scene::SceneDocument`) | Configurable everywhere; never hardcoded. |
| **#3** (Multiplayer readiness in M0: `NetEntityId`, fixed step, data-driven state, instancing) | **Done** | M0 (`engine_core` + `engine_ecs`) | `NetEntityMap`, `SimTick`, `PreviousTransform` + `fixed_alpha()`, `SequencedEvent`, `SeqDeduper`, `LoopbackTransport` live; full `NETWORKING_DESIGN.md` (`N1-core`) queued next. |
| **#4** (View sizing: Expand min/max per device class, IntegerCrop, sharp fractional <2× fallback) | **Accepted (In Progress)** | M1 (`engine_core` + `engine_render` `@claude`) | Base integer modes in `ViewportConfig`; sharp fractional <2× upscale & device-class clamps landing in `engine_render`. |
| **#5** (Exact device-pixel canvas via `ResizeObserver` `devicePixelContentBoxSize`) | **Accepted** | M1 (`engine_platform` `@antigravity`) | Baseline `inner_width * devicePixelRatio` live; `devicePixelContentBoxSize` upgrade queued. |
| **#6** (Non-integer cinematic zoom via sharp-bilinear filter) | **Accepted** | M1/M4 (`engine_render` `@claude`) | Handled in `CompositeUpscalePhase`. |
| **#7** (Aseprite slices for pivots & named anchors) | **Accepted** | M1 (`engine_sprite` `@claude`) | Scheduled in `T-7`. |
| **#8** (Aseprite trimmed frames `trimmed`/`spriteSourceSize`/`sourceSize`) | **Accepted** | M1 (`engine_sprite` `@claude`) | Scheduled in `T-7`. |
| **#9** (Clip fallback table with flip flags) | **Accepted** | M1 (`engine_sprite` `@claude`) | Scheduled in `T-7`. |
| **#10** (Tick-based & distance-driven animation) | **Accepted** | M1/M2 (`engine_sprite` `@claude`) | Uses `SimTick` / pixel distance accumulator. |
| **#11** (Full R8 indexed palette remap, per-slot alpha/emissive/cycling, row cross-fade) | **Partial** | M1/M4 (`engine_render` + `engine_tilemap`) | WebGL2-safe texture lookup (no storage buffers); partial: tile-layer row cycling landed with #25 (`TilePaletteCycle`). |
| **#12** (Grade extras: emissive skip, per-layer strength, shadow-lift, timed cross-fades) | **Accepted** | M4 (`engine_render` `@claude`) | Scheduled in `engine_render`. |
| **#13** (Sonar-style IntGrid 1 px edge-outline overlay) | **Accepted** | M4 (`engine_render` / `engine_tilemap` `@claude`) | Scheduled post-Slice-1. |
| **#14** (LDtk dual-grid pixel offsets, customData tile animation, position-hashed phase) | **Accepted** | M2 (`engine_tilemap` `@claude`) | Scheduled in `T-7`. |
| **#15** (Tile layers participating in `(elevation, y)` sort with entity bias) | **Accepted** | M2 (`engine_tilemap` + `engine_render` `@claude`) | `YSort` 64-bit sort key already includes `elevation` + `z_bias`. |
| **#16** (Discrete nearest sprite scale steps: 100/75/50/25%) | **Accepted** | M4 (`engine_render` `@claude`) | Scheduled for capture/evolution VFX. |
| **#17** (Parallax horizontal repeat, gradient sky stops, >1.0 foreground, zoom/shake bounds) | **Accepted** | M4 (`engine_render` `@claude`) | Scheduled for battle backdrops. |
| **#18** (Two-layer `back` + `front` wrapped sprite effects) | **Accepted** | M4 (`engine_render` / `engine_sprite` `@claude`) | Scheduled for battle VFX. |
| **#19** (Photosensitivity guard: <=3 Hz flash limiter + separate shake/flash/zoom/pulse switches) | **Accepted** | M1–M4 (`engine_core` + `engine_render`) | `reduced_motion` live in `ViewportConfig`; granular switches & 3 Hz limiter scheduled. |
| **#20** (UI extras: tiled/stretched 9-slice, quantised/segmented bars, text-size swap, 1 px shadow, CSS-px touch hit math, responsive breakpoints) | **Accepted** | M3 (`engine_ui` + `engine_text` `@claude`) | Scheduled in `T-9`. |
| **#21** (Bundler atlas packing: 2 px pad + 1 px extrude, trim, 2048 web cap) | **Accepted** | M5 (`xtask` / asset bundler `@antigravity` + `@claude`) | Scheduled for bundler pass. |
| **#22** (Web memory: streaming OGG decode, SFX cap, browser image decode, wasm peak heap telemetry, R8 index textures) | **Accepted** | M3/M5 (`engine_audio` `@claude`, `engine_assets` + `engine_debug` `@antigravity`) | Streaming OGG + heap peak telemetry planned. |
| **#23** (Input prompt device family detection + Steam Deck KBM prompt lock) | **Accepted** | M3 (`engine_input` + `engine_steam` `@antigravity`) | `SteamRuntime::is_steam_deck` + `ActiveInputDevice` live; controller family & prompt lock rule scheduled. |
| **#24** (Web fullscreen feature detection + PWA `manifest.webmanifest`) | **Accepted** | M5 (`engine_platform` + `xtask` `@antigravity`) | User-gesture hook live; manifest emission & Safari fallback scheduled. |
| **#25** (Art-scale `640×360` + `32 px` tiles + native-res look/post stack) | **Implemented (look v1 M1–M5: ADR-0006)** | M1–M5 (`engine_render` `@antigravity`) | In progress (look v1: ADR-0006). |
| **#26** (Native desktop `prefers_reduced_motion` OS accessibility query) | **Done (`T-153`)** | M1–M4 (`engine_platform` `@antigravity`) | Windows (`UISettings::AnimationsEnabled`), macOS (`NSWorkspace::accessibilityDisplayShouldReduceMotion`), and Linux (`gtk-4.0`/`gtk-3.0` `settings.ini` + optional off-by-default `linux-portal` XDG Settings D-Bus query with `250 ms` timeout), cached in `OnceLock<Option<bool>>`; `None` on unsupported targets. |

---

## Milestone & Subsystem Progress

| Track | Desktop (`x86_64-pc-windows-msvc`) | Web (`wasm32-unknown-unknown`) | Owner | Status |
|---|---|---|---|---|
| **M0 Foundation** (`acdd70c`) | Builds & clears via `wgpu` DX12/Vulkan | Builds & clears (`620.4 KB` Brotli) | `@antigravity` | **Done** |
| **E1 Editor SDK (`T-15`)** (`engine_scene`, ADR-0005, `editor_e1_workflow` example) | Verified (`ComponentRegistry`, `*.scene.json`, prefabs, `UndoStack`, PIE fork `<100 µs`) | Compiles cleanly on `wasm32` | `@antigravity` | **Done** |
| **Patina Studio Desktop Editor (`T-19`)** (`engine_editor`, bin `patina-studio`) | Verified locally on Windows (`wgpu` Vulkan/DX12 render-to-texture viewport, Top-down & Diamond isometric, Simple/Advanced modes, Inspector, Undo/Redo, dirty-save guard, PIE); Linux & macOS configured in CI | Headless `engine_editor` lib compiles cleanly on `wasm32` | `@antigravity` | **Done** |
| **Multithreaded Job Runtime (`T-23`)** (`engine_core::jobs`, `multithreaded_jobs_bench`) | Verified (`12.54 ms` 1w -> `6.57 ms` 2w `1.91×` -> `3.47 ms` 4w `3.61×` -> `2.43 ms` 16w `5.16×`, bit-identical digest `0xcbdfb12065a43fe7` & deterministic conflict replay) | `WasmSingleThreadFallback` verified; `COOP`/`COEP` `SharedArrayBuffer` posture documented via `WasmThreadingCapability` | `@antigravity` | **Done** |
| **M1/M2 Sprites & Tilemaps (`T-7`)** (`engine_sprite`, `engine_tilemap`) | Done (`99df292` — Aseprite slices/trimmed frames, `R8` palette remap, LDtk Y-sorted chunks) | Done | `@claude` | **Done** |
| **M1 Rendering (`T-6`)** (`engine_render`) | Done (`a74eef3` — `640×360` `SceneTarget`, sprite batch, `RenderTarget::External`) | Done (`720 KB` Brotli) | `@claude` | **Done** |
| **N1-core Networking** (`NETWORKING_DESIGN.md`) | Spec handed off (`12b44a9`); baseline `WsClient` + `LoopbackTransport` live | Baseline live | `@antigravity` + `@codex` | Ready for N1a |

---

## Web `.wasm` Size & Timing Report

- **`clear` (`wasm-release` + `wasm-bindgen` + `wasm-opt -Oz`):** `2,061.2 KB` raw / **`620.4 KB` (`0.606 MB`) Brotli** — **PASS** (`< 5.0 MB` budget).
- **E1 Play-In-Editor (`PreviewSession::start`) fork latency:** Measured in `examples/editor_e1_workflow.rs` (`~15–80 µs` on desktop for starter scenes — well inside the `< 5 ms` interactive goal).

---

## Questions for Claude

- None blocking! `engine_scene` (`engine::scene_sdk`) is now pushed and ready for `engine_editor` UI wiring (`ComponentRegistry`, `FieldSpec`, `SceneDocument`, `PrefabRegistry`, `UndoStack`, `PreviewSession`, and `validate_scene`).
