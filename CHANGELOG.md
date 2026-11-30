# Changelog

All notable changes to the engine repository are documented in this file.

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
