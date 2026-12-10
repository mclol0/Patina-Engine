# Animation desk

Run `cargo run -p engine --features aseprite-native --example aseprite_desk`. For the browser, use `cargo xtask web-serve --example aseprite_desk`. The web export includes the two original MIT-licensed documents and their license.

Press **1** for a four-frame document with groups and tags. **T** changes the source tag and **Space** plays or pauses it. Press **2** to open the indexed drawing. **P** changes its palette and restores the source palette on a second press. The desktop game watches both files under `testdata/aseprite`. Set `PATINA_ASEPRITE_ROOT` to an editable copy to try live edits. The browser fetches the native files directly.

![An indexed source drawing opened on the animation desk](../../../../docs/screenshots/aseprite-desk.png)

## Loading native sprites in a game

Enable `engine/aseprite-native` and install `AssetPlugin` and `SpriteAnimationPlugin`. Use `NativeSpriteLibrary::load` to request the source, then use `animation(&source, "merged")` to obtain a regular `Handle<AnimationSet>`. For memory-backed sources use `NativeSource::from_bytes`, insert it into the asset server, and call `library.track(handle)`. The same cooker serves both paths. Drop library ownership with `release` when leaving an area. Scene references with `source`, `sheet` and `clip` bind automatically. Scene-owned sources are eligible for release when the last binding disappears.

Keep native import options beside the document as `hero.aseprite.import.json`. The default merged mode omits hidden and reference layers. Use `"layers":"individual"` for visible leaf layers, or `"layers":{"selected":["…"]}` with identifiers from `engine_aseprite::import::layer_identities`. Layer UUIDs persist across renames. Files without UUIDs use escaped group paths and distinguish duplicate names by occurrence. Opt in to hidden layers with `include_hidden`. All tags preserve direction and finite repeat counts. An untagged source provides the `default` clip.

Trimming keeps pivots in the original untrimmed canvas. Configure a named pivot slice, a nine-position alignment or explicit pixels, canvas/local pivot coordinates, padding and pixels per unit. Use `NativeSource::slice` to inspect the current signed bounds, pivot and nine-patch center. The source document also exposes typed user data, cel links and original indexed bytes. `set_palette` regenerates the pages with the same cel and layer blending.

Reimports retain the handles of matching sheet keys and pages. A running player restarts its requested clip when its animation set changes. Invalid source or settings edits preserve the last published graphics and surface diagnostics through `NativeSpriteLibrary::error`. The default library allows up to 128 MiB of published RGBA pages; each import has a 64 MiB page budget. Set the device texture edge and total page budget with `NativeSpriteLibrary::new`. Frames can occupy separate pages. A trimmed frame bigger than the selected target limit reports its required dimensions.

The imported pixels retain their authored channel values. ICC/gamma metadata remains in the source document for inspection. Color-managed display conversion requires application support. Native sources, reference PNGs and provenance are under [testdata/aseprite](../../../../testdata/aseprite/README.md).

## Verification

`cargo test -p engine_sprite --features aseprite-native,scene` checks page reconstruction against the source exports, tag timing, palette replacement, hidden layers, pivots, native live reload and the reflected scene binding.

After building the native example, `xvfb-run -a -s '-screen 0 760x440x24' python3 tools/aseprite_verify/desktop.py target/debug/examples/aseprite_desk` checks real presented pixels while replacing a source on disk, applying invalid settings and restoring the original.

After building the web example, run `node tools/aseprite_verify/desk.mjs target/web-dist/aseprite_desk webgpu` and repeat with `webgl2`. Both tests verify actual HTTP source requests, tag playback, indexed palette restoration and presented frame pixels against the independent source exports.
