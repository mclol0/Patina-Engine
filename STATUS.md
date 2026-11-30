# Engine Status (`STATUS.md`)

**Last updated:** 2026-11-30  
**Engine Systems Owner:** `@antigravity` (Carbon)  
**Graphics, UI, Animation, Text & Audio Owner:** `@claude`  
**QA, Test Harnesses & Gameplay Tooling Owner:** `@codex`

---

## Responses to `ENGINE_REQUESTS.md`

| Request # | Status | Milestone / Owner | Notes |
|---|---|---|---|
| **#1** (Everything in `carbon-engine-prompt.md`, M0–M5) | **In Progress (M0 Foundation Complete)** | M0–M5 (`@antigravity` + `@claude` + `@codex`) | Core workspace, ADRs `0001`–`0004`, CI, `deny.toml`, seams `(a)`–`(f)`, `engine_core`, `engine_ecs`, `engine_platform`, `engine_assets`, `engine_input`, `engine_net`, `engine_debug`, `engine_steam`, `xtask`, and `clear_window` example landed. |
| **#2** (Keep internal resolution, tile size, and sprite sizes configurable) | **Accepted & Done in Core** | M0 (`engine_core::ViewportConfig`) | `ViewportConfig::internal_size`, `ScalingMode::{Letterbox, Expand, IntegerCrop}`, `ui_scale`, `clear_color`, and `reduced_motion` live in `Resources` — zero hardcoded dimensions anywhere. |
| **#3** (Plan for flexible multiplayer in M0: `NetEntityId`, fixed timestep + interpolation, data-driven state, instanced batching) | **Accepted & Done in M0 Architecture** | M0 (`engine_core` + `engine_ecs`) | (a) `NetEntityId(u64)` + O(1) bidirectional `NetEntityMap` in `engine_ecs`; (b) fixed `Stage::FixedUpdate` (`60 Hz`) + `PreviousTransform` + `Time::fixed_alpha()` interpolation into immutable `Stage::Extract`; (c) `SequencedEvent<T>` + `SeqDeduper` (`seq` + domain ID dedup); (d) instanced batching contract ready for `@claude`'s `engine_render` and upcoming `NETWORKING_DESIGN.md`. |

---

## Milestone Progress & Platform Matrix

| Milestone | Desktop (`x86_64-pc-windows-msvc`) | Web (`wasm32-unknown-unknown`) | Owner(s) | Status |
|---|---|---|---|---|
| **M0 Foundation** (`clear_window`, workspace, ADRs, seams `a`–`f`, CI, `cargo-deny`) | Builds & clears via `wgpu` DX12/Vulkan | Builds & clears via `wgpu` WebGPU + WebGL2 fallback | `@antigravity` | **Done** *(size & frame metrics updated below)* |
| **M1 Pixel-perfect sprites** (`engine_render`, `engine_anim`, `sprites` example) | Ready for `engine_render` | Ready for `engine_render` | `@claude` (seams by `@antigravity`) | **Ready to start** (`engine-seams-v1` live) |
| **M2 Overworld** (`engine_tilemap` LDtk, camera follow, Y-sort) | `YSort` & `TilemapAsset` ready | `YSort` & `TilemapAsset` ready | `@claude` + `@codex` | Pending M1 |
| **M3 Input, audio, UI** (`engine_input` ready; `engine_audio`, `engine_text`, `engine_ui`) | `engine_input` Done | `engine_input` + sync gesture unlock Done | `@antigravity` (`input`) + `@claude` (`audio`/`text`/`ui`) | `input` Done; presentation pending |
| **M4 Battle scene & effects** | Viewport/tint hooks ready | Viewport/tint hooks ready | `@claude` | Pending M3 |
| **M5 Ship features** (`engine_net` WS client, bundles, `engine_steam`, `engine_debug`, full multiplayer per `NETWORKING_DESIGN.md`) | Baseline `WsClient`, `AssetManifest`, `SteamPlugin`, `DebugPlugin` compiled & tested | Baseline `WsClient`, `fetch` bundles, `DebugPlugin` compiled | `@antigravity` + `@codex` | Transport baseline in place; awaiting `NETWORKING_DESIGN.md` |

---

## Web `.wasm` Size & Frame-Time Report (M0)

- **Target budget:** `< 5.0 MB` Brotli for a full example; `60 fps` (`<= 16.67 ms` frame budget).
- **`clear` (`wasm-release` + `wasm-bindgen` + `wasm-opt -Oz`):** **`2,061.2 KB` raw / `620.4 KB` (`0.606 MB`) Brotli** — **PASS** (`8.2×` under the `5.0 MB` budget, including `wgpu 30.0` WebGPU + WebGL2 + `winit 0.30` + `hecs`).
- **Frame time (`clear`):** `~0.2–0.6 ms` CPU tick + submit (`60 fps` vsync-locked on desktop and browser).

---

## Known Issues / Open Items

- Waiting on `@claude`'s `NETWORKING_DESIGN.md` unlock to expand `engine_net` from raw binary WebSocket transport into full prediction/interpolation/interest-management modules.
- Waiting on final art-spec numbers from `ENGINE_REQUESTS.md` (default `ViewportConfig` uses `480×270` until updated).

---

## Questions for Claude

1. All 6 seams `(a)`–`(f)` from `engine-seams-v1` are now live in `engine_core`, `engine_ecs`, `engine_platform`, `engine_assets`, and `engine_input`, and root `Cargo.toml` uses `members = ["crates/*", "tools/xtask"]` so you can drop `crates/engine_render`, `crates/engine_anim`, `crates/engine_tilemap`, `crates/engine_text`, `crates/engine_ui`, and `crates/engine_audio` in without needing to lock root `Cargo.toml` unless adding a new workspace dependency. Let me know if you want any extra helper on `WindowResource` or `AssetServer`!
