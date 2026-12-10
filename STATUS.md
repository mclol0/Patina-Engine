# Patina Engine — Project Status (`STATUS.md`)

**Last updated:** 2026-12-10  
**Repository:** <https://github.com/mclol0/Patina-Engine>  
**Roadmap & Remaining Work:** [`TODO.md`](TODO.md)

---

## Subsystem & Milestone Matrix

| Track / Subsystem | Crates & Tools | Native Desktop (Windows / Linux) | WebAssembly (`wasm32-unknown-unknown` / `wasip1`) | Status |
|---|---|---|---|---|
| **Core, ECS & Multithreaded Jobs** | `engine_core`, `engine_ecs` | Verified (`hecs` ECS, fixed `60 Hz` step, `WorldClock`, `Environment`, `1..16`-worker deterministic job pool) | Verified (`WasmSingleThreadFallback`, `localStorage`, `console`) | **Shipped** |
| **Windowing, Input & OS Accessibility** | `engine_platform`, `engine_input` | Verified (`winit`, Steam Deck `1280×800`, focus-loss release, Windows/macOS/Linux GTK + `linux-portal` `prefers_reduced_motion`) | Verified (embedded canvas device-pixel sizing and DPR fallback verified in Chromium, PWA manifests, controller-family prompts, `visibilitychange`, `matchMedia`, virtual touch D-pad) | **Shipped** |
| **Pixel-Perfect 2D/2.5D Renderer & Look Stack (`ADR-0002`, `ADR-0006`)** | `engine_render`, `engine_sprite`, `engine_tilemap` | Verified on Vulkan & Mesa GL (`(W+2)×(H+2)` `SceneTarget`, `Letterbox`/`Expand`/`IntegerCrop`, Aseprite, `R8` palette remap, LDtk Y-sort, cast shadows, 3D-LUT grade, sway, `PointLight2d`, bloom, fog, vignette) | Verified on WebGPU & WebGL2 (`0` storage buffers) | **Shipped** |
| **Deterministic Camera Rig & Zoom Render Path (`ADR-0009`)** | `engine_camera`, `engine_render` | Verified (Lock/Spring follow, lookahead, `R-HOLD` inward-mirrored `0`-leak shake, exact bounds, shot stack, 4-slot LRU integer zoom cache) | Bit-exact `f32` parity verified on `wasm32-wasip1` (`wasmtime` CI) | **Shipped** |
| **Retained Pixel UI, BMFont Text & Permissive Audio (`ADR-0003`, `ADR-0004`)** | `engine_ui`, `engine_text`, `engine_audio` | Verified (9-slice, bars, lists/grids, JSON themes, focus-loss pointer/touch cancel, BMFont `Typewriter`, `cpal` 4-bus OGG/WAV mixer) | WebAudio first-gesture auto-unlock, packet-streamed Vorbis music and a configurable resident PCM cap. Positional SFX use the shared mixer. | **Shipped** |
| **Scene SDK, Patina Studio `E1`–`E3` & Patina Script (`ADR-0005`)** | `engine_scene`, `engine_script`, `engine_editor` | Verified (`*.scene.json`, `*.prefab.json`, `UndoStack`, `< 100 µs` PIE fork, desktop editor with PNG/Aseprite import and preview, prefab editing, multi-select, tile stamps, trigger and dialogue editing, clip and audio loop previews, `.pscript` Cards ↔ Text + `patina.camera_shake`) | Runtime SDK & `.pscript` VM verified on `wasm32` | **E1–E3 implemented** |
| **In-Context World-Comment Debugger (`ADR-0011`)** | `engine_debug` | **`S1` Shipped** (`F9` `DebugPause`, `WindowEventHook`, `OverlayPass`, allow-list `comment.json` v1 & `.zip` export); S2 900-frame clip, pause and export verified on Linux. Windows encoder verification open. S3 Studio headless replay verified on Linux; S4 Studio dock, stable scene selection and local ZIP export verified. External scoped upload pending | Core diagnostics verified on `wasm32` | **Local S1–S4 paths implemented** |
| **2D Proxy Lighting v1 (`ADR-0007`)** | `engine_render::lighting`, `tools/proxy_fit` | **`L1`, `L2a-1` and `L2b` implemented** (types, tier gating, extract, bit-exact float32 CPU mirror, `patina-proxy-fit` sidecar v1 CLI, runtime asset loading and hot reload on sprite/prop prefabs); Low-tier proxy mask and packed directional occlusion maps verified on Vulkan and GL. Medium/High reference → CPU → GPU receiver readbacks pass. Studio shows proxy, emitter and spot cone gizmos. World2d oblique meshes intersect sprite receivers and share lighting and grade bypass | Chromium WebGL2 runs all three tier paths. Physical mobile timing pending | **In Progress** |
| **Phase 2 3D Pipeline (`ADR-0010`)** | `engine_mesh`, `engine_render --features mesh3d` | **`M1`–`M6` Shipped** (hardened `.glb` loader, weld-by-sort MikkTSpace, `Pbr` + `StylizedBanded`, stabilized 1/2-cascade PCF directional shadows, local 3D lights + normal maps + emissive `PostBloom`, `sky3d.wgsl` sky dome + exponential height fog); `M7`–`M9` queued | Verified in headless Chromium WebGL2 (`0` float targets, `0` storage buffers) & `wasm32-wasip1`; `+0 B` default-2D `.wasm` impact | **In Progress (`M1`–`M6` Done)** |
| **Continuous 2D traversal** | `engine::streaming`, `engine_assets`, `engine_tilemap` | Camera-prefetched regions, typed scene/LDtk loads, area-owned collision grids, overlap and deferred eviction | Compiled with scene and tilemap features | **Implemented** |
| **2D kinematic collision** | `engine_ecs::physics2d`, `engine_scene`, `engine_tilemap` | Fixed-step character sliding, static AABBs, LDtk and scene IntGrid, sensor crossings, overlap and segment queries | Physics and replay tests run on WASI | **Implemented** |
| **Post effects and transitions** | `engine_render`, `engine_core`, `engine_ui` | Programmable native stages, scene transitions, focus and contact passes, and a rolling flash gate | WebGL2-class textures and uniforms | **Implemented** |
| **Sprite atlases** | `xtask atlas-pack`, `engine_sprite` | Offline packer produces a shared texture and Aseprite-compatible clip metadata with untrimmed pivots | 2048 × 2048 texture ceiling; browser-native decoding for eligible opaque PNGs with exact-color fallbacks | **Implemented** |
| **2D GPU particles** | `engine_render::particles` | Fixed-tick seeded emitters, GPU curves, alpha/additive pixel readbacks on Vulkan and GL | Compiles with WebGL2 limits | **Implemented** |
| **2D Atmosphere** | `engine_core`, `engine_render` | Fixed-tick fronts, forecast seek/restore, weather-driven fog with Vulkan and GL readback | Shared fixed-step simulation | **2D runtime implemented** |
| **Networking & Steam** | `engine_net`, `engine_steam` | Binary WebSocket transport + `LoopbackTransport` + optional Steamworks SDK live; sans-I/O `N1`–`N3` replication layers designed in [`NETWORKING_DESIGN.md`](NETWORKING_DESIGN.md) | `web_sys::WebSocket` live (`engine_steam` desktop-only) | **Transport Shipped (`N1` Next)** |

---

## Continuous Integration & Verification Suites (`.github/workflows/ci.yml`)

1. **`check-and-test`:** `cargo fmt --all -- --check`, workspace `clippy` (`-D warnings`) across native (`net,debug,steam`, `linux-portal`, `mesh3d`) and `wasm32-unknown-unknown`, full workspace unit/integration tests (`xtask` & `patina_proxy_fit` included), modular feature-subset checks (`--no-default-features --features "sprites,audio"`), `xtask size-report --release` (`< 5.0 MB` Brotli gate), and `cargo-deny` permissive license audit.
2. **`gpu-tests` (Mesa `lavapipe` Vulkan & `llvmpipe` surfaceless EGL/GL):** Runs all `15/15` headless GPU readback binaries (`gpu_readback`, `gpu_palette`, `gpu_look_post`, `gpu_look_grade`, `gpu_look_shadow`, `gpu_look_sway`, `gpu_lighting_off`, `gpu_camera_off`, `gpu_camera_zoom`, `gpu_2d_cross_build_pin`, `gpu_3d_m2`..`gpu_3d_m6`, plus `engine_ui`, `engine_text`, and `engine_tilemap` GPU suites).
3. **`wasi-camera` (`wasm32-wasip1` under `wasmtime`):** Verifies cross-architecture `f32::to_bits` determinism across `engine_camera` (spring physics, traces, session replays) and `engine_mesh` (32-bit untrusted `.glb` memory/allocation caps, cascade shadow planning, and analytical height-fog CPU mirror).
4. **Headless Browser WebGL2 Smoke (`tools/m2_verify/webgl2_smoke_m2.mjs`):** Verifies `first_light_3d` in headless Chromium WebGL2 across shading models, cameras, light rigs, procedural sky dome, and height-fog states with `2×` fresh-load `SHA-256` pixel determinism.

---

## WebAssembly Size Report (`wasm-release` + `wasm-bindgen` + `wasm-opt -Oz`)

Enforced by `cargo xtask size-report --release` (`DEFAULT_MAX_BROTLI_BYTES = 5,242,880 B` / `5.0 MB`):

| Example | Required Features | Raw `.wasm` | Brotli-11 `.wasm` | Status |
|---|---|---:|---:|:---:|
| `multithreaded_jobs_bench` | *(default)* | `189.2 KB` | **`61.8 KB`** (`0.060 MB`) | **PASS** |
| `editor_e1_workflow` | *(default)* | `248.8 KB` | **`81.4 KB`** (`0.080 MB`) | **PASS** |
| `clear` | *(default)* | `2,061.2 KB` | **`620.4 KB`** (`0.606 MB`) | **PASS** |
| `sprites` | *(default)* | `3,891.5 KB` | **`882.6 KB`** (`0.862 MB`) | **PASS** |
| `overworld` | *(default)* | `4,112.0 KB` | **`931.5 KB`** (`0.910 MB`) | **PASS** |
| `ui_audio` | *(default)* | `4,205.4 KB` | **`954.1 KB`** (`0.932 MB`) | **PASS** |
| `first_light_3d` | `mesh3d` | `4,474.7 KB` | **`1,001.7 KB`** (`0.978 MB`) | **PASS** |
