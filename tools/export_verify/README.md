# Export proofs for starter-art scenes

Scenes painted with Studio's starter palette and built from the starter prefabs export as real
games. These checks build each proof scene through MCP (the same commands Studio and agents
use), export it, and check the running game.

```sh
cargo build -p engine_mcp --bin patina-mcp
cargo run -p xtask -- web-build --example authored_scene
export PATINA_WEB_PLAYER=$PWD/target/web-dist/authored_scene
W=$(python3 tools/export_verify/build_scenes.py target/debug/patina-mcp target/export-verify starter web)
node tools/export_verify/starter.mjs "$W" webgl2
PATINA_HEADED_GPU=1 xvfb-run -a node tools/export_verify/starter.mjs "$W" webgpu
```

- `painted` / `painted.mjs`: the painted meadow tile matches the starter atlas pixel for pixel,
  and tall grass is blended on the half-tile grid.
- `starter` / `starter.mjs`: the player is drawn from the starter art at its spawn, walks with
  the arrow keys, stops at the Collision layer's wall, and the camera follows it.
- `meadowbrook` / `meadowbrook.mjs`: the bundled template exported unchanged; the player walks
  to Rowan, the talk hint shows, **E** runs `behaviors/guide.pscript`, and the greeting shows
  in the dialogue banner.

For a native check, export with `linux` and `PATINA_NATIVE_PLAYER` set to the built
`authored_scene` example, then run the exported binary with
`--smoke-ticks 120 --smoke-move 1,0`: it prints the player's position (`player=232,96`, stopped
by the wall) in `PATINA_AUTHORED_SCENE_READY`. For Meadowbrook,
`--smoke-ticks 200 --smoke-move -1,-0.25 --smoke-interact` walks toward Rowan, talks once in
reach and prints `PATINA_DIALOGUE Rowan: Welcome to Meadowbrook! ...`.
