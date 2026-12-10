# Patina 2D handoff

**Branch** `main`. Local `5f1b563` adds the shared command host after roadmap `2ce4322`, SDK relocation `a452c28` and full license `d85132d`. Use `git log -1 --oneline` for the exact tip, including this handoff. Last verified implementation and documentation batch ends at `14cb081`. Last confirmed push is `39087b0..04b232b` (original 2D batch, contributor rules and handoff). Verify newer publication with `git ls-remote origin refs/heads/main`. Run `git status -sb` for live uncommitted files.

## In progress

- **Hosted CI.** Push succeeded, ordinary SSH origin returned `04b232b`. The previous run failed both desktop jobs. CI for the fix is [run 48651378559](https://github.com/mclol0/Patina-Engine/actions/runs/48651378559), WASI, both GPU readback jobs and the macOS build/tests passed. Windows and Linux workspace checks are running. The Linux memory gate still uses a mandatory kernel meter. Windows and macOS exercise the full functional corpus.
- **Expanded roadmap.** Wrote `TODO.md` and `STATUS.md` entries for the approved 2D-A through F, MCP-0 through 8, debugger controls, deferred 3D, Memory64 trigger conditions and standalone distribution. Documented area/save IDs, navigation reads and audio hooks. Historical platform proposals are marked retired. Existing Studio panels still need shared-command parity.
- **Foundation work.** Parallel scopes for this checkout are the standalone release bundle, the shared command/protocol foundation, and fixed-tick tween runtime. Command work starts in `engine_scene` and the stdio adapter; release work in the tag workflow and packaging tools; tweens in `engine_core::tween`. The stdio command host and shared Studio Inspector/brush are tested, including typed component discovery, atomic preview/commit, local file-save conflicts, revision checks, undo/redo, and an official SDK handshake. Cross-session editing, full panel coverage and debugger controls remain open. The next worker slice is versioned atomic saves. The main session owns this file, integration, commits, pushes and hosted CI.

- **Localization.** The optional `engine_text::i18n` Fluent loader, selectors, fallback, pseudo text and formatter hooks compile. Bound retained labels and dialogue update on locale changes. `ui_audio` uses two game catalogs and the script VM delivers message keys to the recipient. Local catalog lint and native integration tests passed. The bitmap layout gate found up to 58 pixels of Spanish pseudo text in a 52-pixel button interior. The localized dock is being resized and retested. Browser size and layout checks are in progress. Add opt-in Fluent catalogs, locale fallback and pseudo mode, then exercise locale changes with menu labels and dialogue. Verify `cargo test -p engine_text -p engine_ui --features engine_ui/i18n`, wasm checks and license audit. The command bus agent is building the generic authoring entry point.
- **Release tools.** `xtask` now resolves an installed SDK beside its executable and obtains the build directory from Cargo metadata. Build, fmt, strict lint and 12 xtask tests passed. Local fix `a452c28` passed after SDK relocation. Archive extraction and platform packaging are still in progress. The bundle now includes the full Apache 2.0 license used by the workspace.

- **Tweens.** Authored gatehouse demo animates a door, lantern and panel on fixed ticks, driven by a Patina Script action in the game and Studio play. Native and WASI replay digest `0xf0dddd9364e50ff1`; real stdio tests cover the reflected `engine.tweens` descriptor, preview, validation, undo and save. The rendered sample opened under Xvfb. The full integrated workspace and both GPU suites are being re-run for this slice.
- **Versioned saves.** Format/migrations and native/browser storage are starting in `engine_save`. The area streamer needs to persist deltas by asset path and authored entity ID.

## Next up

- Versioned atomic saves and profiling/bot fixtures; then navigation and AI using the existing kinematic collision data. Share reflected commands between Studio, MCP and headless tests before introducing more panels.
- Verify one downloadable Studio + SDK bundle on each hosted desktop platform, then cut a versioned prerelease after verification.

## Done

- Through `14cb081`: proxy lighting, physics, weather/fog, particles, oblique meshes, transitions, streamed areas, positional/streamed audio, Studio authoring and local debugger. Native workspace 769 tests, Wasmtime 161, Mesa Vulkan/GL readbacks, Chromium, strict Clippy and nine release size gates passed. Largest bundle 1.026 MiB. See [status](../STATUS.md).

## Blocked

- Representative mobile/1080p lighting timings need physical GPU hardware. Windows capture needs a Media Foundation encoder and real latency measurements. External game replay needs an adopting game. A standalone local debugger is the supported direction.

## Cold pickup

Read this file, [roadmap](../TODO.md), [status](../STATUS.md) and root contributor rules. The owner brief and approved plan on Homebase are `~/WorkDIR/codex-patina/{brief,plan}-2026-12-10.md`. Join the default collaboration project as the working agent and check the messages on T-192. Send progress to Muse at commit batches, blockers and approximately hourly. Engine only, 2D first. Use the shared command bus and fixed-width persisted data. Keep this list current while working and include it with each push. Prefer small, focused commits.

From the checkout root, export `PATH="$HOME/.cargo/bin:$PATH"` and `CARGO_TARGET_DIR="$PWD/target"`. Run `cargo fmt --all -- --check`, strict Clippy for touched crates and `cargo test --locked --workspace --features engine/mesh3d`. Use `cargo xtask size-report --release` for the WebAssembly budget.
