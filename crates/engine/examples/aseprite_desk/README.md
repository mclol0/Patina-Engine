# Animation desk

Run `cargo run -p engine --features aseprite-native --example aseprite_desk`. For the browser, use `cargo xtask web-serve --example aseprite_desk`. The web export includes the original MIT-licensed documents, one linked-tileset derivative and their license.

Press **1** for a four-frame document with groups and tags. **T** changes the source tag and **Space** plays or pauses it. Press **2** to open the indexed drawing. **P** changes its palette and restores the source palette on a second press. Press **3** to inspect a four-cell tile layer drawn by the chunked tilemap renderer. The desktop game watches the source files under `testdata/aseprite`. Set `PATINA_ASEPRITE_ROOT` to an editable copy to try live edits. The browser fetches the native files directly.

![An indexed source drawing opened on the animation desk](../../../../docs/screenshots/aseprite-desk.png)

## Loading native sprites in a game

Enable `engine/aseprite-native` and install `AssetPlugin` and `SpriteAnimationPlugin`. Use `NativeSpriteLibrary::load` to request the source, then use `animation(&source, "merged")` to obtain a regular `Handle<AnimationSet>`. For memory-backed sources use `NativeSource::from_bytes`, insert it into the asset server, and call `library.track(handle)`. The same cooker serves both paths. Drop library ownership with `release` when leaving an area. Scene references with `source`, `sheet` and `clip` bind automatically. Scene-owned sources are eligible for release when the last binding disappears.

Keep native import options beside the document as `hero.aseprite.import.json`. The default merged mode omits hidden and reference layers. Use `"layers":"individual"` for visible leaf layers, or `"layers":{"selected":["…"]}` with identifiers from `engine_aseprite::import::layer_identities`. Layer UUIDs persist across renames. Files without UUIDs use escaped group paths and distinguish duplicate names by occurrence. Opt in to hidden layers with `include_hidden`. All tags preserve direction and finite repeat counts. An untagged source provides the `default` clip.

Trimming keeps pivots in the original untrimmed canvas. Configure a named pivot slice, a nine-position alignment or explicit pixels, canvas/local pivot coordinates, padding and pixels per unit. Use `NativeSource::slice` to inspect the current signed bounds, pivot and nine-patch center. The source document also exposes typed user data, cel links and original indexed bytes. `set_palette` regenerates the pages with the same cel and layer blending.

Reimports retain the handles of matching sheet keys and pages. A running player restarts its requested clip when its animation set changes. Invalid source or settings edits preserve the last published graphics and surface diagnostics through `NativeSpriteLibrary::error`. The default library allows up to 128 MiB of published RGBA pages; each import has a 64 MiB page budget. Set the device texture edge and total page budget with `NativeSpriteLibrary::new`. Frames can occupy separate pages. A trimmed frame bigger than the selected target limit reports its required dimensions.

The imported pixels retain their authored channel values. ICC/gamma metadata remains in the source document for inspection. Color-managed display conversion requires application support. Native sources, reference PNGs and provenance are under [testdata/aseprite](../../../../testdata/aseprite/README.md).

## Native tilemaps and tile palettes

Use `engine::tilemap::aseprite::import(&document, frame, include_hidden, max_texture_edge)` with a decoded native document. The result exposes per-layer cell grids, stable layer IDs, offsets and authored tile IDs. Call `into_tilemap(config, &mut assets)` to get the regular chunked `Tilemap` component. For a standalone palette, `import_tilesets` also includes sets that have no cells placed in this frame. Both operations use the selected frame’s indexed palette and accept the target device’s texture edge limit.

With the facade’s `scene`, `tilemap` and `aseprite-native` features, install `TilemapPlugin` and add the `engine.aseprite_tilemap` component to an entity. Its fields are the project-relative `source`, zero-based `frame` and `include_hidden`. Multiple entities selecting the same source, frame and visibility share their atlas handles. Desktop file edits rebuild the map. The last valid map stays visible on a failed edit, and `TileImportState::error` reports the cause. Removing the reference releases its map. `TileImportLimits` sets the scene import texture edge.

Tile mode handles different square cell sizes per layer, linked cels, X/Y flips, diagonal transforms, offsets, sparse cells, layer/cel opacity, RGBA, grayscale and indexed pixels. Cells outside the source canvas remain available for map editing. Rectangular cells, non-normal blend modes and translucent isolated groups report a diagnostic. Merged sprite mode preserves their composited appearance. Each tile import allows up to one million cells and 64 MiB of atlases.

To supply external tile pixels from enrolled project assets, call `engine_aseprite::import::resolve_external_tilesets(&mut document, &allowed)` before cooking. The map keys are paths relative to the referring document; values are the corresponding native file bytes. Resolution requires embedded pixels in each target and checks pixel format, tile count and tile dimensions. It bounds source files and copied pixels to 64 MiB each, with up to 64 distinct input files. For scene loads, enroll the logical paths of the dependencies in `AssetManifest.files`. The runtime loads approved relative .ase and .aseprite files a level deep, rebuilds after any dependency changes, and rejects unenrolled paths. The desk’s third view uses this path.

## Verification

`cargo test -p engine_sprite --features aseprite-native,scene` checks page reconstruction against the source exports, tag timing, palette replacement, hidden layers, pivots, native live reload and the reflected scene binding. Run `cargo test -p engine_tilemap --features aseprite-native,scene` for native tilemap goldens, linked and flipped tiles, palette extraction, scene binding and atlas reload.

After building the native example, `xvfb-run -a -s '-screen 0 760x440x24' python3 tools/aseprite_verify/desktop.py target/debug/examples/aseprite_desk` checks real presented pixels while replacing a source on disk, applying invalid settings and restoring the original.

After building the web example, run `node tools/aseprite_verify/desk.mjs target/web-dist/aseprite_desk webgpu` and repeat with `webgl2`. Both tests verify actual HTTP source requests, tag playback, indexed palette restoration, independently drawn tile cells and presented frame pixels against the independent source exports.
