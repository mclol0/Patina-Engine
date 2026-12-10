# The Floodgate

Run `cargo run -p engine --features timeline,i18n --example gate_intro`. For the browser, use `cargo xtask web-serve --example gate_intro --release`.

Press **Space** to play the 30-second scene. The ranger approaches the floodgate, a storm rolls over the bridge, and the warden emerges with the key. The bell, stone footsteps and latch are original sounds played through the engine mixer. Browser audio starts after a user gesture.

Click or drag the progress bar to scrub silently. The left and right arrows seek by one second. **S** skips to the end and delivers the required gate and handoff signals. **R** restarts. **L** switches between English and German subtitles, including while paused.

The scene runs its authored timeline at 60 fixed ticks per second. The camera uses the sampled rig pose, the actors follow tween and sprite tracks, and the atmosphere uses the sampled forecast. Authored script cues enter the normal Patina Script runtime. Scrubbing restores a checkpoint and applies the required state cues through the new tick. One-shot sound cues run only during playback.

Gameplay data, the trigger vocabulary, the behavior and the WAV cues are in `testdata/timeline/`. English and German Fluent catalogs live beside this example. `python3 tools/timeline_verify/sounds.py` reproduces the three audio clips.

![The warden at the floodgate during a rainstorm](../../../../docs/screenshots/gate-intro.png)

Run `cargo test -p engine --features timeline,i18n --example gate_intro` for the scrub coordinates, localized captions and script state. The browser suite plays the whole sequence and compares the actual world pixels after a replayed scrub and after a skip. It also measures nonzero RMS in the WebAudio buffers sent to the device. With the web example built and `PATINA_PLAYWRIGHT_ROOT` set to a Playwright package directory, run `node tools/timeline_verify/gate.mjs target/web-dist/gate_intro webgpu` and repeat with `webgl2`.
