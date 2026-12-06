# Engine Architecture

## Overview

`engine` is a modular, game-agnostic Rust game engine (Rust 2024 edition, stable) targeting **WebAssembly (`wasm32-unknown-unknown`)** in desktop and mobile browsers alongside **native desktop** (Windows first for Steam/Steam Deck, plus Linux and macOS).

Phase 1 delivers pixel-perfect **2D and top-down 2.5D** rendering, retained pixel-art UI, LDtk tilemaps, Aseprite animations, BMFont text, OGG/WAV audio (whole-file decode; stream-decoding long music is deferred, `ENGINE_REQUESTS` #22), action-mapped cross-device input, async asset loading with per-area bundle lists, and binary WebSocket networking. Every foundational data structure (`Transform`, the (X, Y, H) world-space contract with `SceneView::view_proj` / `view_proj_oblique`, depth attachments, and modular render phases) is designed so **Phase 2 (3D meshes, materials, and hybrid 2D-in-3D dioramas)** slots in without breaking existing 2D APIs.

---

## Crate Dependency Graph

Each arrow lists a crate's direct engine dependencies, as declared in its `Cargo.toml`. The `engine` facade depends on `engine_core` and `engine_ecs` always and on every other runtime crate behind a Cargo feature (`engine_editor` is not part of it).

```text
engine (facade, feature-gated re-exports)
│
├─ engine_ui ────────► engine_text, engine_input, engine_render, engine_platform, engine_assets, engine_ecs, engine_core
├─ engine_text ──────► engine_render, engine_assets, engine_core
├─ engine_sprite ────► engine_render, engine_assets, engine_ecs, engine_core
├─ engine_tilemap ───► engine_render, engine_assets, engine_ecs, engine_core
├─ engine_debug ─────► engine_render, engine_ecs, engine_core          (opt: debug)
├─ engine_render ────► engine_camera, engine_platform, engine_assets, engine_ecs, engine_core
├─ engine_audio ─────► engine_platform, engine_assets, engine_core
├─ engine_input ─────► engine_platform, engine_core
├─ engine_script ────► engine_scene, engine_core
├─ engine_scene ─────► engine_ecs, engine_core
├─ engine_platform ──► engine_core
├─ engine_assets ────► engine_core
├─ engine_net ───────► engine_core                                     (opt: net)
├─ engine_steam ─────► engine_core                                     (opt: steam, desktop-only)
├─ engine_ecs ───────► engine_core
├─ engine_camera                                                        (no engine deps; glam, serde, libm)
└─ engine_core

engine_editor (Patina Studio; not in the facade) ──► engine_script, engine_scene, engine_net, engine_ecs, engine_core
```

### Crate Responsibilities

| Crate | Purpose | Web (`wasm32`) | Desktop |
|---|---|---|---|
| `engine_core` | App builder, `Plugin` trait, fixed/variable `Time` & `Stage` schedule, typed `Resources`, double-buffered `Events<T>`, `SceneStack` (`push`/`pop`/`switch`), 3D-ready `Transform` (`Vec3`, `Quat`, `Vec3`), (X, Y, H) world-space contract + light-direction helpers (`world_space`), `WorldClock` (continuous day/hour/year, server sync), shared `Environment` resource (opt-in `EnvironmentPlugin`), logging, local KV `Storage` | Yes (`localStorage`, `console`) | Yes (JSON config dir, `stderr`) |
| `engine_ecs` | `hecs`-backed entity-component `World`, `CommandBuffer`, parent-child hierarchy transform propagation | Yes | Yes |
| `engine_assets` | Reference-counted typed `Handle<T>` (an `AssetId<T>` plus a shared reference guard), async `AssetServer`, `AssetManifest` with cache-busting filenames and per-area bundle lists (`AssetManifest::bundle_paths`), file-timestamp hot-reload; `AtlasAsset` holds raw atlas descriptor bytes only (no atlas loader yet) | Yes (`fetch`) | Yes (filesystem + hot-reload) |
| `engine_platform` | `winit` window lifecycle (`PlatformPlugin`, `WindowConfig`, `WindowResource`), `WindowMode` fullscreen/borderless/windowed, vsync preference, DPI scale factor, Steam Deck `1280×800` preset (`WindowConfig::steam_deck`), web `<canvas>` attachment and resize, `visibilitychange` tab-hidden pause, orientation, `RawInputEvent` forwarding, synchronous WebAudio user-gesture unlock, `prefers_reduced_motion` (OS/browser reduced-motion query across web `matchMedia`, Windows `UISettings`, macOS `NSWorkspace`, and Linux GTK `settings.ini` + optional `linux-portal` XDG Settings D-Bus portal; cached once on native, `None` where unknown) | Yes | Yes |
| `engine_input` | Keyboard, mouse, gamepad (`gilrs` / Web Gamepad API), touch, `ActionMap` with runtime rebinding, last-used device detection (`ActiveInputDevice`, read through `InputState::active_device`), virtual D-pad & touch action buttons | Yes | Yes |
| `engine_render` | `wgpu` renderer (WebGPU + mandatory WebGL2 fallback; DX12/Vulkan/Metal), low-res `SceneTarget` with `(W+2)×(H+2)` sub-pixel margin, `Letterbox`/`Expand`/`IntegerCrop` integer scaling, `SpriteBatcher`, atlas frames via `Sprite::source_rect` (`SpriteRect`), Y-sort + `elevation` + `z`, `SpritePalette` indexed remap, the ADR-0006 look stack (cast shadows, 3D-LUT grade, sway, native-resolution `PointLight2d` lights, bloom, fog, vignette), ADR-0007 lighting v1 data (`LightingSettings` (off by default), lights, `LightProxy`, `extract_lighting`; passes *planned, T-136 L3-L10*), `Camera2d` (integer zoom) + `CameraSnap` whole-texel snap, the opt-in `CameraRigPlugin` adapter for the ADR-0009 camera rig (`CameraRigComponent`, `CameraFollow`, `CameraZoom`, `CameraCommandQueue`), `ViewportLayout::zoom_scales`/`zoomed` and the zoom render path (`CameraZoom` on the rendered camera → `ExtractedViewZoom`: the zoomed layout scissored to the unzoomed aperture, bars from the pass clears, logical-px post widths scaled by S/S′, a 4-slot scene-size resource cache; `ViewportLayout::visible_rect` for picking), `SceneView::view_proj_oblique` for the (X, Y, H) mesh path (unused until T-137 P8); particles *(planned, T-137 P4)*; `ParallaxLayer`s and `ScreenTransition`s *(planned)* | Yes | Yes |
| `engine_camera` | Deterministic, GPU-free and ECS-free camera rig (ADR-0009): Lock or critically damped spring follow with dead zone and speed cap, slew-limited lookahead, whole-quantum kicks and held rumbles with caps, room and overrun, exact-extent bounds with a finite soft band and blends, rest snap and SubPixel/SceneTexel/WholePx quantization, a shot stack and cuts, integer zoom-step maths, reduced-motion preferences, `CameraTrace` and replays. Depends only on `glam`, `serde` and `libm`; its tests also run on `wasm32-wasip1` | Yes | Yes |
| `engine_sprite` | Aseprite JSON (Hash & Array) + fixed-grid sheet loader, named tags/clips, loop/ping-pong/reverse playback, frame events | Yes | Yes |
| `engine_tilemap` | LDtk JSON loader (worlds, levels, tile/auto layers, `IntGrid` collision/terrain, entities + typed fields), animated tiles, chunked GPU batching, O(1) spatial queries, hot-reload | Yes | Yes |
| `engine_text` | AngelCode BMFont (`.fnt` + PNG) & fixed-grid bitmap fonts, kerning, word-wrap, alignment, inline colour spans, `Typewriter` reveal with per-character blip callbacks | Yes | Yes |
| `engine_ui` | Retained pixel-art UI at independent integer scale: 9-slice panels, buttons, labels, progress/HP bars, icons, scrollable lists/grids, modal stack, JSON themes, 2D focus navigation + mouse + minimum touch hit targets | Yes | Yes |
| `engine_audio` | Permissive-licensed audio mixer (`cpal` on desktop, WebAudio `AudioContext` on web with automatic unlock on first gesture), `lewton` OGG Vorbis + `hound` WAV, sidecar JSON loop points, crossfades, stingers, 4 buses (`Master`, `Music`, `Sfx`, `Voice`), polyphony & pitch variation | Yes | Yes |
| `engine_net` | Game-agnostic binary WebSocket transport (`tungstenite` worker on desktop, `web_sys::WebSocket` on web), exponential backoff reconnect, connection events, bounded send queue with back-pressure | Yes | Yes |
| `engine_scene` | E1 scene SDK (ADR-0005): `ComponentRegistry` / `FieldSpec`, versioned `SceneDocument` (`*.scene.json`) and `PrefabDocument` (`*.prefab.json`), reversible `EditorCommand`s with an `UndoStack`, `SceneValidator`, Play-In-Editor `PreviewSession`, LDtk entity metadata | Yes | Yes |
| `engine_script` | Patina Script (`.pscript`) compiler, lossless Cards ↔ Text projection, `BehaviorRegistry`, offline manual, deterministic fixed-tick runtime | Yes | Yes |
| `engine_debug` | Optional (`--features debug`) `DebugPlugin` that collects data only: `FrameDiagnostics` (FPS, rolling frame times, p95, entity count and a sample of up to 64 entities), `RenderStats` (draw calls, sprites) and a `DebugGizmos` queue copied into the render world. The `egui` overlay (the `egui_overlay` feature has no code yet), gizmo drawing and the tile-chunk counter are *not built yet* | Yes | Yes |
| `engine_steam` | Optional desktop-only Steamworks integration (`--features steam`), isolated behind `cfg(not(target_arch = "wasm32"))` | Excluded | Optional |
| `engine_editor` | Patina Studio (`patina-studio` binary): desktop scene, prefab and level editor (`egui` + `wgpu`) built on `engine_scene` and `engine_script`; not re-exported by the facade and never a runtime dependency | Data modules only (UI is desktop-only) | Yes |
| `engine` | Thin facade crate re-exporting sub-crates behind granular Cargo features: default `platform`, `assets`, `input`, `scene`, `script`, `camera` (implied by `render`), `render`, `sprites`, `tilemap`, `text`, `ui`, `audio`; opt-in `linux-portal`, `net`, `debug`, `steam` | Yes | Yes |
| `xtask` | Workspace build CLI (`web-build`, `web-serve`, `size-report`) bundling wasm via `wasm-bindgen-cli-support` and measuring raw + Brotli `.wasm` sizes | Host tool | Host tool |

---

## Execution Frame Lifecycle

Each tick executes deterministic stages so simulation, UI, and rendering remain decoupled:

1. **Platform & Input Pump (`PreUpdate`):** Poll `winit` window/touch/gamepad events, update `ActionMap` and the active input device (`ActiveInputDevice`), check desktop asset hot-reload timestamps, pump async asset & WebSocket queues. If browser tab is hidden (`visibilitychange`), pause simulation deltas cleanly. The opt-in `EnvironmentPlugin` advances `WorldClock` and refreshes `Environment` here (with `ClockTick::Fixed`: once per fixed tick in `FixedPreUpdate` instead).
2. **Fixed Simulation Loop (`FixedPreUpdate`, `FixedUpdate`, `FixedPostUpdate`):** Accumulate frame delta (clamped to prevent spiral-of-death) and step the fixed stages + top active `Scene` fixed hooks at a configurable fixed rate (default `60 Hz`). Computes `Time::fixed_alpha()` in `[0.0, 1.0)` for smooth visual interpolation. The opt-in `CameraRigPlugin` steps the camera rig as the last `FixedPostUpdate` system (ADR-0009).
3. **Variable Update (`Update` & `PostUpdate`):** Step animations, typewriter text, UI focus/layout, games' own camera writes, and transform hierarchy (`Transform` -> `GlobalTransform`); `camera_rig_apply` writes `Camera2d` from the camera rig in `PostUpdate`. Particle emitters are *planned* (T-137 P4).
4. **Modular Render Pipeline (`Extract`, then `Render`):** walks `RenderPhase::ORDERED`:
   - **Phase 1 — `Opaque3d`** *(reserved: lighting v1 light-space prepasses (occlusion maps) are planned here; meshes will be drawn inside `World2d` after the ground batches (ADR-0007) with the `SceneView::view_proj_oblique` camera (ADR-0008))*.
   - **Phase 2 — `World2d`:** Visible tilemap chunks and Y-sorted + elevation-ordered sprites (with optional indexed palette remap and the cast-shadow resolve, ADR-0006) into the `(W+2)×(H+2)` `Rgba8Unorm` low-res `SceneTarget` at integer-snapped camera coordinates (parallax layers *planned*; particles *planned, T-137 P4*).
   - **Phase 3 — `LightingAndGrade`:** Low-resolution 3D-LUT colour grade with time-of-day cross-fades (ADR-0006). Point lights are drawn later, additively, at native resolution (`PostLights`).
   - **Phase 4 — `Transition`** *(reserved)*: screen-space pixel transitions (fade, wipe, mosaic, flash).
   - **Phase 5 — `CompositeUpscale`:** Nearest-neighbour integer upscale to physical swapchain (`Letterbox`, `Expand`, or `IntegerCrop`), shifting by the fractional sub-pixel camera remainder `-cam_frac * scale` for shimmer-free smooth scrolling, with exact sRGB output compensation. While the rendered camera has a `CameraZoom` above 0 steps, the frame uses the zoomed layout (a larger integer scale over a smaller cached scene) scissored to the unzoomed aperture, with the bars from the pass clear; the UI keeps its scale (ADR-0009 §10).
   - **Phase 6 — native post stack** (only when active, through a `PostTarget`, ADR-0006): `PostLights` (additive, quantised point lights), `PostBloom` (world-anchored dual-filter bloom) and `PostFog` (fused fog + vignette + bloom-add resolve); `PostContactShadows` and `PostDepthOfField` are reserved.
   - **Phase 7 — `Ui`:** Retained pixel-art UI rendered at its own independent integer scale and composited crisp-nearest over the scene.
   - **Phase 8 — `DebugOverlay`** *(reserved)*: developer HUD & gizmos (`#[cfg(feature = "debug")]`).
5. **Cleanup (`Last`):** User cleanup systems, deferred `SceneStack` commands, and the double-buffered `Events<T>` swap.

---

## World Space, Clock, and Environment (ADR-0008)

- **Lighting space (X, Y, H):** X = world x (east, screen right), Y = ground depth (+Y toward the viewer, screen down), H = height in world px; `Vec3.z` holds H and is never `Transform.position.z` (which stays depth-only). A point is drawn on the 2D world plane at (X, Y − H); a texel drawn at plane y `y_s` with height H has ground Y = `y_s + H`; the depth key is Y + H. Helpers live in `engine_core::world_space` (GPU-free, server-safe). Sprites stay on `SceneView::view_proj`; `SceneView::view_proj_oblique` projects (X, Y, H) for the future mesh path (T-137 P8).
- **Light directions:** unit vectors toward the light, from a compass azimuth (clockwise from screen-up north) and an elevation (`light_direction`), or from the on-screen shadow angle (`from_shadow_screen_angle`). Ground shadows move by `d = −horiz(L) / tan(elevation)` per unit of height (`shadow_offset_per_height`).
- **`WorldClock`:** deterministic, wall-clock-free continuous time (`i64` day + `f64` seconds-of-day, 86 400 world seconds per day) with a configurable day length, time scale, pause and calendar (`SeasonPosition` for generic seasons). Servers advance it from their own step and send `WorldClock::authority_state`; clients `sync_state` / `sync_to` it, slewing small errors (never running backwards) and snapping large ones, on the first sync, or while stopped.
- **`Environment`:** the shared, read-only-for-consumers resource (clock snapshot + weather summary that defaults to clear and calm, with `revision` / `weather_revision` change counters) that lighting, particles, post, audio and camera will read. `EnvironmentPlugin` (opt-in) writes the clock part each frame; the atmosphere system (T-137 P5, planned) will write the weather. Nothing reads it yet, so it changes no pixel.

---

## Lighting v1 (ADR-0007)

- **Model** (design; the passes are planned, T-136 L3-L10): directional lights (`DirectionalLight`), a hemispherical `SkyLight`, unshadowed point (`PointLight2d` + `LightHeight`) and spot (`SpotLight`) lights, contact occlusion, and emissive texels (`SpriteEmissive`), lit relative to a `LightReference` rig so the reference rig reproduces the painted art byte for byte.
- **Shadows** (design, planned; today's shadows are still the ADR-0006 silhouettes) come from `LightProxy` parts (box, gable, cylinder, ellipsoid, capsule, silhouette slab) standing on each sprite's foot, rendered into one occlusion map per shadowed light; receivers reconstruct their height from the proxy and test the map.
- **Gating:** `LookSettings::lighting` (disabled by default) resolves to `ActiveLook::lighting` (`Off`, `ProxyMask` on Low, `Lit` on Medium/High, capped by `gl_quality_cap` and `mode_cap`). `extract_lighting` runs between `extract_look` and `extract_sprites`; `extract_sprites` fills `ExtractedLitSprites`. With lighting off nothing is queried or allocated.
- **Status:** milestone L1 (data, gating, extract, counters, and the float32 CPU mirror, bit-exact against the reference on generic fixtures) is built and changes no pixel; the passes are planned (T-136 L3-L10). Decisions are mirrored on the CPU (`engine_render::lighting::cpu`) and checked reference → mirror → GPU.

---

## Architecture Decision Records (ADRs)

- [ADR-0001: World Model — `hecs` ECS, Typed Resources, and Scene Stack](docs/adr/0001-world-model-ecs-and-scene-stack.md)
- [ADR-0002: Renderer Structure — Pixel-Perfect Pipeline, WebGL2 Compatibility, and Phase 2 3D Path](docs/adr/0002-renderer-structure-pixel-perfect-and-3d-path.md)
- [ADR-0003: Asset Contract, Streaming Bundles, and Permissive Audio Stack](docs/adr/0003-asset-formats-streaming-and-audio-licensing.md)
- [ADR-0004: Retained Pixel-Art UI System](docs/adr/0004-retained-pixel-art-ui.md)
- [ADR-0005: Reflection, Versioned Scene Documents, and E1 Editor SDK](docs/adr/0005-reflection-scene-document-and-editor-sdk.md)
- [ADR-0006: Overworld Look Stack — Cast Shadows, 3D-LUT Grade, Sway, and Fused Native Post](docs/adr/0006-look-stack.md)
- [ADR-0007: Lighting v1 — Light Model, Proxy Shadows, Lit World2d, and a Light-Driven Day/Night Rig](docs/adr/0007-lighting-v1.md)
- [ADR-0008: World-Space Contract, World Clock, and Environment](docs/adr/0008-world-space-clock-environment.md)
- [ADR-0009: Deterministic Camera Rig (Follow, Lookahead, Shake, Bounds, Zoom Steps, Shots)](docs/adr/0009-camera-rig.md)
