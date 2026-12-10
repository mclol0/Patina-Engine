# Contributing

Read the [contributor rules](AGENTS.md), [active handoff](docs/HANDOFF.md) and [roadmap](TODO.md) before editing. Format and lint the crates you touch and run their tests. At a milestone run `cargo test --locked --workspace --features engine/mesh3d` and exercise the relevant browser or GPU paths. Include the updated handoff in every push.

For browser graphics changes, verify 2D on WebGPU and on the WebGL2 fallback. Record the actual backend and any unavailable hardware gates. [Browser graphics rule](AGENTS.md#hard-rule-for-browser-graphics)
