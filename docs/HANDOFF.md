# Patina 2D handoff

**Branch** `main`. Latest committed 2D milestone at this edit is `963b889`. Run `git log -1 --oneline` for the precise tip including this file. Last confirmed push was `39087b0..04b232b`. Run `git status -sb` for the live index and working tree. Read this list and the latest instructions on collaboration task T-192 before resuming. The Homebase owner brief and plan are in `~/WorkDIR/codex-patina/{brief,plan}-2026-12-10.md`.

## In progress

- **Hosted CI.** [Run 48651378559](https://github.com/mclol0/Patina-Engine/actions/runs/48651378559) validates the desktop memory-test fix. Linux lint/tests/size/license, macOS, WASI and both Mesa GPU jobs passed. Windows built its binaries/examples, then the workspace test step failed (job 149527421228). Public checks expose only exit 1. The next desktop run uses `.github/scripts/report-test-failure.py` to expose a short failing-test excerpt as a check annotation. Synthetic success and failure tests verified the original exit status and escaping.
- **Localization (`963b889`).** `engine_text::i18n`, retained UI labels and `patina.show_message` are implemented. The catalog lint finds all 16 example keys in English and Spanish. The bitmap test caught a 58-pixel Spanish pseudo caption in a 52-pixel interior. The sample’s wider dock and narrower dialogue both pass. Chromium 159 restored identical caption pixels after English, Spanish and pseudo. Native unit/integration, MCP dry-run/undo, the license audit and wasm release builds passed. The default UI measured 1.026 MiB Brotli and the localized version 1.064 MiB. The exact staged workspace with mesh3d, both Mesa backends, native strict Clippy and the localized wasm32 example strict Clippy passed.
- **Release packaging.** `tools/distribution`, `.github/workflows/release.yml`, and the Studio template recorder are ready for integration. The Linux archive was unpacked, Studio opened its 11-entity project, its recorded 60-tick walk/dialogue replay matched, and its own SDK exported a game. Five packaging tests and actionlint passed. The recorded fixture includes the new script actions. Commit after localization, run all three hosted package jobs, then create a prerelease tag at the verified revision.
- **Versioned saves.** The storage worker owns `engine_save` native atomic rotation, migrations, IDB and browser import/export. The streaming worker owns `engine_scene::persistence` and `engine::streaming::persistence` with stable scene/entity IDs and unloaded-area deltas. Native process-interruption, backup recovery and the portable envelope golden pass. The area reload and rename golden passes on WASI. Play through the IndexedDB browser acceptance path before marking done.
- **Profiling and bots.** Opt-in loop instrumentation and a headless input/physics bot fixture are being built. Check `engine_core::profiling` and the native/WASI bot digest. GPU profiling, full budget enforcement and crash bundles are later shipping work.
- The interactive Codex session owns this handoff, selective staging, verification, pushes and CI. Workers share the checkout but do not commit. The generated archives, logs and screenshots are under the single ignored `target/`.

## Next up

- Integrate localization and packaging. Monitor desktop CI and the package runs. Finish saves, streamed deltas and the profiling/bot foundation, then start pathfinding and AI from collision queries. The [roadmap](../TODO.md) carries the remaining 2D-A through F and MCP work.
- After runtime 2D, finish shared Studio/scripting and debugger operations. The local command server currently covers tile painting and component fields. Live attach, settings/assets, full panel parity, debugger control and lightweight docs lookup beyond schema search still need work.

## Done

- `44d9361` fixed-tick reflected tween clips in game, Studio and MCP. Native/WASI gatehouse replay digest `0xf0dddd9364e50ff1`, real rendered sample and stdio authoring passed. Exact staged workspace including mesh3d, strict touched Clippy and Vulkan/GL passed.
- `5f1b563` shared revisioned scene commands and the local stdio MCP host. An official SDK connected. Studio-equivalent subprocess edits, actor permissions, rollback and WASI passed. Exact staged workspace including mesh3d and both Mesa readbacks passed.
- `2ce4322` records the expanded roadmap. `a452c28` fixes SDK relocation and passed 12 xtask tests. `d85132d` includes the full Apache 2.0 license.
- `04b232b` published the original 2D batch through `14cb081`, the contributor rules and this handoff. Proxy lighting, physics, particles/weather, post, oblique meshes, area/audio streaming, Studio and the local debugger are in that batch. Native workspace 769 tests, Wasmtime 161, Vulkan/GL, Chromium, strict Clippy and nine release size checks passed.

## Blocked

Representative mobile/1080p lighting timings need physical GPU hardware. Windows video capture needs an actual Media Foundation encoder and latency measurements. Verifying an external game’s replay requires the adopting project. Keep working on the standalone engine.

## Commands

From the checkout root export `PATH="$HOME/.cargo/bin:$PATH"` and `CARGO_TARGET_DIR="$PWD/target"`. Use `cargo fmt --all -- --check`, strict Clippy on touched crates, `cargo test --locked --workspace --features engine/mesh3d`, and `cargo xtask size-report --release`. For scoped localization and browser reproduction see [the guide](LOCALIZATION.md). See [status](../STATUS.md) and [contributor rules](../AGENTS.md). Confirm the remote tip with `git ls-remote origin refs/heads/main`.
