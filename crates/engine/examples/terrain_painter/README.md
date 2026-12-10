# Mason's Yard

Run `cargo run -p engine --features terrain,nav --example terrain_painter`. The browser command is `cargo xtask web-serve --example terrain_painter --release`.

The mason in the yellow hat moves with the arrow keys or WASD. The courier in red travels between the two flags. The amber dots trace its current navigation path.

Drag across the yard to paint. Press **1** for a stone wall, **2** for a gravel path, or **3** to erase. The right mouse button also erases. **R** restores the yard and both characters. A wall brush leaves occupied cells and the yard perimeter alone.

Close the two-cell gap in the middle wall. The courier uses the route around the wall, and the mason stops when walking into it. Erase the two cells and walk the mason through. The footer shows the actual kinematic contact state and how many atlas cells and chunks the last edit touched.

The scene binds the Terrain IntGrid to its Ground display using the yard's 47-mask stone and four-corner gravel rules. The fixed-step brush updates the same `LiveTerrain` used for physics and pathfinding. The renderer changes sprite source rectangles only for atlas cells returned by the edit. The example reads the one-based IDs from `testdata/terrain/yard.json`. The matching PNG atlas can be regenerated with `python3 tools/assets_verify/yard_atlas.py`.

![The courier reroutes around the newly painted stone wall](../../../../docs/screenshots/terrain-painter.png)

Run `cargo test -p engine --features terrain,nav --example terrain_painter` for the collision sweep, atlas coverage and completed courier detour. To check presentation and input in Chromium, build the web example, set `PATINA_PLAYWRIGHT_ROOT` to your Playwright package directory, then run `node tools/terrain_verify/yard.mjs target/web-dist/terrain_painter webgpu` and repeat with `webgl2`. Set `PATINA_SOFTWARE_GPU=1` for software adapters.
