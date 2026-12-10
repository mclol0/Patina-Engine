# Signal Ferry

Guide up to four launches to the gold buoys. Each crew rings its bell inside the marked channel. When every connected crew has signalled, the route switches to the opposite end of the harbor. The shared camera follows the group.

- Join with Enter on a keyboard or Start on a controller. Leave with Escape or Select.
- Steer with arrow keys, the D-pad or the left stick. Ring with the slot’s displayed confirm binding.
- Press 1–4 to cycle the corresponding seat between full, off and half rumble. Device assignments, action maps and intensity survive a restart.
- The bell runs a Patina Script cue. Hull impacts use a short strong-motor envelope and a completed crossing plays a lower-priority thunder pattern. All three respect each player's intensity.

Run `cargo run -p engine --example signal_ferry --features local-players,script,render`. For the browser use `cargo xtask web-build --example signal_ferry`, then serve the exported directory.

The local-player API lives in `engine::input::players`. Sampled frames contain sorted action names and signed 16-bit stick components in screen coordinates. A recorded sequence can drive a fixed-step game without polling the original devices. A unique disconnected device profile reclaims its saved seat after reconnecting. If several identical devices are ambiguous, a fresh Start press pairs the next waiting slot. The runtime stores profile keys and mappings without persisting platform device indices.

The Chromium acceptance gate drives the platform gamepad API with two simulated pads plus a keyboard, reads each boat's pixels, and records recipient-specific motor requests. Run `node tools/input_verify/ferry.mjs target/web-dist/signal_ferry webgpu` and repeat with `webgl2` using the Browser 2D workflow environment. Final evaluation of the motors, handling and timing requires physical controllers.
