# Bracken Square

Run `cargo run -p engine --features town-example --example town_day`. Launch the browser version with `cargo xtask web-serve --example town_day --release`.

The teal guard patrols the square. The coral courier follows a delivery route around two hedges. The guard chases when a collision ray reaches the courier, searches the last sighting, then resumes the patrol when the memory expires. The amber resident chooses between the market, home and shelter using the world clock and forecast.

Click the guard or resident to see the selected node, action, utility scores, blackboard and perception. Tab cycles the selection. Space pauses, the period key advances one fixed tick, and R restarts at the beginning of the afternoon. The courier follows an authored route and has no brain to inspect.

At 30 fixed ticks per second, the first chase starts on tick 26. The first search starts on tick 90. Rain begins on tick 210. The resident heads home on tick 450 after the rain clears. The GPU-free `engine_ai::town::TownDay` runs the same physical movement, clock, weather and decisions as the window. Its `inspect` method returns the shared `InspectorFrame` for actor 1 (guard) or 2 (resident).

Run `cargo test -p engine_ai --features town-example town::` for the 1,500-tick replay. It also checks that the resident reaches all three destinations and that walkers stay clear of solid buildings. The gameplay data lives in `testdata/brains/`.

![Resident at Bracken Square with live decision scores and perception](../../../../docs/screenshots/town-day.png)

The same scene can preview a selected project brain in Patina Studio and through the SDK tools. [Studio and MCP preview](../../../../docs/ai-preview.md)

The browser interaction gate clicks the actors in the running canvas and reads the inspector heading from the presented pixels. Build the web example, set `PATINA_PLAYWRIGHT_ROOT` to a directory containing Playwright, then run `node tools/ai_verify/town.mjs target/web-dist/town_day webgpu` and repeat with `webgl2`. Set `PATINA_SOFTWARE_GPU=1` to exercise Chromium software adapters.
