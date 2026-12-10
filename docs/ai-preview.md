# Inspecting an NPC decision

Open a scene in Studio, select an entity and choose **Add NPC brain** in the Inspector. Edit the **Behaviour tree** field and apply the change. The reflected field accepts a root node, named nodes, initial blackboard values, sensing parameters and daily shifts. The field starts with an idle action. The Town Day example includes complete [guard](../testdata/brains/guard.brain.json) and [resident](../testdata/brains/resident.brain.json) definitions.

Expand **Town Day preview** and choose the role whose registered movement actions your brain uses. The guard handles patrol, chase and search. The resident handles market, shelter and home. Both handle idle. **Play** advances at 30 fixed ticks per second. **Step** advances one tick. Drag or type the tick to inspect any point in the 3,600-tick day. The panel shows the selected action, decision trace, scores, blackboard, last observations and world position. A field edit or undo rebuilds the preview using the edited definition at the selected tick.

The preview places your definition in the Town Day sample, with its authored navigation, collision geometry, weather and clock. In the standalone sample, the stock guard sees the courier at tick 26 and searches at tick 90. The resident seeks shelter at tick 210. [Running Town Day](../crates/engine/examples/town_day/README.md)

## Inspecting the same ticks over stdio

Start a local MCP session with a project and scene. Read scope includes both preview tools.

```sh
patina-mcp --stdio --project /path/to/project --scene maps/town.scene.json
```

Call `ai_simulate` with the following arguments to sample the built-in resident over a day.

```json
{"role":"resident","ticks":3600,"report":"schedules"}
```

The response includes the sampled position and decision frame, a decimal-string `run_id`, and the captured `scene_revision`. The report compares ticks spent in authored shifts with ticks spent carrying out each action. Rain can interrupt a market shift. Use `"report":"events"` for the first 128 action transitions with ticks, positions and the count omitted. Use `"report":"stuck"` for motion stalls. An episode starts after 30 consecutive ticks with an outstanding movement destination and zero translation. Time spent at the destination or idle clears the counter.

Pass `"entity":"42"` alongside the role to substitute entity 42’s reflected `engine.brain.definition`. Studio and stdio read nested `*.prefab.json` files in the project’s `Prefabs/` directory and apply per-entity overrides. Use `ai_explain` with the returned run ID and any tick in the run.

```json
{"run_id":"1","tick":210}
```

The result preserves the source definition and revision even after newer edits. Each session retains its eight most recent runs. The sample frame’s entity ID identifies the scenario role (guard 1 or resident 2). The separately returned `scene_entity` identifies the authored source. `schema_describe` for `engine.brain` returns the field schema and defaults. To author through the same command as Studio, dry-run a `transaction_apply` with a `component.set` edit on `engine.brain.definition`. A session launched with `--write` can commit, undo and save the edit. [Command and permission details](adr/0012-local-scene-command-transport.md)
