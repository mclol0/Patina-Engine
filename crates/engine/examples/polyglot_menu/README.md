# The lending counter

Run `cargo run -p engine --example polyglot_menu --features modern-text,accessibility,i18n`. Click the language button for English, Japanese or Arabic. Enter a name, borrow a book and change the language while the librarian is speaking. The second button switches all text between 100% and 200%.

The library sign is an MSDF World2d entity. The controls and dialogue use a raster glyph atlas in the ordinary retained UI. Both share one bounded font cache. The menu resolves Fluent string keys before shaping. In Arabic it mirrors the positions of the controls and sign while preserving logical reading order. The text field accepts native and browser composition. The dialogue uses the committed name.

![The lending counter with Arabic text at 200 percent on Vulkan](../../../../docs/screenshots/lending-counter.png)

The sample embeds three regular-weight OFL subsets. See the [font sources and licenses](../../../../testdata/fonts/modern/README.md). Games provide the faces their own languages require.

## Verification

- `cargo test -p engine --example polyglot_menu --features modern-text,accessibility,i18n` compares shaped glyph IDs, fallback faces, UTF-8 clusters, positions and advances at both sizes against native HarfBuzz. Run `python3 tools/text_verify/reference.py --check` to regenerate and compare the independent reference.
- `cargo test -p engine_ui --features modern-text,i18n,accessibility --lib` exercises retained measurement, mirrored placement, coherent preedit/committed values and cleanup.
- `cargo xtask web-build --example polyglot_menu` exports the sample. With Playwright installed, run `node tools/text_verify/polyglot.mjs target/web-dist/polyglot_menu webgpu` and repeat with `webgl2`. Both tests measure presented glyph bounds and send Japanese composition through Chromium’s text-input API.
- On Linux, build the example, then run `dbus-run-session -- xvfb-run -a -s '-screen 0 1120x800x24' /usr/bin/python3 tools/text_verify/desktop.py target/debug/examples/polyglot_menu target/text-evidence`. It drives AccessKit over AT-SPI, enters an accented name with the XCompose key sequence, checks the localized loan and captures the six native frames. The script uses Python D-Bus, XTest, setxkbmap and ffmpeg.
- `python3 tools/text_verify/size.py` builds the same game source twice using the workspace dependency lockfile, wasm-bindgen, Node and the release WebAssembly profile. With bitmap text, the bound wasm was 1,066,654 bytes Brotli. With the three fonts, shaping, raster and MSDF paths it was 1,575,043 bytes, an increase of 508,389 bytes. Both builds include localization and accessible input.
