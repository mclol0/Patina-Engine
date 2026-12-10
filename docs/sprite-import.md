# Import a sprite

Open a project in Patina Studio. Drop a native Aseprite file, a PNG sheet, or a set of PNG frame images into the Studio window. **Source import** opens an editable preview. An exported Aseprite PNG with its adjacent JSON uses the existing **Exported PNG + JSON** importer.

**Native Aseprite.** Choose merged output, independent layers or selected layer keys. Set trim, atlas padding and pixels per unit. The drop wizard uses the runtime decoder and atlas packer. Expand **Import JSON** for slice-based pivots, per-frame local or canvas-space positioning and custom pivot coordinates. Animation names, directions, repeat counts, timings and events come from the authored file. See the [native import example](../crates/engine/examples/aseprite_desk/README.md).

**PNG sheets.** Choose **Grid sheet** and set either cell size or column/row counts. Set margins, spacing and the first-cell offset, then **Preview import**. **Picked rectangles** supports named rectangles at arbitrary source coordinates. For individual PNGs, file order determines the default animation.

**Animation clips.** Add a clip, choose its stable ID and display name, then click the source cells in playback order and choose **Append selected frame**. Use **Earlier** and **Later** to reorder a pick or replace its duration. A duration of zero in this control inherits the recipe default. The timeline supports repeated source frames, independent per-pick pivots and event names. The preview plays the cooked frames, timing, direction and repeat count. The JSON editor exposes the whole versioned recipe.

**Save sprite** writes original inputs and import settings together in a new `sprites/<name>/` folder. Native sources already in the project use a `.import.json` sidecar beside the source. A PNG recipe uses `.sprite.json` and references project-relative source PNGs. **Undo import** and **Redo import** operate on the current draft. Save to persist that revision. Undoing initial creation can remove the import’s folder only while its files still match the verified originals. External modifications or added files stop that removal. **Reimport source** previews current project source media with the settings in the wizard. Source moves require updating the corresponding recipe path. Stable PNG frame IDs survive a path change that preserves the source ID.

Select an entity in the scene and use **Assign clip to selected entity** after saving the asset. The scene stores the asset path, sheet key and clip key in `engine.sprite_source`. Undoing the scene transaction removes or restores all three fields together.

## Automate the same operations

Start the local Patina MCP host on your project. A writer can use the following sequence. All revision and entity identifiers travel as decimal strings.

1. Call `sprite_import_schema` with `{"format":"png"}` or `{"format":"native"}` to discover the full settings schema.
2. Call `sprite_import_stage` with `{"name":"pilot","paths":["art/idle.png","art/step.png"]}`. It returns a proposed asset path, settings, source digest, frames and clips. The project is first written by **persist**. To edit an existing asset, call `sprite_import_read` with its logical `source`.
3. Call `sprite_import_edit` with `source`, `expected_revision`, `dry_run:true` and `edit:{"op":"replace","definition":...}`. Other edits are `set_clip` and `remove_clip`. Review the source digest, atlas pixel hashes, frame IDs and durations. Commit the same request with `dry_run:false`. Providing `expected_source_digest` rejects a commit if a source changed since preview.
4. Call `sprite_import_history` with the new revision and `operation:"persist"`. The same tool accepts `undo` and `redo`. A changed sidecar or mismatched verified source prevents a stale save.
5. Call `sprite_reimport` to inspect current media and settings. Use `offset` and `limit` for long frame, clip or layer lists. Call `sprite_bind` with `source`, `sheet`, `clip`, `entity`, the scene’s `expected_revision` and `dry_run`. `scene_save` persists a committed scene binding.

In Rust, native authoring tools can enable `engine_sprite/import-authoring` and use `engine_sprite::project::SpriteDocument`. Both Studio and MCP use this API. The playable engine uses `aseprite-native` or `sprite-import` and the scene source descriptor. [PNG recipe schema](../crates/engine_sprite_import/src/recipe.schema.json) · [Upstream Aseprite fixture provenance](../testdata/aseprite/README.md)
