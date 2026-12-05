# Changelog

All notable changes to the engine repository are documented in this file.

## [Unreleased]

### Added (`@claude` — `T-136` lighting v1, milestone L1: plumbing with zero pixel change)
- **ADR-0007 (lighting v1):** light model, proxy shadows, lit `World2d`, light-driven day/night, the CPU-mirror chain of trust and the milestone plan. ADR-0006 (§3, §8) and ADR-0002 (§4) are amended by it; ADR-0008 now links it.
- **`engine_render::lighting`** (also re-exported at the crate root):
  - settings: `LightingSettings` (disabled by default), `AoSettings`, `LightingTier`;
  - components and resources: `DirectionalLight`, `SkyLight`, `LightReference`, `LightHeight` + `LightAnchor`, `LightGlow`, `SpotLight`, `LitSurface` + `LitMode`, `SpriteEmissive` + `EmissiveRect` (optional tint), `LightGroup`;
  - proxies: `LightProxy`, `ProxyPart` (`carve`, `casts`, `exit_group`), `PartShape` (`Box`, `Gable`, `Cylinder`, `Ellipsoid`, `Capsule`, `Silhouette`), `GableAxis`, `ExitGroup`, `ReceiverMask`, `MAX_PROXY_PARTS` (8), `DEFAULT_PROXY_ALPHA_CUTOFF`, `ProxyError` (`LightProxy::validate` checks the part cap, finiteness, intervals and that a receiver mask group holds some but not all parts);
  - extract: `extract_lighting` (registered by `RenderPlugin` between `extract_look` and `extract_sprites`), `ExtractedLighting`, `ExtractedDirectionalLight`, `ExtractedLitPointLight`, `ExtractedSpotLight`, `ExtractedLitSprites` / `ExtractedLitSprite` (filled by `extract_sprites`), `LightingFrameStats`;
  - re-exports of the ADR-0008 helpers `light_direction`, `from_shadow_screen_angle`, `shadow_offset_per_height`, `shadow_ground_point` (not re-implemented);
  - `lighting::cpu`, the float32 CPU mirror of the lighting reference (ADR-0007 §10): exact sRGB tables and encode (`srgb`), part intervals for every shape (`shapes`), carved ground projection, the occlusion map and the ProxyMask mask (`occlusion`), contact ellipses (`contact`), camera-ray reconstruction with receiver masks and card fallback, the own-part exit through exit groups, visibility and tie flags (`receive`), the lighting equation with readability floor, banded AO, lamps, emissive floor and tint, structural passthrough and lamp share (`shade`), and the rig helpers (`rig`). GPU-free, deterministic, wasm-safe.
- Tests: settings defaults, the tier table over quality × GL cap × backend × mode cap, a frozen-copy proof that the nine ADR-0006 gates are unchanged by any lighting setting, extract tests (`lit_gating_keeps_caster_extraction`, rig and reference flag, Lit-only point and spot lights, sparse lit sprites), GPU pins `lighting_disabled_with_proxies_present_is_byte_identical` and `lighting_enabled_is_pixel_inert_until_its_passes_land` (native and GL), an `engine` facade smoke test, and the mirror tests `lighting_cpu_mirror_matches_reference_fixtures`, `lighting_fixtures_are_small_generic_and_provenanced`, `world_space_route_matches_reference_directions` and `lighting_cpu_connectivity_on_reference_rig_set` on generic numeric fixtures with synthetic art (`crates/engine_render/tests/fixtures/lighting_l1`, about 94 KB): the mirror equals the reference bit for bit on every texel, ties included, and the test asserts exactly that (zero tie-band mismatches, zero tie-code differences, tie texels at most 0.1% of each run).

### Changed (`T-136` L1; additive public fields)
- `LookSettings` gains `lighting: LightingSettings`; `ActiveLook` gains `lighting: LightingTier` and `silhouettes: bool` (equal to `shadows` until the proxy mask lands); `LookFrameStats` gains `lighting: LightingFrameStats`. None of the three is `#[non_exhaustive]`: full struct literals or exhaustive patterns outside the engine need the new fields, `..Default::default()` sites compile unchanged. No function signature changed.

No rendering output changes; no dependency changes.

### Added (`@claude` — `T-137` P0 foundations)
- **World-space contract (`engine_core::world_space`, ADR-0008):** lighting space (X, Y, H) with `to_plane` / `from_plane` / `ground_under` / `depth_key`, light directions (`light_direction`, `from_shadow_screen_angle`, `light_azimuth_deg`, `light_elevation_deg`), and ground shadows (`shadow_offset_per_height`, `shadow_ground_point`). Pure, GPU-free maths usable by server code.
- **`engine_core::world_clock`:** deterministic, wall-clock-free `WorldClock` (`i64` day + `f64` seconds-of-day, day length, time scale, pause, calendar), `WorldTime`, server authority through `WorldClockState` + `sync_state` / `sync_to` (slew within `ClockSyncSettings`, snap on first sync, large errors or a stopped clock; `ClockSyncOutcome`), and generic `SeasonPosition`.
- **`engine_core::environment`:** shared read-only `Environment` resource (`ClockSnapshot` + `WeatherState` with `PrecipitationKind`, clear and calm by default; `revision` and `weather_revision` counters), opt-in `EnvironmentPlugin` with `ClockTick::Frame` / `ClockTick::Fixed`, and `advance_environment`.
- **`Time::delta()` and `Time::fixed_delta()`:** exact `Duration` accessors next to the existing `f32` ones.
- **`engine_render`:** `SceneView::view_proj_oblique`, `SceneView::oblique_depth` and `OBLIQUE_HEIGHT_RANGE` for the future (X, Y, H) mesh path (unused until T-137 P8; sprites keep `view_proj`).
- **Facade:** `ClockTick`, `Environment`, `EnvironmentPlugin`, `WorldClock` and `WorldTime` in `engine::prelude`; everything else via `engine::core`.

### Changed (docs)
- `ARCHITECTURE.md` now marks particles (T-137 P4), camera follow/shake/zoom curves (T-137 P1), parallax layers and screen transitions as planned, describes the built post stack and the 3D-LUT grade accurately, moves the `Events<T>` swap to `Last`, and documents the world-space contract, `WorldClock` and `Environment`.
- `ARCHITECTURE.md` crate map matches the workspace: the dependency graph is redrawn from the `Cargo.toml` files, `engine_window` is corrected to `engine_platform`, `engine_scene`, `engine_script` and `engine_editor` are added, and the facade feature list is complete. Claims of things that are not built are removed or marked: streamed audio decoding, an `AssetBundle` type, atlas loading, generational handles, and the `engine_debug` `egui` overlay and gizmo drawing. Input device names now match `ActiveInputDevice`.
- ADR-0008 added; ADR-0002 status notes the ADR-0008 amendment.

No rendering output changes; no existing API changed.

## [0.1.0-multithreaded-jobs] - 2026-11-30

### Added (`@antigravity` — `T-23`, `#155`, `#209`)
- **Bounded Multithreaded Job Runtime (`engine_core::jobs`):**
  - `JobPool` with bounded ring queue (`queue_capacity` back-pressure via `try_spawn` / `spawn`), named OS worker threads (`patina-worker-0..K`), `single_worker_reference()` golden oracle, and `WasmSingleThreadFallback` + `WasmThreadingCapability` (`COOP`/`COEP` `SharedArrayBuffer` requirements documented separately).
  - Hierarchical `JobCancelToken` (`child_token()`, `cancel()`) automatically wired into `App::drop` and `PreviewSession::drop` so world/preview teardown cancels queued & in-flight jobs cleanly.
  - Explicit `MainThreadQueue` drained deterministically at the start of `Stage::PreUpdate` for window/GPU/world activation handoffs.
  - `JobPool::par_map_ordered` + `execute_deterministic_handlers` (`AccessFootprint`, `VersionedState`, `StagedBatch`) implementing speculative parallel evaluation with strict canonical serial commit and conflict replay (`SCRIPTING_DESIGN.md`).
  - `examples/multithreaded_jobs_bench.rs`: Verified `5.16×` speedup (`12.54 ms` on 1 worker -> `2.43 ms` on 16 workers) with bit-identical `0xcbdfb12065a43fe7` output digest across `1`, `2`, `4`, and `16` workers.
- **Engine Core, ECS, Assets & Debug Fixes (`#155`, `#209`, `CM21`):**
  - `ViewportConfig::default()` updated to `640×360` (`art-2p5d-4k` v2).
  - `YSort::sort_key` fixed with non-overlapping biased bitfields so negative `y`, `elevation`, and `-128..=127` `z_bias` sort monotonically.
  - `App::execute_frame_pipeline` adds `Stage::FixedPreUpdate` / `Stage::FixedPostUpdate` (`CM21`) and syncs standalone `GlobalTransform` BEFORE `Stage::PostUpdate` so `HierarchyPlugin` topological multi-depth child/grandchild transforms are preserved.
  - `engine_assets`: Added `Debug` for `AssetServer` and `IndexedImageAsset` (`IndexedImageHandle`, `load_indexed_image`) preserving raw `1 byte/px` PNG-8 `R8` palette indices without RGBA expansion.
  - `engine_debug`: `DebugPlugin` mirrors `engine_render::RenderFrameStats` into `RenderStats`.

## [0.1.0-patina-studio-e1] - 2026-11-30

### Added (`@antigravity` — `T-19`)
- **`crates/engine_editor` (`patina-studio` native desktop editor for Windows, Linux & macOS):**
  - Built on the `engine_scene` E1 SDK (`SceneDocument`, `ComponentRegistry`, `PrefabRegistry`, `UndoStack`, `PreviewSession`, `validate_scene`) and portable `winit` + `wgpu` + `egui` UI.
  - **Offscreen `wgpu` Render-to-Texture Viewport (`ViewportRenderTarget`):** Dual `Rgba8UnormSrgb` (linear-to-sRGB scene render view) + `Rgba8Unorm` (gamma `egui` composite view) eliminating double-gamma washout, supporting both **Top down** (`Orthogonal`) and **2:1 Diamond isometric** (`Isometric2to1`) projections, integer zoom steps, middle/space pan, `640×360` camera reference frame, and keyboard cell cursor (`Arrow` keys + `Enter`).
  - **Authoring Workflow & Data-Loss Protection:** Tile Palette (`1`–`8`), Brush (`B`), Eraser (`E`), bounded Flood Fill (`G`), Prefab Browser drag-and-drop & `Shift+Click` placement, grid-snapped `Move` (`W`), dynamic `FieldSpec` Inspector with override indicators & per-field `Reset`, searchable `Ctrl+P` Command Palette, `F1` Controls reference, `1024×640` compact responsive layout (`Simple` & `Advanced` modes + `F11` Focus View), and `Save / Discard / Cancel` dirty-document guard preserving scene, selection, camera, and undo history on cancel or save failure.
  - **Isolated Play-In-Editor (`F5` / `Esc`):** Forks `PreviewSession` in `<100 µs`, runs live `WASD` player movement + NPC patrol + proximity dialogue, blocks authoring mutations while playing, and restores the untouched authoring scene, camera, and selection on `Stop`.

## [0.1.0-e1-sdk] - 2026-11-30

### Added (`@antigravity` — `T-15`)
- **ADR-0005 (`docs/adr/0005-reflection-scene-document-and-editor-sdk.md`):** Chose lightweight stable-slug `ComponentRegistry` + `FieldSpec` + `serde_json` schema over `bevy_reflect` for fast builds and lean `.wasm`.
- **`crates/engine_scene` (`engine::scene_sdk`):**
  - `ComponentRegistry`, `ComponentDescriptor`, `FieldSpec` (`tooltip`, `category`, `default_value`, `step`, `hidden`), and `FieldKind` (`Float`, `Int`, `Bool`, `Vec2`, `IVec2`, `Color`, `String`, `Text`, `Enum`, `Asset`) with pre-mutation constraint validation and built-in `engine.name`, `engine.transform`, and `engine.visibility` descriptors.
  - Versioned `SceneDocument` (`*.scene.json`, `schema_version = 1`) with sparse `16×16` chunked `TileLayerDoc`s, `PrefabDocument` (`*.prefab.json`) + `PrefabRegistry` inheritance/override resolution, and desktop `.autosave.json` crash-recovery helpers.
  - Reversible `EditorCommand`s (`PaintTileCommand`, `PlaceEntityCommand`, `SetPropertyCommand`, `DeleteEntityCommand`) and `UndoStack` with continuous drag/stroke coalescing (`merge_with`) and dirty-state tracking.
  - Isolated Play-In-Editor `PreviewSession` snapshot fork (`fork_duration_us` telemetry) and extensible `SceneValidator` (`Problems` panel diagnostics).
- **Example:** `crates/engine/examples/editor_e1_workflow.rs` exercising the full E1 paint -> prefab place -> property edit -> invalid edit rejection -> undo/redo -> save/reopen -> Play/Stop workflow.

## [0.1.0-m0] - 2026-11-30

### Added (`@antigravity`)
- **Workspace & Tooling:** Rust 2024 edition Cargo workspace (`members = ["crates/*", "tools/xtask"]`), `.cargo/config.toml` redirecting `target-dir` outside OneDrive, strict permissive-only `deny.toml` (`MIT`, `Apache-2.0`, `BSD`, `Zlib`, `ISC`, `Unicode`), GitHub Actions CI (`fmt`, `clippy`, native + `wasm32` checks, `cargo-deny`, Brotli `.wasm` size report), and `tools/xtask` (`web-build`, `web-serve`, `size-report`).
- **Architecture & ADRs:** `ARCHITECTURE.md` and ADRs `0001`–`0004` covering `hecs` + `SceneStack`, pixel-perfect `Rgba8Unorm` rendering + Phase 2 3D path, zero-conversion asset contract + permissive audio (`cpal`/`lewton`/`hound`), and retained pixel-art UI.
- **`engine_core`:** Deterministic `App` & `Plugin` schedule (`Startup`, `PreUpdate`, `FixedUpdate`, `Update`, `PostUpdate`, immutable `Extract`, `Render`, `Last`), `Time` with fixed accumulator & interpolation `fixed_alpha()`, `Resources`, double-buffered `Events<T>` + `EventReader<T>`, `SequencedEvent<T>` + `SeqDeduper` (`seq` & domain ID deduplication), `SceneStack`, 3D-ready `Transform` / `PreviousTransform` / `GlobalTransform`, `ViewportConfig` (`Letterbox`, `Expand`, `IntegerCrop`), logging, and `LocalStorage` (JSON file on desktop, `localStorage` on web).
- **`engine_ecs`:** `hecs` re-exports, `NetEntityId(u64)` + O(1) bidirectional `NetEntityMap`, `Name`, and `HierarchyPlugin` parent-child transform/visibility propagation.
- **`engine_platform`:** Cross-platform `winit` windowing (`Windowed`, `BorderlessFullscreen`, Steam Deck `1280×800` preset), `<canvas>` auto-attach & resize on `wasm32`, `visibilitychange` tab-hidden auto-pause, `WindowResource` (`Arc<WinitWindow>` for 100% safe `wgpu` surface creation), and synchronous DOM `UserGestureUnlock` callback hook for mobile WebAudio unlock.
- **`engine_assets`:** Generational ref-counted `Handle<T>` (`ImageHandle`, `PaletteHandle`, `AtlasHandle`, `AnimationSetHandle`, `TilemapHandle`, `FontHandle`, `AudioHandle`), PNG `RGBA8` decoder, sidecar `.meta.json` audio loop metadata loader, `AssetManifest` cache-busting & bundle map, `wasm32` `fetch` loader, and desktop file-timestamp hot-reload.
- **`engine_input`:** `ActionMap` with JSON runtime rebinding, `InputState`, `ActiveInputDevice` (`KeyboardMouse`, `Gamepad`, `Touch`), `gilrs` + Web Gamepad API polling, and mobile `VirtualTouchControls`.
- **`engine_net`, `engine_debug`, `engine_steam`, `engine`:** Unified binary `WsClient` with exponential backoff & back-pressure + loopback test, optional `DebugPlugin` (`FrameDiagnostics`, `RenderStats`, `DebugGizmos`), desktop-only `SteamPlugin`, thin feature-gated `engine` facade, and M0 `examples/clear_window.rs` running on native and `wasm32`.
