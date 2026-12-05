# Changelog

All notable changes to the engine repository are documented in this file.

## [Unreleased]

### Added (`@claude` — `T-137` P1b-3 story-beat camera cues, engine half)
- **`engine_script` built-in action `patina.camera_shake(to: Entity, preset: Text)`** (`CAMERA_SHAKE_ACTION`), registered by `BehaviorRegistry::with_patina_defaults` next to `patina.show_dialogue`: `InstanceOnly`, Studio label "Shake the camera", help, and an F1 manual entry with a runnable example that uses the generic preset `"tremor"`. Preset names are game data from the game's camera profile: the engine ships no named presets and registers no validator for the action.
- **Camera cues in the runtime:**
  - `patina.camera_shake` is staged apart from domain commands and committed to the new `TickOutcome::camera` as `ScriptCameraCue { delivery_id, tick, from, to, kind: ScriptCameraKind::Shake { preset } }`, with a delivery ID from the same counter as dialogue cues and commands. Camera cues count toward the per-invocation effect cap (`ExecutionLimits::max_effects_per_invocation`).
  - New host-set `CueRateLimit { per_window, window_ticks, same_source_cooldown_ticks }` through `ScriptRuntime::with_cue_rate_limit`; the default is 3 cues per recipient in any 60 ticks with no same-source cooldown. It is enforced at the serial commit in canonical order, so every worker count gives the same result. A cue over a limit is dropped and reported in `TickOutcome::camera_dropped` (`DroppedCameraCue`, `CameraCueDropReason`): it takes no delivery ID, is not a diagnostic and rolls nothing back. `ExecutionLimits` is unchanged.
  - The limiter state is saved in `RuntimeCheckpoint::cue_limiter` (`CueLimiterState`, `#[serde(default)]`, so older checkpoints still load).
  - `ClientCueInbox::receive_id(to, delivery_id)` deduplicates any cue kind by delivery ID.
- **Studio:** an action card for a `do` of a registered action shows the action's label and arguments (`Shake the camera · to: player, preset: "tremor"`; `engine_script::action_card_caption`); procedure `call` cards and unknown actions keep `Action · target(args)`. `ScriptCardKind::ActionCall` gains `is_do` (`#[serde(default)]`), recorded when the cards are built, so a stale card (the draft does not parse) keeps its caption. The card stays display-only (its one control is "Edit in Text").
- **Schema hash:** the new built-in changes `BehaviorRegistry::schema_hash`, so every compiled `artifact_hash` changes, and a strict `ScriptRuntime::restore` rejects checkpoints saved before it (`migrate_checkpoint` loads them). No hash is pinned in the engine's own tests or test data.
- Tests (`engine_script/tests/guide_conformance.rs`): camera cues identical with no pool and 1, 2 and 4 workers, through checkpoint and restore (and an older checkpoint without the limiter), deduplicated on redelivery; the 4th cue in 60 ticks for one recipient dropped and counted while another recipient's is delivered; with a cooldown, a second cue from the same instance to the same recipient dropped and counted while one from another instance is not, and dropped cues not counted toward the window; the limiter empty once its window and cooldown have passed; no cue, delivery ID or limiter charge from an invocation the timer cap rolls back; the effect cap; presentation only (state identical without the cue); card captions. `engine_editor/tests/script_help.rs`: the card label (also on a stale card), Edit in Text and the manual example in the Studio UI.
- **Docs:** a new `patina.camera_shake` row in `SCRIPTING_DESIGN.md`; ADR-0009's Deferred list keeps only P1b-2's game-side zoom holds.
- **Test data (`engine_camera`):** `replay/recorded_grid_session_01.{jsonl,trace}` refreshed from the downstream game's latest recording (it adds a scripted hit beat), byte-identical copies: 321,755 + 23,204 = 344,959 bytes. The recorded-stream cap in `camera_fixtures_are_small_generic` rises from 330 KiB to 352 KiB (360,448 bytes); the 640 KiB total is unchanged.

### Added (`@claude` — `T-137` P1a camera feel v1)
- **ADR-0009 (camera rig):** crate split, stage order, timing, follow, lookahead, shake, bounds, quantization and rest snap, shots and cuts, integer zoom steps, interpolation, determinism, accessibility, Off byte-identity, performance budget.
- **New crate `engine_camera`** (depends on `glam`, `serde` and `libm` only; `#![forbid(unsafe_code)]`; tested on `wasm32-wasip1`):
  - `CameraRig` (`new`, `command`, `step`, `sample`, `pose`, `previous_pose`, `snapshot`, `stats`, `enable_trace`, `set_config`, `view`, `active_shot`, `has_focus`), `RigStats`, `RigSnapshot`;
  - configuration: `CameraRigConfig` (`hard_lock`, `interpolated_lock`, `sanitized`), `FocusMode`, `FollowConfig` / `FollowMode` (Lock, exact critically damped Spring), `LookaheadConfig` (`disabled`) with `Engage` and `StopPolicy`, `ShakeConfig`, `BoundsConfig` / `BoundsExtents` (Exact, Symmetric), `QuantizeConfig` / `MovingQuantize` (SubPixel, SceneTexel, WholePx), `ZoomConfig` (`disabled`);
  - input: `RigInput`, `RigInputRecord`, `CameraTarget`, `ViewInfo` (`zoomed`, `half_extents`), `CameraMotionPrefs` (`from_reduced_motion`, `FULL`, `REDUCED`), `ShakeLevel`;
  - commands: `StampedCommand` (`at_tick`), `CameraCommand` (`Cut`, `PushShot`, `ReleaseShot`, `Kick`, `Rumble`, `RumbleFloor`, `Zoom`, `ZoomReset`, `SetBounds`, `SetView`, `Configure`), `Shot` / `ShotId` / `ShotFocus` / `ShotMove` / `EaseCurve` / `ShotHold` / `ShotReduced`, `KickPreset` / `KickEvent`, `RumblePreset` / `RumbleEvent`, `ZoomRequest` / `ZoomStop` / `ZoomMode`, `BoundsTransition`;
  - output: `CameraPose` (`focus`, `look_at` in (X, Y, H), `center`, `shake`, `zoom_steps`, `lead`, `shot`; `position`, `prefetch_point`);
  - zoom maths: `allowed_zoom_scales`, `ZoomScales`, `zoom_step_count`, `zoomed_scale`, `resolve_zoom`, `ZoomResolution`;
  - traces and replays: `CameraTrace` (`patina-camera-trace v1` text, `parse`), `TraceRecord`, `ReplayHeader`, `ReplayEvent`, `ReplayLog`, `RecordedRig`, `replay`;
  - `num`: the deterministic helpers (`grid_round`, `packer_snap`, `spring_step`, `spring_decay`, `hash32`, ...) and the capacity constants.
- **`engine_render` camera adapter:** `CameraRigPlugin` (step in `FixedPostUpdate`, apply in `PostUpdate`; no extract or render system), `CameraRigComponent`, `CameraFollow`, `CameraZoom`, `CameraCommandQueue`, `CameraRigView`, `CameraRigDiagnostics`, `camera_view_info`, `camera_view_info_for_mode`, `impl From<&ViewportLayout> for ViewInfo`, `camera_rig_step`, `camera_rig_apply`.
- **`ViewportLayout::zoom_scales` / `ViewportLayout::zoomed`:** integer composite-scale zoom steps with an exact texel upscale (maths only; the zoom render path is planned, T-137 P1b-1).
- **`engine_platform::prefers_reduced_motion`** (browser `prefers-reduced-motion`; `None` on native; never applied automatically), also in `engine::prelude`.
- **Facade:** `engine::camera` and the `camera` feature (default; implied by `render`).
- **`overworld` example:** opt-in `--camera-rig` (or `OVERWORLD_CAMERA_RIG=1`): an interpolated Lock rig with exact map bounds. Without it the example is unchanged.
- **CI (P1a-0 and P1a-1):**
  - a `gpu-tests` job on Mesa software drivers (lavapipe Vulkan and llvmpipe GL, `ENGINE_GPU_TESTS=1`) that runs the `engine_render`, `engine_ui`, `engine_text` and `engine_tilemap` GPU suites, so the readback goldens, the lighting and camera Off pins, the UI/text goldens and the tilemap chunked-batching and palette-cycle readbacks run on every push;
  - a `wasi-camera` job (`wasm32-wasip1` under wasmtime): clippy and the `engine_camera` tests, which compare spring coefficients, scenario traces and replays with the same checked-in fixtures as the native jobs.
- Tests: follow, lookahead, shake, bounds (10 000-walk property test), quantization, shots, zoom, (X, Y, H) pose, determinism (`coefficients_bit_equal_native_wasm`, `traces_match_fixtures`, serde round trip, small generic fixtures, no platform maths), replay and budget suites in `engine_camera`; the zoom layout tests in `engine_render::math`; the adapter suite `tests/camera_rig.rs` (Off data pin, frame-rate independence, zero-step frames, ordering and late movers, the Lock + interpolate target-phase snap at α 0.5 and negative coordinates, the spring jitter bound, cuts, views, preferences, the zoom mask); the GPU pins `camera_rig_absent_is_byte_identical_readback` and `camera_rig_hard_lock_frame_equals_manual_camera` (Vulkan and GL); a facade smoke test. Fixtures are generic numbers only (`crates/engine_camera/tests/fixtures`, about 300 KB), plus `replay/recorded_grid_session_01` (about 300 KB at P1a, about 345 KB after the P1b-3 refresh, capped at 352 KiB): a downstream game's recorded scripted session (per-tick inputs and every command: cuts, bounds, views, configuration switches, shots, kicks and a rumble), replayed natively and on `wasm32-wasip1` against its recorded trace; the fixture size guard covers it (640 KB in all).
- `engine_camera` review fixes (no fixture changes):
  - shot cuts (a `Cut` move, `ShotReduced::Cut` without sweeps, a spring with an invalid ω, a non-finite move, a revealed shot) and a `SetBounds { Cut }` that changes the rect reset the interpolation history, so `sample` never pans across them;
  - `sample` keeps the rest snap of a centre that did not move and clamps a moving one to the current bounds limits (no frame outside the level after a bounds cut or a resize);
  - once a rig has stepped, due queued `SetBounds`, `PushShot` and `ReleaseShot` apply before a later due immediate command, and a re-evaluation shows where a shot move by cut lands (a cut: no sample pans to it); before the first step queued commands wait for it and its real preferences (a reduced-motion `Drop` shot is never shown), and an immediate `SetBounds { Cut }` removes the earlier queued `SetBounds` it replaces;
  - a shot's zoom follows the shown top shot (released on replace, cover and removal, re-applied on reveal);
  - the soft band is limited to half the travel (monotonic on narrow levels); the lookahead snap never exceeds `max_slew`;
  - poses and samples stay finite on grid overflow, the shake quantum is sanitized to [1/256, 64], a deserialized rig sanitizes its configuration, a cut to an unframeable focus is ignored;
  - `RecordedRig` records non-finite values in a canonical finite form, so such sessions round-trip through JSON lines (finite recordings are byte-identical);
  - kick sequence indices stay in `u64` (native == `wasm32` after huge tick jumps); `zoom_step_count` (and `ZoomScales::count` / `size_hint`) is arithmetic.
- `engine_render` adapter review fixes (no fixture changes; Off and the no-rig path unchanged):
  - a queued `Configure` gets the app's fixed step (`step_secs = Time::fixed_delta_secs()`), so a no-op reconfigure at 30, 64 or 120 Hz no longer runs one step at 1/60 s;
  - a rig that has never stepped and has received no `Cut` starts where its camera is (a `Cut` to `Camera2d.position` minus the follow offset, before queued commands; new `CameraRig::has_focus`), instead of showing the origin and panning back; the docs ask for a `Cut` on spawn;
  - rigs and `CameraFollow` targets are ordered by `Entity::id()`, then `to_bits()`, as documented (a respawn in the same slot keeps the primary role);
  - `CameraCommandQueue` keeps commands while no rig exists (the newest 64; older ones dropped and counted in `commands_without_rig`), so commands sent before a deferred rig spawn reach it; still no component is written;
  - the late-move diagnostic skips a frame whose `PostUpdate` hands a due `Cut` to the commanded rig (a teleport with its cut);
  - under `ScalingMode::IntegerCrop` the adapter frames only the visible part of the scene (`camera_view_info_for_mode`: `min(logical, ceil(surface / S) + 1)` per axis), so the bounds clamp no longer keeps the cropped margin inside the level; `Letterbox` and `Expand` are bit-identical;
  - `ViewportLayout::zoomed` returns the identity when the zoomed aperture or origin would overflow `i32` (no debug panic, no wrapped scale);
  - tests: `queued_configure_runs_at_the_fixed_rate` (30 Hz), `rig_without_cut_starts_at_its_camera`, `seed_yields_to_cuts`, `entity_order_ignores_generations` (despawn and respawn), `teleport_with_a_cut_is_not_a_late_move`, `commands_wait_for_a_deferred_rig`, `queue_without_rig_keeps_the_newest_commands`, `integer_crop_view_contains_the_visible_scene`, `integer_crop_bounds_frame_the_map_edges`, `layout_view_uses_the_scaling_mode`, `zoomed_overflow_is_identity`.

### Changed (docs, `T-137` P1a)
- `Stage::Update` docs no longer claim engine camera follow there; `ARCHITECTURE.md` lists `engine_camera`, the adapter, the `camera` feature, the rig's place in the frame and ADR-0009.

No rendering output changes without a rig. `Camera2d`, `ExtractedCamera`, `ExtractedView` and `CompositeUniform` are unchanged. New workspace crate `engine_camera`; `libm` (already locked at 0.2.16) becomes a direct dependency; no new external crate.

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
