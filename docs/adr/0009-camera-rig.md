# ADR-0009: Deterministic Camera Rig (Follow, Lookahead, Shake, Bounds, Zoom Steps, Shots)

- **Status:** Accepted (T-137 P1a, camera feel v1; camera scope revision 2.1 and its program rulings).
  - Builds on ADR-0002 §3 (sub-pixel composite): the rig is one more producer of `Camera2d.position`; nothing in ADR-0002 changes.
  - Builds on ADR-0008 §1 (lighting space (X, Y, H), a point drawn at (X, Y − H)).
- **Date:** 2026-12-04

## Context

The engine had no camera behaviour: no follow, lookahead, shake, bounds, zoom curve or scripted pan. Games and the examples wrote `Camera2d.position` by hand, usually from `Update`, which is frame-rate dependent and cannot be replayed. The program asks for one game-agnostic camera that:
- follows with a hard lock or a smooth spring, optionally leads the target, shakes in whole pixels, never shows the outside of a level (except a bounded shake overrun), zooms only by exact integer texel upscales, and runs scripted shots;
- is deterministic across frame pacings, native targets and `wasm32` (replays and CI traces);
- drives both the 2.5D sprite camera and the future oblique mesh path through (X, Y, H);
- changes no pixel for games that do not use it.

## Decisions

### 1. Crate split
- **`engine_camera`** holds the rig. It depends on `glam`, `serde` and `libm` only: no `wgpu`, no ECS, no engine crate. It builds for every engine target including `wasm32-wasip1`, where CI runs its tests. `#![forbid(unsafe_code)]`.
- **`engine_render::camera_rig`** is the ECS adapter: `CameraRigPlugin`, `CameraRigComponent`, `CameraFollow`, `CameraZoom`, `CameraCommandQueue`, `CameraRigView`, `CameraRigDiagnostics`, `camera_view_info`, `camera_view_info_for_mode`.
- **`engine_render::math`** holds the layout maths: `ViewportLayout::zoom_scales` and `ViewportLayout::zoomed`.
- **Facade:** `engine::camera` re-exports `engine_camera` behind the `camera` feature (default; implied by `render`). The prelude adds only `prefers_reduced_motion`, so camera type names never collide with game names.
- Games may own a `CameraRig` directly (for example inside a tick-based presentation) instead of using the plugin.

### 2. Model and stage order
One `CameraRig::step(&RigInput) -> CameraPose` per fixed tick, in this order:
1. due commands (insertion order);
2. preference gates (`CameraMotionPrefs`);
3. zoom step;
4. focus: the primary target or a weighted blend, framed at its screen point (`CameraTarget::screen`, else (X, Y − H)); a missing or non-finite target holds the last focus;
5. lead;
6. desired point `focus + lead + offset`;
7. dead zone and follow (Lock or spring);
8. bounds limits (and the spring's state clamp);
9. top shot;
10. soft band;
11. quantization;
12. shake;
13. pose: `focus` (raw), `look_at` (X, Y, H), `center`, `shake`, `zoom_steps`, `lead`, `shot`.

`CameraPose::position() = center + shake · quantum` is what goes into `Camera2d.position`. Invariant: `center == (look_at.x, look_at.y − look_at.z)`.

Due immediate commands (`Cut`, `SetBounds { Cut }`, `SetView`) do not wait for step 1: they apply when sent and re-evaluate the current pose (§3). So that they never overtake an earlier command, the due queued `SetBounds`, `PushShot` and `ReleaseShot` commands sent before them apply first, in insertion order, with the last step's preferences and view (a queued `SetBounds { Blend }` followed by a `SetBounds { Cut }` ends on the cut's rect). `Kick`, `Rumble`, `RumbleFloor`, `Zoom`, `ZoomReset` and `Configure` depend on the step's tick and view, so they still wait for step 1 and apply after an immediate command sent later. A rig that has never stepped has no preferences yet (they decide whether a `ShotReduced::Drop` shot is shown and whether a bounds blend runs), so before its first step no queued command is applied early: all of them wait for the first step and apply there in insertion order, with its real preferences; only a due immediate `SetBounds { Cut }` removes the earlier due `SetBounds` still queued, which it replaces anyway. A re-evaluation shows the top shot frozen, except that a shot move that arrives by cut (§9) shows where it lands, so the frame before the next step never shows a place that step jumps away from (a `ReleaseShot` followed by a `Cut` shows the player, not the released shot); moving there is a cut, so the interpolation history is reset (§11).

### 3. Timing
- **Step** in `FixedPostUpdate`, as the last system of that stage (`App` runs systems in insertion order and has no ordering API). A target moved after the step makes a Lock camera lag one tick; `CameraRigDiagnostics::late_target_moves` counts it and the adapter warns once. A frame whose apply hands a due `Cut` to the commanded rig is not checked, so a teleport sent together with its cut is not counted.
- **Apply** in `PostUpdate`: queued commands are handed to the rig, a view change re-clamps without a cut (`SetView`), and the pose is written, interpolated with `Time::fixed_alpha()` when the config asks for it (the same α the sprite extract uses).
- **Commands** are kept until due: a `CameraCommandQueue` resource (not `Events<T>`, which can expire on frames with no fixed step) and, inside the rig, a bounded pending list (64). Each command may carry `at_tick`; unstamped ones apply at the next step. `Cut`, `SetBounds { Cut }` and `SetView` also re-evaluate the current pose at once, with no time advance and no trace record. While no rig exists the queue keeps its newest 64 commands (older ones are dropped and counted in `CameraRigDiagnostics::commands_without_rig`), so commands sent before a rig is spawned reach it. A queued `Configure` gets the app's fixed step (`step_secs = Time::fixed_delta_secs()`) before the rig sees it, so a reconfigure never runs a step at another rate.
- **Entity order:** rigs and `CameraFollow` targets are ordered by `Entity::id()` (the slot index; `to_bits()` only makes the order total). The first target is the primary target and the first rig receives the queued commands. Generations do not count, so an entity respawned in its old slot keeps its place.
- **Spawning:** a new rig sits at the world origin. Queue a `Cut` at the target when spawning a rig or inserting one on a camera. A rig that has never stepped and has received no `Cut` is started where its camera is: the adapter sends it a `Cut` to `Camera2d.position` minus the follow offset (the view centre stays put), before any queued command, so a queued `Cut` still wins. A camera at the origin, where the rig already is, is left alone. The seed is an ordinary immediate `Cut` (commands already pending inside the rig follow §2's ordering), and the first step sees the move from the seeded focus to the first target as one tick of focus motion (none when the camera starts where the rig would frame the target).
- **Frame-rate independence:** the rig reads only the fixed tick and step, so pacings of 30, 60, 144 and 240 Hz and jittered pacing give identical traces.
- Ticks should increase; a tick lower than the last resets the time-based state (shakes, rate limit, lead timing). Every tick difference is saturating and stays in `u64` (a kick's sequence index too), so native targets and `wasm32` agree after any tick jump.

### 4. Follow
- **Lock:** the camera equals the dead-zoned desired point every tick. Its state is the unclamped point, so a resize or a bounds cut re-clamps from the target, not from the previously clamped centre.
- **Spring:** the exact critically damped step for a fixed h: `y1 = (y0 + (v + ω y0) h) e`, `v1 = (v − ω (v + ω y0) h) e` with `e = exp(−ω h)` from `libm`, computed on configuration changes only. No overshoot from rest, or when `v0` does not oppose `y0` with `|v0| > ω |y0|`. Optional speed cap: per-tick displacement clamped to `v_max · h`, velocity to `v_max`.
- **Dead zone** per axis: inside `±dz` the follow holds; outside, the target is `desired ∓ dz`.
- **H** (height) uses the same follow mode, so stairs and mounts do not bob the target on screen.

### 5. Lookahead
- Velocity is the target's `velocity_hint` (world px per tick) or the per-tick change of its screen point.
- **Engagement:** `Steps { count, window_ticks }` (chained same-direction step starts; a single step never engages) or `Speed { min, ticks }`.
- **Gap hold:** a velocity is held across pauses of up to `gap_hold_ticks`, so server-paced steps do not pump the lead.
- **Motion:** the lead follows `clamp(v · lead_ticks, ±max_lead)` on a critically damped spring, then each tick's change is capped at `max_slew`, so the target's on-screen speed changes by at most `max_slew` per tick, reversals included.
- **Stop:** both policies keep the lead after a stop for their delay. They differ in how an unengaged lead returns to zero (after the delay, on a direction change, or on an unchained step):
  - `Hold` releases it linearly at the slew limit (`max_slew` per tick) and ends exactly at zero;
  - `Release` eases it on the lead spring, still capped at `max_slew` per tick, so it starts and ends slowly.
- The linear release (`Hold`) steps by `max_slew` and ends exactly at zero, so it never moves by more than the slew limit. On the spring path, once the target lead is zero, a residual lead under half a rest quantum and no larger than `max_slew` snaps to exactly zero; that tick's change is the slewed spring step plus the snap, each at most `max_slew`.
- Off by default; a game may keep it dark until its movement model supports it. Reduced motion turns it off.

### 6. Shake
- **Kicks:** authored per-axis sequences of whole quanta, each value held `hold_ticks >= 2`; `mirror_x` negates x. No noise, no seed: every kick shows identically in every replay.
- **Rumbles:** trauma decays linearly; per knot of `step_ticks >= 4` (a photosensitivity guard) the offset is `max_offset ⊙ bias ⊙ n · τ^p` with integer `p`, rounded at the knot and held. `n` has a magnitude in [0.5, 1) and a hashed sign (`hash32` = SplitMix64 + PCG32 of seed, axis and knot), so the first knot is non-zero for every seed whenever `max_offset · bias · τ0^p >= 1` on that axis. `RumbleFloor` keeps a non-decaying rumble alive while it is sent every tick.
- **Levels:** `Off` (nothing), `Low` (a kick keeps its first non-zero value per axis at `sign · max(1, |v|/2)` and halves the rest toward zero; rumbles are capped at one quantum), `Full`.
- **Sum and limits:** sources sum in start order, clamp to `cap_px`, then per axis to the whole room between the quantized centre and the clamp limit plus `overrun_px`. The overrun is how far a shake may push the view onto the outside colour (a game may set it to its cap); pans and zoom never overrun. A shot with `bypass_bounds` is not room-clamped.
- **Hold on the sum:** the capped sum is held, not only each source. A new summed value is shown only once the previous one has been shown for `MIN_KICK_HOLD_TICKS` (2) ticks. Sources that start on ticks of different parity, a rumble knot under a kick, or a merge that restarts a kick therefore never show a value for a single tick; a value that would last one tick is skipped. Only the room clamp after it may change the value between ticks, as the centre moves (it keeps the shaken view inside the room plus the overrun).
- **Rate limit:** at most `max_starts_per_s` new sources per second; a denied request merges into the strongest active source of its kind (a kick is replaced only by a stronger one; a rumble takes the larger trauma from its next knot).
- The shake is added after quantization, never interpolated, never rotated. On the 1/256 grid the add is exact while `|centre| < 65 536`, so the composite's sub-pixel phase is unchanged bit for bit.

### 7. Bounds
- **Exact extents** (default): `h_lo = floor(N/2)/n`, `h_hi = N/n − h_lo` (N scene texels, n texels per world px), exactly where `SceneView` places the view edges, so odd sizes never show the outside. The limits are rounded inward to the quantization grid; when no grid point fits (a level the size of the view at an odd size, or smaller), the camera centres on the quantized midpoint.
- **Symmetric extents** keep the classic hard-lock clamp: `centre ± W/2`, clamp then round, centring when the level is no wider than the view (it keeps the classic one-pixel leak at odd widths).
- **View size:** the extents come from `ViewInfo::logical_size`. Under `Letterbox` and `Expand` it is the layout's logical size (`camera_view_info`). Under `IntegerCrop` the composite crops the scene to the surface, so the adapter frames only the visible part (`camera_view_info_for_mode`): per axis `min(logical, ceil(surface / S) + 1)`, with `S` in physical px per logical px (independent of the density). The extra logical px absorbs the integer rounding of the centred crop and of the scene's centre texel, so the `Exact` extents always contain the visible scene: no outside is shown, and at most 1.5 logical px of the level's edge stay cropped. A `CameraRigView` should be built the same way.
- **Soft band** `b`: `edge − b + b (u − u²/4)` for `0 < u < 2`, the edge for `u >= 2`: C¹ at the band start, slope 0 at the edge, reached at a finite distance. Per axis `b` is limited to half the travel `(hi − lo)/2`, so the lower and upper bands never overlap and the output never steps backwards on a level only a little wider than the view.
- **Changes:** `SetBounds { Cut }` applies at once (also to the current pose) and, when the rect changes, resets the interpolation history (§11); `Blend { ticks }` lerps min and max per tick and becomes a cut under reduced motion or when either rect is missing. Per tick the unquantized centre moves by at most the follow displacement plus the movement of the limits.

### 8. Quantization and rest snap
- **Moving:** `SubPixel` (1/256 world px; forced to `SceneTexel` when the view has no exact texel upscale), `SceneTexel` (1/n), or `WholePx` (keeps the composite phase at 0 for games that never use the sub-pixel shift).
- **Rest:** once the follow is within one physical pixel of its target with no lead change, no moving shot, no blend and no zoom walk, the centre is rounded to the rest quantum (default one scene texel; an authored quantum is sanitized to [1/256, 64] world px) with `f32::round`.
- Grids are snapped with exact division (`q · g == k` for dyadic grids and for n = 3, 5, 6; n = 7 is within one ulp).

### 9. Shots and cuts
- A priority stack (at most 8): the top shot replaces the follow. `enter`/`exit` are `Cut`, `Spring { omega }` or `Ease { ticks, curve }` (linear, integer-power ease-out, smoothstep; exact durations; power 0 is linear). `hold` is `Ticks(n)` or `UntilReleased`.
- A shot whose `Point` focus or offset is not finite, or whose framed point overflows, is dropped at push and counted in `RigStats::commands_dropped`; it does not replace the entry with its id. A move whose destination or state stops being finite completes at once, so no shot is stuck on the stack.
- Pushing an id already on the stack replaces that entry. Releasing the top shot exits it toward the next shot or the live follow; releasing another removes it without motion; a revealed shot holds with no re-entry.
- `reduced` (`Keep`, `PanOnly`, `Cut`, `Drop`) is the per-shot reduced-motion behaviour. `bypass_bounds` skips the clamp (still quantized).
- A move that arrives at once is a cut: a `Cut` move, a spring whose ω is not finite or not positive, `ShotReduced::Cut` without sweeps, a move whose destination or state stops being finite, and the reveal of a shot that never showed. It resets the interpolation history of the centre (§11), so no frame pans across it. Eases and springs that settle are not cuts.
- A shot's `zoom` holds while it is the shown top: it applies when the shot enters or is revealed again, and walks back to step 0 when the shot exits, is released or replaced, or is covered by a shot without a zoom (a covering shot with a zoom applies its own). A zoom the game set with `Zoom` while no shot held the zoom is left alone.
- `Cut { focus }` resets the spring, the lead, the velocity and the interpolation history. A focus that is not finite, or whose framed point `(X, Y − H) + offset` overflows, is ignored. A new rig starts at the origin until its first cut or step; the adapter starts an uncut rig at its camera (§3).

### 10. Zoom
- Integer composite-scale steps only: the allowed `S'` are multiples of the render density D with `S < S' <= S · max_ratio`, so every zoomed frame has the exact texel upscale `S'/D`. `ViewportLayout::zoomed(k)` shrinks the logical view to `ceil(aperture / S')`, centred in the same aperture. Ratio stops resolve to the nearest allowed `S'` (ties to the smaller); a layout with no allowed step, or the fractional fallback, skips the zoom (recorded in `RigStats`).
- Bounds use the zoomed extents.
- In this release only the maths, the rig's zoom state and the `CameraZoom` component exist. The render path (extracting the zoom, scissoring composite and post, scaling logical-px post parameters, a scene-size resource cache) is planned (T-137 P1b-1); until then the adapter masks zoom preferences, so `CameraZoom.steps` stays 0.

### 11. Interpolation
- `CameraRig::sample(alpha)` returns the pose for a render frame. Without `interpolate` it is the step pose.
- **Lock + interpolate** uses the target-phase snap: the lerped focus is snapped with the sprite packer's own rule `floor(x · n + 0.5) / n`, so a locked, interpolated sprite with a whole-texel pivot keeps its exact on-screen texel and the world scrolls in whole texels (`frac == 0`).
- Otherwise a centre that did not move is the current centre (a camera at rest keeps its rest snap); a moving centre is lerped, quantized on the moving grid and clamped per axis to the current bounds limits exactly as the step's quantization does (not under a `bypass_bounds` shot), so no frame shows outside the level, even when the previous pose was clamped to other bounds or another view. A spring-followed sprite deviates from its continuous position by at most `ts/2 + 0.5` physical px (texel snap plus shift rounding).
- Shake, zoom steps and the shot are never lerped. After a cut — a `Cut` command, a shot move that arrives by cut (§9, also when a re-evaluation shows where it lands, §2), or a `SetBounds { Cut }` that changes the rect — `previous == current`, so nothing lerps across it. Only a `Cut` command also resets the focus and lead history (a shot cut keeps the target-phase focus lerp).

### 12. Determinism
- Only `+ − × ÷`, min/max/floor/ceil/round/sqrt and `libm::expf`; integer powers by repeated multiplication; no hash maps, clocks or random sources. A source scan test pins this.
- Non-finite inputs are rejected: targets are treated as absent, non-finite shots are dropped, and configuration and view values are sanitized. A blend whose sums overflow is recomputed with the weights divided by the largest, else the last focus is held; an overflowing follow or shot holds the last centre, and so does a quantized centre that overflows its grid (beyond about 1.3e36 world px on the SubPixel grid); a height that overflows the grid is shown as 0. The shake quantum is sanitized to a multiple of 1/256 in [1/256, 64]. Every field of a pose and of an interpolated sample is finite. A rig read back with serde sanitizes its configuration on its first command or step.
- `CameraTrace` records the quantized pose per tick in a stable text form (`patina-camera-trace v1`: tick, centre × 256, shake, zoom steps, shot).
- CI compares the spring coefficients and scenario traces with checked-in fixtures on Linux, Windows, macOS and `wasm32-wasip1` (wasmtime), so equality means native == wasm.
- **Replays:** `RecordedRig` records every step input and command (`ReplayLog`, JSON lines: a header, then one event per line); `replay` reproduces the trace. Recordings carry generic numbers only. JSON has no NaN or infinity, so values the rig rejects or replaces for being non-finite are recorded in a canonical finite form it treats identically (an invalid target or a rejected cut or shot point becomes `(0, f32::MAX, −f32::MAX)`, whose framed point overflows; a non-finite hint becomes `None`, a spring ω `0`, a zoom ratio `1`, rumble values `0`, a bounds rect `None`, a configuration its sanitized form). Finite values are recorded unchanged, so version 1 files and their bytes stay the same.

### 13. Accessibility
- `CameraMotionPrefs { shake, sweeps, zoom, lookahead, bounds_blend }`; `from_reduced_motion(true)` turns everything off.
- The adapter uses a `CameraMotionPrefs` resource, else `from_reduced_motion(ViewportConfig::reduced_motion)`.
- `engine_platform::prefers_reduced_motion()` reports the browser's `prefers-reduced-motion` (`None` on native). The engine never applies it by itself; games map it to their persisted setting.

### 14. Off is byte-identical
- Without `CameraRigPlugin` no system, resource or frame-path function changes.
- With the plugin and no rig, two systems run on empty queries and write no component; the command queue keeps its newest 64 commands for a rig spawned later. No extract or render system is added in this release.
- `Camera2d`, `ExtractedCamera`, `ExtractedView` and `CompositeUniform` are unchanged.
- Pinned by data tests in normal CI and by full-frame readbacks with the look stack on (Vulkan and GL) in the GPU job.

### 15. Game-agnostic
- Presets, kick sequences, caps, lead profiles and bounds are game data. The engine ships generic presets (`hard_lock`, `interpolated_lock`) and generic numeric fixtures only.

### 16. Performance
- A step is O(targets + sources + shots + pending) with scalar maths; sources, shots and pending are bounded (8 / 8 / 64) and the cost is linear in the targets passed (there is no target cap). The zoom step count is arithmetic, so it costs the same for any composite scale. The only transcendental runs on configuration changes and spring moves.
- No allocation per tick: every buffer is reserved at creation and reused (pinned by a capacity fingerprint over 20 000 steps).
- Budget: at most 10 µs per step with 8 targets, 4 shake sources and 4 shots (measured well under 1 µs natively).

## Consequences

- **Positive:** one camera for every game, with tested feel parameters, deterministic traces and replays, exact pixel-art rules (whole-texel scene, whole-quantum shake, exact zoom upscales) and accessibility built in. Games keep full control: they may use the plugin, own a rig, or write `Camera2d` themselves.
- **Negative / Trade-off:** ordering is by registration (no ordering API), guarded by documentation, a diagnostic and tests. Zoom ships as maths only until the render path lands. Spring-followed interpolated sprites keep a bounded sub-texel jitter; smooth scrolling with a perfectly still focus sprite needs a per-sprite camera-phase packer mode (deferred).

## Deferred

- **P1b-1:** the zoom render path (zoom extract with insert/remove, layout override, composite and post-resolve scissor, logical-px post scaling, scene-size resource cache, zoom goldens) and sub-pixel goldens at several `frac` values.
- **P1b-2:** game-side zoom holds. (The scripted camera cues once listed here landed in P1b-3 as the `engine_script` built-in action `patina.camera_shake` with a host-set per-recipient `CueRateLimit`; see the CHANGELOG.)
- **Later:** movement-mode leads in games (they depend on game server features), a per-sprite camera-phase packer mode, the editor's play mode on `CameraRig::step`, the oblique mesh fixture, the browser WebGL2 capture, and a perspective eye (it needs its own ADR).
