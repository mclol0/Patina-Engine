# engine_camera test fixtures

Generic numbers only, no game names. Every file is embedded with include_str, so the same tests
run native and on wasm32-wasip1 (wasmtime in CI) and compare against the same text.

- `coefficients.txt`: omega, h and e bits of the spring decay (e = exp(-omega h) by libm) for the
  omega and h grid in `tests/determinism.rs`.
- `traces/*.trace`: expected traces of the scenarios in `tests/common/scenarios.rs`.
- `replay/synthetic_grid_walk.jsonl` and `.trace`: a deterministic synthetic stream from
  `tests/common/synthetic.rs` (grid walk, resize, bounds, kicks, rumble, shot, cut, lead on,
  reduced motion) and its expected trace.
- `replay/recorded_grid_session_01.jsonl` and `.trace`: a downstream game's recorded scripted
  session (generic numbers only): a grid walk with a stop and a Rumble, then Kick, PushShot,
  ReleaseShot, SetBounds, Configure and Cut, and its expected trace. It is a row in the
  `FIXTURES` table in `tests/replay.rs`; the downstream game writes the stream, and bless
  rewrites only its trace after an intended change.

To regenerate after an intended change: `ENGINE_CAMERA_BLESS=1 cargo test -p engine_camera`
(native only; CI never sets it), then review the diff. Files keep LF line endings
(`.gitattributes`).
