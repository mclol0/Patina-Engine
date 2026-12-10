# Authoring 2D materials

Open **File → 2D materials** in Studio. Select a project asset or enter a project-relative filename ending in `.material.json`. **Open / create** opens a draft. The parent folder must exist. The asset list searches the project root and the nested `Materials/` and `Assets/` directories.

Set the definition’s `shader` field to the path of its WGSL file relative to the project root. The WGSL source is visible below the definition. **Validate** checks the declared bindings, hook signatures, shader syntax and WebGL2 translation. Existing referenced textures must also resolve inside the project. **Apply** records one undoable material change. **Save material** applies pending text and writes the validated definition. If another editor saves first, the external-change check preserves that file.

Select a scene entity, then choose **Assign to selected entity**. Edit **Uniform overrides** in the Inspector to customize named scalar, vec2 or vec4 values for that instance. An omitted value uses the material’s default. Scene assignments and material asset changes have separate undo histories.

## Stdio authoring

`material_list` returns available paths. `material_read` takes a `path` and returns the current definition, JSON schema, referenced WGSL, revision and undo counts. A new filename starts at revision `"0"`. Launch the host with `--write` to commit edits. Read-only sessions can validate a complete replacement with `material_edit`.

```json
{
  "path": "Materials/river.material.json",
  "expected_revision": "0",
  "dry_run": true,
  "edit": {
    "op": "material.replace",
    "definition": {
      "id": "river",
      "shader": "water.wgsl",
      "stage": "post_fog",
      "vertex_hook": true,
      "uniforms": [
        {"name": "shift", "default": 2.0},
        {"name": "phase", "default": 0.0}
      ]
    }
  }
}
```

The example uses the supplied [water shader](../testdata/materials/water.wgsl). Set `dry_run` to `false` to commit. Use `material_undo`, `material_redo` and `material_persist` with the path and current expected revision. A persisted undo of a newly created material removes that file. Redo restores its contents. `history_list` reports the actor and material revision of each committed edit.

For scene bindings, use the ordinary `transaction_apply` tool with `component.set` edits on `engine.material2d.material` and `engine.material2d.overrides`. The host validates the completed binding against the project asset before committing either field. Scene undo restores the previous overrides. The material sample definitions and hook sources are in the [test materials directory](../testdata/materials/).
