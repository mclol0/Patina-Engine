# ADR-0008: World-Space Contract, World Clock, and Environment

- **Status:** Accepted (T-137 P0; engine program decisions PD1 (3D path) Option A, PD3 and D8).
  - Amends ADR-0002 §4: the 2.5D mesh path's camera is `SceneView::view_proj_oblique`; a perspective camera stays possible later.
  - Lighting v1 is [ADR-0007](0007-lighting-v1.md), which builds on §1-§5.
- **Date:** 2026-12-04; §9 added 2026-12-08 (hub #2186, ruled in #2188).

## Context

Lighting, particles, weather, positional audio, camera feel and the future mesh path all need to agree on three things: where a point is in height, what time of day it is, and what the weather is. Without one shared answer, each system would invent its own height convention and its own clock. The engine program fixes the constraints:
- One 3D-ready world-space contract now, the mesh pipeline later (PD1 Option A).
- A continuous hour that comes from an authoritative server field (D8). Clients follow it without visible jumps.
- Weather simulated deterministically on the server (PD3) and read by many presentation systems.
- GPU-free maths that server code can use, WebGL2/`wasm32` safety, and no game names or numbers in engine code.

## Decisions

### 1. Lighting space and camera contract
- **Axes:** X = world x (east, screen right); Y = ground depth (+Y toward the viewer, screen down); H = height in world px.
- `Vec3.z` holds H. H is never `Transform.position.z`, which keeps its depth-only meaning (`DEPTH_RANGE`).
- **Camera contract:** a point (X, Y, H) is drawn on the 2D world plane (`Transform` / `Camera2d` px, not surface pixels) at (X, Y − H).
  - A texel drawn at plane y `y_s` with height H has ground Y = `y_s + H`.
  - The depth key is Y + H; larger is nearer the viewer.
- **Sprites:** a sprite's `Transform` (x, y) is its pivot. The pivot is at the feet only if the game sets `Sprite.pivot` that way.
  - The lighting-space foot is `from_plane((x, y + foot_offset_y), base_h)`, so ground Y = `y + foot_offset_y + base_h` for an entity on raised ground of height `base_h`.
  - `YSort::elevation` is draw order only, never H.
- The helpers are pure functions in `engine_core::world_space` (`to_plane`, `from_plane`, `ground_under`, `depth_key`).

### 2. Light directions
- Directions are unit vectors **toward** the light.
- `light_direction(azimuth, elevation)` = `(sin a·cos e, −cos a·cos e, sin e)`. The azimuth is a compass bearing clockwise from screen-up north: 90 = east (+X), 180 = toward the viewer (+Y).
- `from_shadow_screen_angle(θ, e)` equals `light_direction(270 + θ, e)`: ground shadows fall θ below the screen horizontal, to the right.
- **Shadow offset per unit height:** `d = −(L.x, L.y) / L.z = −horiz(L) / tan(elevation)` (`shadow_offset_per_height`, `None` at or below the horizon).
  - Elevation 60° with shadows 14° below the horizontal gives d ≈ (0.56, 0.14).
  - Elevation 60° with shadows 48° below the horizontal gives d ≈ (0.39, 0.43).
- The inverses `light_azimuth_deg` and `light_elevation_deg` return 0 where the angle is undefined.
- Trigonometry runs in `f64` and returns `f32`. It is not guaranteed bit-identical across platforms, so it stays out of lockstep simulation state.

### 3. Oblique projection
- `SceneView::view_proj_oblique`: clip x as `view_proj`; clip y from Y − H; depth from Y + H. Orthographic.
- The depth is normalised so that every point whose plane y lies in `world_bounds()` with |H| ≤ `OBLIQUE_HEIGHT_RANGE` (4096 px, the planned light-map height cap) gets a depth in [0, 1].
- At H = 0 its clip x, y and w equal `view_proj`'s.
- `SceneView::oblique_depth(key)` exposes the same mapping for sprites that will write their own depth against meshes.
- It is unused until the mesh path (T-137 P8). Sprites stay on `view_proj`.

### 4. World clock
- **Representation:** `WorldTime` is an `i64` day plus `f64` seconds-of-day in [0, 86 400).
  - One world day is always 86 400 world seconds.
  - Rate = 86 400 / `day_length_secs` × `time_scale` world seconds per simulation second.
- **Stepping:** `WorldClock::advance(dt)` is the only way time moves. There are no wall-clock reads.
  - The clock uses only IEEE add, mul, div, round and `rem_euclid`, so native and `wasm32` results are bit-identical.
  - Precision does not decay with session length.
- **Server authority:** the server sends `WorldClockState` (time, day length, time scale, calendar, pause) or a bare `WorldTime`. Both are serde types; the wire format is the game's.
- **Client sync:** `sync_state` adopts the rate, calendar and pause, then `sync_to` reconciles the time:
  - it snaps on the first sync, beyond `snap_threshold_secs` (default 900), or while the local clock is stopped;
  - otherwise it slews by at most `max_slew` (default 0.25, never above 1) of each nominal step, so the clock never runs backwards except across a snap;
  - `snap_count` counts every discontinuity.
- **Seasons:** `SeasonPosition` splits the year into N equal seasons. Games name them.

### 5. Environment
- **Contents:** one resource with private fields, a `ClockSnapshot` and a `WeatherState`. The weather fields are cloud cover, precipitation kind and rate, fog density, wind (lighting space, world px/s), temperature (°C), humidity, surface wetness and snow cover.
- **Defaults:** clear and calm (15 °C, 50 % humidity, everything else 0).
- **Writers:** consumers only read. Writers use `set_clock` (the plugin) and `set_weather` (the atmosphere system, T-137 P5). Weather is sanitised on every write and on deserialisation.
- **Change counters:**
  - `revision` changes on any change.
  - `weather_revision` changes only when the weather does; weather consumers watch it.
  - Clock discontinuities show as `ClockSnapshot::snap_count`.
- **Growth:** types that will grow are `#[non_exhaustive]`.

### 6. Plugin and stages
- `EnvironmentPlugin` is opt-in. It inserts `WorldClock` and `Environment` and runs `advance_environment`:
  - `ClockTick::Frame`: in `PreUpdate`, by `Time::delta()`. The whole frame, `Extract` included, sees one snapshot.
  - `ClockTick::Fixed`: in `FixedPreUpdate`, by `Time::fixed_delta()`. Tick-deterministic, for headless simulations.
- Adding the plugin twice replaces the resources but registers the system once.
- `Time::delta()` and `Time::fixed_delta()` expose the exact `Duration`s, so the frame delta is not rounded through `f32`.
- Servers without `App` drive `WorldClock` directly.

### 7. Off is unchanged
- Nothing reads `Environment` or calls `view_proj_oblique` yet. No pixel, pass, allocation or golden changes. This held when this ADR landed; from ADR-0010 M6 on, 3D renderers read the weather as §9 sets out.
- Every change is additive; no existing public signature changed.

### 8. Game-agnostic
- Games own their day length, calendar, season names, sun arc and weather presets.
- The engine carries only generic units and defaults: a real-time day, a 365-day year, and 15 °C.

### 9. Fog density and atmosphere ownership
Adopted 2026-12-08 (hub #2186, ruled in #2188).

- **What `fog_density` means:** `WeatherState::fog_density` is a normalised scalar with no physical unit. 0 is clear and 1 is the densest fog the game renders. Each renderer maps it with its own settings:
  - **2D:** effective `PostFog` opacity is `FogSettings::opacity × WeatherState::fog_density`. `AtmospherePlugin` opts into this mapping. A clock-only environment retains authored fog. Games supply a sequence of weather presets with hold and transition durations in fixed ticks through `Atmosphere::new`. The advance/seek API also runs on headless authorities.
  - **3D:** extinction is `max_extinction × fog_density`, with exponential height falloff (ADR-0010 M6).
- **Height and colour:** 2D presets can supply an sRGB `WeatherState::fog_tint` override. Its default preserves the authored look colour. Height and falloff remain scene settings.
- **CPU mirror:** M6 adds a GPU-free CPU mirror of its 3D fog formula, pinned with `f32::to_bits` on native and `wasm32-wasip1`, as M4 did for its shadow planner.
- **Sun and sky:** §8 is unchanged. Renderers read `DirectionalLight` and `SkyLight` for sun, moon and sky colour and compute no sun arc from `WorldClock`. `WorldClock` may drive procedural phase, such as star rotation.
- **One writer, many readers:**
  - P5 (the T-137 atmosphere system) is the only weather writer. It owns the `WeatherState` v2 schema, the weather simulation, the 2D fog mapping, and the wetness and snow shading rules that ADR-0010 M8 uses.
  - Renderers only read. Of the `WeatherState` fields, M6 reads only `fog_density` and, optionally, `cloud_cover`. No renderer adds or renames `WeatherState` fields, and outside P5 only tests and showcases call `set_weather`.
  - M6 leaves 2D `PostFog` byte-identical on frames without an active `Camera3d`.

## Consequences

- **Positive:** every later system (lighting, particles, post, audio, camera, mesh path) shares one height contract, one clock and one environment, and the server can run the same clock code as the client.
- **Negative / Trade-off:** clients must receive the authoritative clock state to stay in step, because a bare `WorldTime` cannot carry rate or pause changes. The oblique depth normalisation depends on the current view, so depth values are per view, not world-stable.
