# 2D Spline Terrain (`engine.spline_terrain_2d`)

Patina's 2D spline terrain builds smooth or cornered hillsides, rolling platforms, and closed island
contours from fixed-width control points with deterministic fill meshes, top-edge cap ribbons, and
surface/circle collision queries.

## Core Data Model (`engine_core::spline_terrain`)

- `SplineTerrain2dConfig` is pointer-width clean (`u16` subdivisions, `i16` draw order, fixed
  `[f32; 2]` positions, `[f32; 4]` RGBA tints, bounded `MAX_SPLINE_POINTS = 128`,
  `MAX_SPLINE_SUBDIVISIONS = 16`).
- Each `SplinePoint2d` carries a local pixel `position` (`+X` right, `+Y` down), a
  `SplineTangentMode` (`smooth` Catmull-Rom or `corner` linear span), and a per-node `cap_height`
  extruded along the outward surface normal.
- Open splines (`closed: false`) generate a vertical skirt down to `base_y` and a continuous top
  cap ribbon. Closed splines (`closed: true`) triangulate arbitrary simple (including concave)
  polygons via deterministic ear clipping and cap upward-facing island rim edges.
- `EvaluatedSplineTerrain2d` exposes `sample_surface_y(world_x)` for slopes/hillsides,
  `resolve_circle_collision(center, radius)` for solid contour collision, and `canonical_digest()`
  for cross-width (`x86_64` / `aarch64` / `wasm32`) replay verification.

## Rendering (`engine_render::SplineTerrain2dPlugin`)

- `SplineTerrain2dPlugin` evaluates `SplineTerrain2dConfig` entities each frame and submits fill
  and top-edge cap meshes through `ObliqueMesh2d` with exact `(Y, H)` depth ordering (`y - h = py`,
  `y + h = D`) and zero storage buffers — running identically on Vulkan, GL, WebGPU, and WebGL2.
- Optional project-relative `fill_image` and `cap_image` textures tile cleanly via `uv_scale`; when
  omitted, Patina uses a cached 1×1 white texture tinted by `fill_tint` and `cap_tint`.

## Studio, MCP, & Export Parity

- Registered as `"engine.spline_terrain_2d"` (`settings` validated JSON field with JSON schema) in
  `ComponentRegistry::with_engine_defaults()`, making it discoverable via `docs_search` and
  `schema_describe` and editable/undoable through the shared command bus (`entity.spawn`,
  `component.set`, `undo`, `redo`).
- **Patina Studio:** `View → Spline gizmos` renders the soil fill, grass cap ribbon, smooth contour
  outline, edit-mode outward normals, and control handles (green diamonds for `smooth`, amber
  squares for `corner`) in both Edit and Play modes.
- **MCP Debugger:** `debug_session` hashes evaluated spline terrain geometry into `state_digest`,
  renders fill/cap contours and control handles into `capture` PNGs, and verifies deterministic
  `debug_pins` replays.
- **Unified Export:** `export_web` and `export_desktop` validate `engine.spline_terrain_2d`, bundle
  referenced `fill_image`/`cap_image` assets, and mount `SplineTerrain2dPlugin` in `authored_scene`.

## Playable Example

Run the interactive hillside demo natively or in a browser (WebGPU primary, WebGL2 fallback):

```bash
cargo run --example rolling_ridge --features "render,input"
cargo run --locked -p xtask -- web-build --example rolling_ridge
```

Hold **ArrowRight / ArrowLeft** (or **D / A**) to roll across the Catmull-Rom hillside and press
**Space** to sculpt the central ridge crest live.
