# Engine Architecture

## Overview

`engine` is a modular, game-agnostic Rust game engine (Rust 2024 edition, stable) targeting **WebAssembly (`wasm32-unknown-unknown`)** in desktop and mobile browsers alongside **native desktop** (Windows first for Steam/Steam Deck, plus Linux and macOS).

Phase 1 delivers pixel-perfect **2D and top-down 2.5D** rendering, retained pixel-art UI, LDtk tilemaps, Aseprite animations, BMFont text, streaming OGG/WAV audio, action-mapped cross-device input, async asset bundles, and binary WebSocket networking. Every foundational data structure (`Transform`, `CameraProjection`, depth attachments, and modular render phases) is designed so **Phase 2 (3D meshes, materials, and hybrid 2D-in-3D dioramas)** slots in without breaking existing 2D APIs.

---

## Crate Dependency Graph

```text
                       ┌──────────────────────┐
                       │  engine (facade)     │
                       │  feature-gated API   │
                       └──────────┬───────────┘
         ┌───────────┬────────────┼────────────┬───────────┬───────────┐
         ▼           ▼            ▼            ▼           ▼           ▼
   engine_ui   engine_tilemap engine_sprite engine_audio engine_net engine_debug
         │           │            │            │           │        (opt: debug)
         ▼           ▼            ▼            │           │
    engine_text ─────┴────────────┤            │           │        engine_steam
                                  ▼            │           │        (opt: steam,
                            engine_render      │           │         desktop-only)
                                  │            │           │
                            engine_window      │           │
                                  │            │           │
                            engine_input       │           │
                                  │            ▼           │
                            engine_assets ◄────┘           │
                                  │                        │
                            engine_ecs                     │
                                  │                        │
                            engine_core ◄──────────────────┘
```

### Crate Responsibilities

| Crate | Purpose | Web (`wasm32`) | Desktop |
|---|---|---|---|
| `engine_core` | App builder, `Plugin` trait, fixed/variable `Time` & `Schedule`, typed `Resources`, double-buffered `Events<T>`, `SceneStack` (`push`/`pop`/`switch`), 3D-ready `Transform` (`Vec3`, `Quat`, `Vec3`), logging, local KV `Storage` | Yes (`localStorage`, `console`) | Yes (JSON config dir, `stderr`) |
| `engine_ecs` | `hecs`-backed entity-component `World`, `CommandBuffer`, parent-child hierarchy transform propagation | Yes | Yes |
| `engine_assets` | Generational ref-counted `Handle<T>`, async `AssetServer`, `AssetManifest`, per-area streaming `AssetBundle` with cache-busting hashes, file-timestamp hot-reload | Yes (`fetch`) | Yes (filesystem + hot-reload) |
| `engine_window` | `winit` window lifecycle, fullscreen/borderless/windowed, vsync, DPI scaling, Steam Deck `1280×800` preset, `<canvas>` resize, tab-hidden pause, orientation & touch routing | Yes | Yes |
| `engine_input` | Keyboard, mouse, gamepad (`gilrs` / Web Gamepad API), touch, `ActionMap` with runtime rebinding, last-used `InputDeviceKind` detector, virtual D-pad & touch action buttons | Yes | Yes |
| `engine_render` | `wgpu` renderer (WebGPU + mandatory WebGL2 fallback; DX12/Vulkan/Metal), low-res `SceneTarget` with `(W+2)×(H+2)` sub-pixel margin, `Letterbox`/`Expand`/`IntegerCrop` integer scaling, `SpriteBatcher`, `TextureAtlas`, Y-sort + `elevation` + `z`, indexed `PaletteRemap`, `ColorGrading` & 2D `PointLight2d`, `ParticleSystem`, `ParallaxLayer`s, `ScreenTransition`s | Yes | Yes |
| `engine_sprite` | Aseprite JSON (Hash & Array) + fixed-grid sheet loader, named tags/clips, loop/ping-pong/reverse playback, frame events | Yes | Yes |
| `engine_tilemap` | LDtk JSON loader (worlds, levels, tile/auto layers, `IntGrid` collision/terrain, entities + typed fields), animated tiles, chunked GPU batching, O(1) spatial queries, hot-reload | Yes | Yes |
| `engine_text` | AngelCode BMFont (`.fnt` + PNG) & fixed-grid bitmap fonts, kerning, word-wrap, alignment, inline colour spans, `Typewriter` reveal with per-character blip callbacks | Yes | Yes |
| `engine_ui` | Retained pixel-art UI at independent integer scale: 9-slice panels, buttons, labels, progress/HP bars, icons, scrollable lists/grids, modal stack, JSON themes, 2D focus navigation + mouse + minimum touch hit targets | Yes | Yes |
| `engine_audio` | Permissive-licensed audio mixer (`cpal` on desktop, WebAudio `AudioContext` on web with automatic unlock on first gesture), `lewton` OGG Vorbis + `hound` WAV, sidecar JSON loop points, crossfades, stingers, 4 buses (`Master`, `Music`, `Sfx`, `Voice`), polyphony & pitch variation | Yes | Yes |
| `engine_net` | Game-agnostic binary WebSocket transport (`tungstenite` worker on desktop, `web_sys::WebSocket` on web), exponential backoff reconnect, connection events, bounded send queue with back-pressure | Yes | Yes |
| `engine_debug` | Optional `egui`-powered developer overlay (`--features debug`, excluded from release): FPS, frame-time graph, draw/sprite/chunk counters, ECS inspector, collision/`IntGrid` gizmos | Yes | Yes |
| `engine_steam` | Optional desktop-only Steamworks integration (`--features steam`), isolated behind `cfg(not(target_arch = "wasm32"))` | Excluded | Optional |
| `engine` | Thin facade crate re-exporting sub-crates behind granular Cargo features (`sprites`, `tilemap`, `text`, `ui`, `audio`, `input`, `net`, `debug`, `steam`) | Yes | Yes |
| `xtask` | Workspace build CLI (`web-build`, `web-serve`, `size-report`) bundling wasm via `wasm-bindgen-cli-support` and measuring raw + Brotli `.wasm` sizes | Host tool | Host tool |

---

## Execution Frame Lifecycle

Each tick executes deterministic stages so simulation, UI, and rendering remain decoupled:

1. **Platform & Input Pump (`PreUpdate`):** Poll `winit` window/touch/gamepad events, update `ActionMap` and `ActiveDevice`, check desktop asset hot-reload timestamps, pump async asset & WebSocket queues. If browser tab is hidden (`visibilitychange`), pause simulation deltas cleanly.
2. **Fixed Simulation Loop (`FixedUpdate`):** Accumulate frame delta (clamped to prevent spiral-of-death) and step `FixedUpdate` systems + top active `Scene` fixed hooks at a configurable fixed rate (default `60 Hz`). Computes `Time::fixed_alpha()` in `[0.0, 1.0)` for smooth visual interpolation.
3. **Variable Update (`Update` & `PostUpdate`):** Step animations, typewriter text, UI focus/layout, camera follow/shake/pan, particle emitters, transform hierarchy (`Transform` -> `GlobalTransform`), and double-buffered `Events<T>` swap.
4. **Modular Render Pipeline (`Render`):**
   - **Phase 1 — `Opaque3dPhase`** *(reserved slot for Phase 2 3D meshes sharing camera `Mat4` & `Depth24Plus` attachment)*.
   - **Phase 2 — `World2dPhase`:** Parallax layers, visible tilemap chunks, Y-sorted + elevation-ordered sprites (with optional indexed palette remap), and 2D sprite particles into the `(W+2)×(H+2)` `Rgba8Unorm` low-res `SceneTarget` at integer-snapped camera coordinates.
   - **Phase 3 — `LightingAndGradePhase`:** Ambient/time-of-day colour grade + additive/multiplicative 2D point-light map.
   - **Phase 4 — `TransitionPhase`:** Screen-space pixel transitions (fade, wipe, mosaic, flash).
   - **Phase 5 — `CompositeUpscalePhase`:** Nearest-neighbour integer upscale to physical swapchain (`Letterbox`, `Expand`, or `IntegerCrop`), shifting by the fractional sub-pixel camera remainder `-cam_frac * scale` for shimmer-free smooth scrolling, with exact sRGB output compensation.
   - **Phase 6 — `UiPhase`:** Retained pixel-art UI rendered at its own independent integer scale and composited crisp-nearest over the scene.
   - **Phase 7 — `DebugOverlayPhase`:** `#[cfg(feature = "debug")]` developer HUD & gizmos.

---

## Architecture Decision Records (ADRs)

- [ADR-0001: World Model — `hecs` ECS, Typed Resources, and Scene Stack](docs/adr/0001-world-model-ecs-and-scene-stack.md)
- [ADR-0002: Renderer Structure — Pixel-Perfect Pipeline, WebGL2 Compatibility, and Phase 2 3D Path](docs/adr/0002-renderer-structure-pixel-perfect-and-3d-path.md)
- [ADR-0003: Asset Contract, Streaming Bundles, and Permissive Audio Stack](docs/adr/0003-asset-formats-streaming-and-audio-licensing.md)
- [ADR-0004: Retained Pixel-Art UI System](docs/adr/0004-retained-pixel-art-ui.md)
