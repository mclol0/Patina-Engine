# Patina Engine

**Patina Engine** is a modular, game-agnostic **2D, 2.5D, and 3D game engine written in Rust** (Rust 2024 edition, `#![forbid(unsafe_code)]`) built to ship the exact same game codebase to **WebAssembly (`wasm32-unknown-unknown`, WebGPU with first-class WebGL2 fallback)** and **native desktop (Windows, Linux, macOS, and Steam Deck)**.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust: 2024 Edition](https://img.shields.io/badge/rust-2024%20edition%20(1.95%2B)-orange.svg)](Cargo.toml)
[![Targets: Desktop & WebAssembly](https://img.shields.io/badge/targets-Desktop%20%7C%20Wasm32%20(WebGPU%20%2B%20WebGL2)-teal.svg)](ARCHITECTURE.md)

---

## What Is Patina Engine?

Patina Engine combines a **shimmer-free pixel-art 2D/2.5D pipeline**, a **WebGL2-compatible 3D mesh & lighting pipeline**, a **bit-deterministic cross-platform camera & simulation core**, and **Patina Studio** (an integrated visual scene, tilemap, and behavior editor) inside a lean, permissively licensed (`cargo-deny` enforced) 20-crate Rust workspace.

The release build enforces a Brotli budget of **5 MiB per example**. See the measured sizes below. The deterministic simulation can also run headlessly on native and Wasm.

### Searchable Highlights & Core Capabilities

- **Pixel-Perfect 2D & Top-Down 2.5D Rendering (`engine_render`, `engine_sprite`, `engine_tilemap`):**
  - Low-resolution `Rgba8Unorm` `SceneTarget` (configurable internal resolution such as `640×360` or `480×270`) with a `(W+2)×(H+2)` sub-pixel margin and fractional composite shift for shimmer-free smooth scrolling.
  - Whole-number integer upscaling (`Letterbox`, `Expand`, `IntegerCrop`) plus zero-allocation LRU scene-size caching for integer camera zoom steps (`ADR-0009 §10`).
  - `64`-bit Y-sorting by foot pivot + `elevation` + `(X, Y, H)` world-space height contract (`ADR-0008`).
  - **Aseprite JSON** sprite animation (slices, anchors, trimmed frames, tags, ping-pong, frame events), **R8 indexed palette remapping** & tile palette row cycling, and chunked **LDtk** tilemaps (`IntGrid` collision, animated tiles, typed entities, desktop hot-reload).
  - **Native-Resolution Look & Post-Processing Stack (`ADR-0006`):** silhouette cast shadows, 3D-LUT time-of-day color grading, foliage sway, additive `PointLight2d` lights, dual-filter bloom, procedural fog, and vignette.
  - Proxy lighting preserves painted sprites under their reference rig. Low renders an R8 shadow mask. Medium and High reconstruct receiver heights and light sprites and oblique World2d meshes. Instanced particles support bursts, lifetime curves and alpha or additive blending.
  - The post registry runs programmable passes alongside lighting, bloom, fog, contact shadows and a focus band. Fade, wipe, mosaic and rate-limited flash transitions run before UI.
- **WebGL2-Safe 3D Mesh, Shadow & Atmosphere Pipeline (`engine_mesh`, `engine_render --features mesh3d`, `ADR-0010`):**
  - Streaming **glTF 2.0 `.glb`** loader with untrusted-input pre-decode memory/chunk budgets, LUT-accelerated alpha-weighted CPU mipmaps, and weld-by-sort MikkTSpace tangent synthesis (`M1`–`M3`).
  - Side-by-side **`Pbr`** (metallic-roughness, Khronos PBR Neutral / fitted ACES tonemapping) and **`StylizedBanded`** (`ADR-0007` cel/banded quantization) shading models, `Opaque` / `Mask` / back-to-front `Blend`, and MikkTSpace normal mapping.
  - Stabilized 1- and 2-cascade `Depth24Plus` `3×3` PCF directional shadows with zero texel crawl under camera motion (`M4`).
  - Unified local 3D lighting (`<= 32` frustum-culled `PointLight2d + LightHeight` and `SpotLight` sources in a WebGL2-safe UBO) plus emissive `PostBloom` (`M5`).
  - Early-Z procedural sky dome (`sky3d.wgsl`: Rayleigh gradient, solar/lunar discs, `WorldClock`-driven starfield, `cloud_cover` overcast desaturation) and singularity-free analytical 3D exponential height fog coupled to `Environment::weather().fog_density` with an IEEE-754 `f32::to_bits`-pinned CPU mirror (`M6`).
  - Zero storage buffers, zero compute shaders, and zero float render targets — runs identically on Vulkan, DX12, Metal, WebGPU, and WebGL2.
- **Deterministic Simulation, Camera Rig & Multithreaded Jobs (`engine_core`, `engine_ecs`, `engine_camera`):**
  - `hecs`-backed ECS (`World`, `CommandBuffer`, parent-child `GlobalTransform` propagation, `NetEntityId` mapping) with fixed-timestep simulation (`60 Hz` default) and variable-rate interpolation (`Time::fixed_alpha()`).
  - GPU-free, `libm`-backed deterministic **`CameraRig`** (`ADR-0009`) verified bit-identical across native and `wasm32-wasip1`: critically damped spring or lock follow, dead zone, slew-limited lookahead, edge-mirrored bounds-safe shake (`0` background leak), shot stack, and replayable `.trace` logs.
  - Wall-clock-free `WorldClock` with slew/snap server authority sync, read-only `Environment` weather/time summary (`ADR-0008`), and a deterministic multithreaded worker pool (`engine_core::jobs`) with single-thread Wasm fallback.
  - `Physics2dPlugin` sweeps characters against static AABBs and IntGrid tiles on a fixed tick. It emits sensor enter/exit events and supports overlap queries and raycasts. `AreaStreamingPlugin` prefetches and retires scene and tilemap bundles with the camera.
  - `AtmospherePlugin` advances authored forecasts on fixed ticks. Particles sample wind and the 2D fog pass applies the simulated fog density and tint.
- **Patina Studio Editor & Patina Script (`engine_scene`, `engine_script`, `engine_editor`):**
  - Reflection & scene SDK (`ADR-0005`): versioned `*.scene.json` and `*.prefab.json`, reversible `EditorCommand` `UndoStack`, `SceneValidator`, and `< 100 µs` Play-In-Editor (`PreviewSession`) world fork.
  - **Patina Studio** (`patina-studio` desktop binary): live `wgpu` viewport, Simple & Advanced workspaces, multi-select, tile stamps, prefab editing, PNG/Aseprite import, visual triggers and dialogue, animation and audio loop previews, and a 2D lighting inspector.
  - **Patina Script (`.pscript`):** deterministic fixed-tick scripting language with lossless bidirectional **Visual Cards ↔ Text** projection, built-in dialogue & `patina.camera_shake` cues, and rate limiting.
- **Pixel-Art UI, Bitmap Text, Audio, Input, Networking & Debugger:**
  - Retained integer-scaled UI (`engine_ui`: 9-slice panels, bars, scrollable lists/grids, modal stack, JSON themes, 2D keyboard/gamepad focus navigation, touch hit-target sizing) and AngelCode BMFont text (`engine_text`: kerning, coloured spans, `Typewriter` callbacks).
  - Permissive 4-bus audio mixer (`engine_audio`: `cpal` on desktop, WebAudio with automatic first-gesture unlock on web, `lewton` OGG Vorbis + `hound` WAV, loop-point sidecars, positional stereo SFX, streamed web Vorbis music and a configurable decoded PCM budget).
  - Cross-device `ActionMap` (`engine_input`: keyboard, mouse, `gilrs` / Web Gamepad, virtual touch D-pad/buttons, controller-family prompts, focus-loss auto-release) and OS `prefers_reduced_motion` detection across Windows, macOS, Linux (GTK + optional XDG Desktop Portal), and Web.
  - Game-agnostic binary WebSocket client (`engine_net`), optional desktop Steamworks (`engine_steam`), and `F9` in-context world-comment debugger with local H.264 capture, pinned state replay and allow-listed ZIP export (`engine_debug`, `ADR-0011`).

---

## Quick Start

### Prerequisites

- **Rust `1.95+` stable** (Rust 2024 edition)
- Linux system packages (Ubuntu/Debian):
  ```bash
  sudo apt-get install -y pkg-config libx11-dev libxi-dev libxcursor-dev libxrandr-dev libxkbcommon-dev libwayland-dev libasound2-dev libudev-dev
  ```
- Optional for WebAssembly builds (`xtask`):
  ```bash
  rustup target add wasm32-unknown-unknown
  ```

### Run Desktop Examples

```bash
# Minimal window + wgpu clear
CARGO_TARGET_DIR=target cargo run --example clear

# 500 animated pixel-art sprites with integer scaling
CARGO_TARGET_DIR=target cargo run --example sprites

# Top-down 2.5D LDtk overworld (Y-sorting, animated tiles, optional --camera-rig)
CARGO_TARGET_DIR=target cargo run --example overworld -- --camera-rig

# Switch Off, Low, Lit and graded Lit with 1, 2, 3 and 4
CARGO_TARGET_DIR=target cargo run --example proxy_lighting

# Inspect a textured ramp crossing a translucent actor with particles and a local lamp
CARGO_TARGET_DIR=target cargo run --example oblique_world2d

# Retained pixel-art UI, BMFont typewriter dialogue, and 4-bus audio
CARGO_TARGET_DIR=target cargo run --example ui_audio

# Phase 2 3D showcase (PBR vs StylizedBanded, glTF, PCF shadows, local lights, sky dome & height fog)
CARGO_TARGET_DIR=target cargo run --features mesh3d --example first_light_3d

# Launch Patina Studio desktop editor
CARGO_TARGET_DIR=target cargo run -p engine_editor --bin patina-studio
```

> **Note on `.cargo/config.toml`:** By default, `.cargo/config.toml` redirects `target-dir` to `../../../.cargo-target/engine` so cloud-synced workspace folders are never flooded with build artifacts. Pass `CARGO_TARGET_DIR=target` (as CI does) if you prefer a local `./target` directory.

### Build & Serve for the Web (`wasm32-unknown-unknown`)

```bash
# Build and serve an example locally in your browser (http://127.0.0.1:8080)
CARGO_TARGET_DIR=target cargo xtask web-serve --example overworld --release

# Build and serve the WebGL2 / WebGPU 3D showcase
CARGO_TARGET_DIR=target cargo xtask web-serve --example first_light_3d --release

# Measure raw and Brotli-compressed .wasm sizes across all examples (enforces < 5 MB budget)
CARGO_TARGET_DIR=target cargo xtask size-report --release
```

### Playtest and inspect a 2D scene

In Patina Studio, import a PNG or an Aseprite sheet, bind a tileset in the Layers panel, then paint and save. The runtime resolves document-relative atlas paths through the asset manifest. Add `AreaStreamingPlugin` with the region bounds and map solid and sensor values by layer name in `AreaCollisionRules`. Add `Physics2dPlugin` to step those colliders and publish sensor events.

F9 freezes a Studio play session. The Comments dock saves a local pin that can be reopened or exported. To verify a pin against its authored project, run `cargo run -p engine_editor --bin patina-studio -- --verify-replay <pin-dir> --project <project-dir>`. Desktop games using `DebugPinsPlugin` can also record a rolling video. Build `patina-debug-capture` beside the game executable or set `RollingCaptureConfig::helper`. The helper invokes FFmpeg.

### Use `engine` as a Dependency

The `engine` facade enables the 2D runtime by default. Games can also select individual subsystems.

```toml
[dependencies]
engine = { git = "https://github.com/mclol0/Patina-Engine" }
```

| Cargo Feature | Default | Description |
|---|:---:|---|
| `platform` | Yes | `winit` windowing, web `<canvas>`, fullscreen, DPI, `prefers_reduced_motion` |
| `assets` | Yes | Typed `Handle<T>`, async `AssetServer`, streaming bundle manifests, desktop hot-reload |
| `input` | Yes | Cross-device `ActionMap`, rebinding, gamepad, virtual touch controls |
| `scene` | Yes | Reflection, `*.scene.json` / `*.prefab.json`, `UndoStack`, Play-In-Editor `PreviewSession` |
| `script` | Yes | Patina Script (`.pscript`) compiler, Cards ↔ Text projection, fixed-tick runtime |
| `camera` | Yes | Deterministic `CameraRig` (`ADR-0009`: follow, lookahead, bounds-safe shake, zoom, shots) |
| `render` | Yes | `wgpu` pixel-perfect renderer, `(W+2)×(H+2)` `SceneTarget`, `ADR-0006` look & post stack |
| `sprites` | Yes | Aseprite JSON + grid sprite sheets, clips, anchors, `R8` palette remap |
| `tilemap` | Yes | LDtk worlds/levels, `IntGrid` collision, animated tiles, chunked GPU batches |
| `text` | Yes | AngelCode BMFont & grid bitmap fonts, coloured spans, `Typewriter` |
| `ui` | Yes | Retained integer-scaled pixel UI, 9-slice, JSON themes, 2D focus nav |
| `audio` | Yes | 4-bus OGG Vorbis / WAV mixer (`cpal` + WebAudio gesture auto-unlock) |
| `mesh3d` | Opt-in | Phase 2 3D pipeline (`engine_mesh` + `engine_render/mesh3d`: glTF, PBR/Stylized, PCF shadows, local lights, sky dome & height fog) |
| `net` | Opt-in | Binary WebSocket client (`tungstenite` on native, `web_sys::WebSocket` on web) |
| `debug` | Opt-in | `FrameDiagnostics`, `RenderStats`, `DebugGizmos`, world-comment pin capture |
| `debug_overlay` | Opt-in | In-context `F9` `egui` world-comment pinning HUD & `.zip` bundle exporter (`ADR-0011`) |
| `linux-portal` | Opt-in | Linux XDG Desktop Portal D-Bus `reduced-motion` query (`250 ms` bounded timeout) |
| `steam` | Opt-in | Desktop-only Steamworks integration (`cfg(not(target_arch = "wasm32"))`) |

---

## Workspace Crates & Tools

| Path | Package | Role |
|---|---|---|
| `crates/engine` | `engine` | Thin feature-gated facade crate and `engine::prelude` |
| `crates/engine_core` | `engine_core` | `App`, `Plugin`, `Stage` schedule, fixed `Time`, `Events<T>`, `SceneStack`, `(X, Y, H)` `world_space`, `WorldClock`, `Environment`, multithreaded `jobs`, `AtmospherePlugin`, KV `LocalStorage` |
| `crates/engine_ecs` | `engine_ecs` | `hecs`-backed `World`, `CommandBuffer`, hierarchy transforms, `NetEntityMap`, fixed-step `physics2d` |
| `crates/engine_platform` | `engine_platform` | Windowing, web canvas lifecycle, WebAudio gesture unlock, OS `prefers_reduced_motion`, `WindowEventHook` |
| `crates/engine_assets` | `engine_assets` | Reference-counted `Handle<T>`, async `AssetServer`, PNG framing validator, `AssetManifest` |
| `crates/engine_input` | `engine_input` | Keyboard, mouse, gamepad, virtual touch controls, `ActionMap`, focus-loss release |
| `crates/engine_camera` | `engine_camera` | GPU-free deterministic camera rig, trace recorder, and cross-target replay verifier |
| `crates/engine_mesh` | `engine_mesh` | GPU-free 3D primitives, `Camera3d`, hardened `.glb` parser, MikkTSpace tangents, cascade shadow planner, CPU height-fog mirror |
| `crates/engine_render` | `engine_render` | `wgpu` 2D/2.5D & `mesh3d` 3D renderer, `ADR-0006` look stack, `ADR-0007` GPU proxy lighting and CPU oracle, `CameraRigPlugin` |
| `crates/engine_sprite` | `engine_sprite` | Aseprite JSON & fixed-grid sprite animation runtime |
| `crates/engine_tilemap` | `engine_tilemap` | LDtk loader, chunked tile batching, `IntGrid` spatial queries, tile palette cycling |
| `crates/engine_text` | `engine_text` | BMFont & fixed-grid bitmap font layout and `Typewriter` |
| `crates/engine_ui` | `engine_ui` | Retained pixel-art UI widgets, layout, theming, and focus/pointer/touch tracker |
| `crates/engine_audio` | `engine_audio` | Cross-platform OGG/WAV mixer, loop metadata, crossfades, and buses |
| `crates/engine_scene` | `engine_scene` | Reflection `ComponentRegistry`, `SceneDocument`, `PrefabDocument`, `UndoStack`, `PreviewSession` |
| `crates/engine_script` | `engine_script` | Patina Script (`.pscript`) compiler, Cards ↔ Text projection, and deterministic VM |
| `crates/engine_net` | `engine_net` | Cross-target binary WebSocket transport and `LoopbackTransport` |
| `crates/engine_debug` | `engine_debug` | Diagnostics, `F9` `DebugPause` world-comment pinning, and allow-listed `.zip` export |
| `crates/engine_editor` | `engine_editor` | **Patina Studio** (`patina-studio`) desktop visual editor |
| `crates/engine_steam` | `engine_steam` | Optional desktop Steamworks SDK wrapper (Steam Deck detection, callbacks) |
| `tools/debug_capture` | `patina-debug-capture` | Local FFmpeg-backed rolling video helper for the desktop debugger |
| `tools/xtask` | `xtask` | Offline `atlas-pack`, PWA bundler (`web-build`, `web-serve`) and 5 MiB Brotli budget gate (`size-report`) |
| `tools/proxy_fit` | `patina_proxy_fit` | `patina-proxy-fit` CLI & `ADR-0007` `L2` 3D lighting proxy sidecar validator/importer |

---

## WebAssembly release sizes

Measured with `cargo xtask size-report --release`, wasm-bindgen and Brotli-11 on December 10. The optional `wasm-opt` binary was absent on this host. Each example has a 5 MiB compressed budget.

| Example | Coverage | Raw Wasm | Brotli Wasm | Budget |
|---|---|---:|---:|:---:|
| `clear` | Window, canvas and GPU clear | 3,040.3 KiB | 681.0 KiB (0.665 MiB) | PASS |
| `editor_e1_workflow` | Scene reflection, undo and play-in-editor fork | 468.4 KiB | 120.0 KiB (0.117 MiB) | PASS |
| `first_light_3d` | Existing mesh3d showcase and regression baseline | 4,647.5 KiB | 1,037.7 KiB (1.013 MiB) | PASS |
| `multithreaded_jobs_bench` | Job pool and deterministic replay | 170.3 KiB | 47.2 KiB (0.046 MiB) | PASS |
| `oblique_world2d` | Textured ramp, translucent actor, particles, lighting and grade | 3,988.0 KiB | 872.5 KiB (0.852 MiB) | PASS |
| `overworld` | LDtk tiles, Y-sort, camera rig and post effects | 4,712.8 KiB | 1,034.9 KiB (1.011 MiB) | PASS |
| `proxy_lighting` | 181 sprites across Off, Low, Lit and graded Lit | 3,986.1 KiB | 871.5 KiB (0.851 MiB) | PASS |
| `sprites` | Animated sprites and integer upscale | 3,922.8 KiB | 859.0 KiB (0.839 MiB) | PASS |
| `ui_audio` | Retained UI, bitmap text and four-bus audio | 4,652.9 KiB | 1,051.0 KiB (1.026 MiB) | PASS |

---

## Documentation & Architecture Decision Records

- **[`ARCHITECTURE.md`](ARCHITECTURE.md)** — Crate dependency graph, frame execution lifecycle, render phase order, `(X, Y, H)` world-space contract, lighting, and 3D pipeline overview.
- **[`STATUS.md`](STATUS.md)** — Current platform & milestone matrix, GPU verification suites, and WebAssembly size metrics.
- **[`TODO.md`](TODO.md)** — Current 2D acceptance gates, platform verification and deferred milestones.
- **[`CHANGELOG.md`](CHANGELOG.md)** — Detailed release and milestone history.
- **Design Specifications:**
  - [`EDITOR_DESIGN.md`](EDITOR_DESIGN.md) & [`docs/design/studio-workspace.md`](docs/design/studio-workspace.md) — Patina Studio creator workflow, map editor, project layout, and script editor specs.
  - [`SCRIPTING_DESIGN.md`](SCRIPTING_DESIGN.md) — Patina Script (`.pscript`) grammar, Cards ↔ Text projection, and cue runtime.
  - [`NETWORKING_DESIGN.md`](NETWORKING_DESIGN.md) — Modular sans-I/O multiplayer architecture (from turn-based & co-op to fast action & sharded worlds).
  - [`docs/design/patina-platform.md`](docs/design/patina-platform.md), [`patina-web-entry.md`](docs/design/patina-web-entry.md), [`patina-desktop-updates.md`](docs/design/patina-desktop-updates.md) — Browser entry and desktop launcher/updater design.
- **Architecture Decision Records (`docs/adr/`):**
  - [`ADR-0001`](docs/adr/0001-world-model-ecs-and-scene-stack.md) — World Model: `hecs` ECS, Typed Resources, and Scene Stack
  - [`ADR-0002`](docs/adr/0002-renderer-structure-pixel-perfect-and-3d-path.md) — Renderer Structure: Pixel-Perfect Pipeline, WebGL2 Compatibility, and 3D Path
  - [`ADR-0003`](docs/adr/0003-asset-formats-streaming-and-audio-licensing.md) — Asset Contract, Streaming Bundles, and Permissive Audio Stack
  - [`ADR-0004`](docs/adr/0004-retained-pixel-art-ui.md) — Retained Pixel-Art UI System
  - [`ADR-0005`](docs/adr/0005-reflection-scene-document-and-editor-sdk.md) — Reflection, Versioned Scene Documents, and E1 Editor SDK
  - [`ADR-0006`](docs/adr/0006-look-stack.md) — Overworld Look Stack: Cast Shadows, 3D-LUT Grade, Sway, and Fused Native Post
  - [`ADR-0007`](docs/adr/0007-lighting-v1.md) — Lighting v1: Light Model, 3D Proxy Shadows, Lit `World2d`, and Day/Night Rig
  - [`ADR-0008`](docs/adr/0008-world-space-clock-environment.md) — World-Space `(X, Y, H)` Contract, `WorldClock`, `Environment`, and Fog Ownership
  - [`ADR-0009`](docs/adr/0009-camera-rig.md) — Deterministic Camera Rig (Follow, Lookahead, Bounds-Safe Shake, Zoom Steps, Shots)
  - [`ADR-0010`](docs/adr/0010-phase2-3d-pipeline.md) — Phase 2 3D Rendering Pipeline (`engine_mesh`, Unified Light Model, `M1`–`M9`)
  - [`ADR-0011`](docs/adr/0011-in-context-rolling-debugger.md) — In-Context Rolling-30s Debugger & World-Comment System (`S1`–`S4`)

---

## Testing & Verification

```bash
# Format, clippy (native + wasm32), and full workspace unit/integration tests
CARGO_TARGET_DIR=target cargo fmt --all -- --check
CARGO_TARGET_DIR=target cargo clippy --workspace --all-targets --features "net,debug,steam" -- -D warnings
CARGO_TARGET_DIR=target cargo test --locked --workspace

# Phase 2 3D checks (native + wasm32-unknown-unknown + wasm32-wasip1)
CARGO_TARGET_DIR=target cargo test --locked -p engine_mesh
CARGO_TARGET_DIR=target cargo clippy --locked -p engine_mesh -p engine_render -p engine --features "engine/mesh3d,engine_render/mesh3d" --all-targets -- -D warnings

# Headless GPU readback suites (Vulkan or Mesa software GL)
CARGO_TARGET_DIR=target ENGINE_GPU_TESTS=1 WGPU_BACKEND=vulkan PATINA_EXPECT_GPU_BACKEND=vulkan \
  cargo test --locked -p engine_render --features mesh3d -- --test-threads=1

# Permissive dependency license audit
cargo deny check licenses bans sources
```

---

## License

Licensed under either of:

- **Apache License, Version 2.0** ([`LICENSE-APACHE`](LICENSE-APACHE))
- **MIT License** ([`LICENSE-MIT`](LICENSE-MIT))

at your option. Every third-party dependency in `Cargo.lock` is verified permissive (`MIT`, `Apache-2.0`, `BSD`, `Zlib`, `ISC`, `Unicode-3.0`) via [`deny.toml`](deny.toml) in CI.
