# Patina 2D handoff

**Branch** `main`. Use `git log -1 --oneline` for the exact tip, including this handoff. Last verified implementation and documentation batch ends at `14cb081`. Last confirmed public main is `39087b0`. Acknowledgment of the next push comes from `git ls-remote origin refs/heads/main`. Run `git status -sb` for live uncommitted files.

## In progress

- **Publish the verified 2D batch and contributor rules.** This first handoff accompanies the verified 29-commit batch. Root `AGENTS.md` now contains both canonical blocks, checked byte-for-byte against the approved plan, and `CONTRIBUTING.md` links them. Push via ordinary `git push origin main`. The desktop memory harness fix is already in `bf4275d`. Check the public Actions run for this push, including both desktop jobs and both Mesa jobs.
- **Expanded roadmap.** Reconcile `TODO.md` and `STATUS.md` with the approved 2D-A through F, MCP-0 through 8, debugger controls, deferred 3D, Memory64 trigger conditions and standalone distribution. Document area/save IDs, navigation reads and audio hooks. Existing Studio panels still need shared-command parity.
- **Foundation work.** Parallel scopes for this checkout are the standalone release bundle, the shared command/protocol foundation, and fixed-tick tween runtime. Command work starts in `engine_scene` and the stdio adapter; release work in the tag workflow and packaging tools; tweens in `engine_core::tween`. Each worker runs focused tests. The main session owns this file, integration, commits, pushes and hosted CI.

## Next up

- Localization, versioned atomic saves and profiling/bot fixtures; then navigation and AI using the existing kinematic collision data. Share reflected commands between Studio, MCP and headless tests before introducing more panels.
- Verify one downloadable Studio + SDK bundle on each hosted desktop platform, then cut a versioned prerelease after verification.

## Done

- Through `14cb081`: proxy lighting, physics, weather/fog, particles, oblique meshes, transitions, streamed areas, positional/streamed audio, Studio authoring and local debugger. Native workspace 769 tests, Wasmtime 161, Mesa Vulkan/GL readbacks, Chromium, strict Clippy and nine release size gates passed. Largest bundle 1.026 MiB. See [status](../STATUS.md).

## Blocked

- Representative mobile/1080p lighting timings need physical GPU hardware. Windows capture needs a Media Foundation encoder and real latency measurements. External game replay needs an adopting game. A standalone local debugger is the supported direction.

## Cold pickup

Read this file, [roadmap](../TODO.md), [status](../STATUS.md) and root contributor rules. The owner brief and approved plan on Homebase are `~/WorkDIR/codex-patina/{brief,plan}-2026-12-10.md`. Join the default collaboration project as the working agent and check the messages on T-192. Send progress to Muse at commit batches, blockers and approximately hourly. Engine only, 2D first. Use the shared command bus and fixed-width persisted data. Keep this list current while working and include it with each push. Prefer small, focused commits.

From the checkout root, export `PATH="$HOME/.cargo/bin:$PATH"` and `CARGO_TARGET_DIR="$PWD/target"`. Run `cargo fmt --all -- --check`, strict Clippy for touched crates and `cargo test --locked --workspace --features engine/mesh3d`. Use `cargo xtask size-report --release` for the WebAssembly budget.
