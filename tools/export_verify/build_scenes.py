#!/usr/bin/env python3
"""Build the starter-art export proofs through MCP, the same commands an agent uses.

Usage: build_scenes.py <patina-mcp> <work dir> <painted|starter|meadowbrook> <web|linux>
Prints the export directory (relative to <work dir>/<scene>) on stdout.

painted: 10 x 6 meadow with a dirt path on row 3, tall grass on Decor (2..4, 1) and a Collision
         wall down column 9 (tools/export_verify/painted.mjs).
starter: 26 x 16 meadow from (-2, -2) with a dirt path on row 6, a Collision wall down column 8,
         a player spawn at (64, 96), an oak at (64, 224), a villager and the guide
         (tools/export_verify/starter.mjs).
meadowbrook: the bundled template, exported unchanged (tools/export_verify/meadowbrook.mjs).
"""
import json
import os
import shutil
import subprocess
import sys

mcp, work, kind, target = sys.argv[1:5]
root = os.path.join(work, kind)
if kind == "meadowbrook":
    template = os.path.join(os.path.dirname(__file__), "../distribution/templates/Meadowbrook")
    shutil.copytree(template, root)
    calls = [{"name": "scene_export", "arguments": {"target": target, "expected_revision": "0"}}]
    run = subprocess.run([mcp, "--batch", "--project", root, "--scene",
                          "scenes/meadowbrook.scene.json", "--write"],
                         input=json.dumps(calls), text=True, capture_output=True, check=False)
    if run.returncode != 0:
        sys.exit(run.stderr)
    print(os.path.join(root, json.loads(run.stdout)[-1]["directory"]))
    sys.exit(0)
os.makedirs(root, exist_ok=True)
layers = [
    {"name": "Ground", "elevation": 0.0, "chunks": {}},
    {"name": "Decor", "elevation": 0.0, "chunks": {}},
    {"name": "Collision", "elevation": 0.0, "kind": "int_grid", "chunks": {}},
]
doc = {"schema_version": 1, "name": kind.title(), "tile_size": 32, "next_entity_id": 1,
       "tile_layers": layers, "entities": {}}
with open(os.path.join(root, "scene.scene.json"), "w") as f:
    json.dump(doc, f)

def paint(layer, x, y, tile):
    return {"op": "tile.paint", "layer": layer, "cell": [x, y], "tile": tile}

def spawn(x, y, name, prefab):
    return {"op": "entity.spawn", "position": [x, y], "name": name, "prefab": prefab}

edits = []
if kind == "painted":
    edits += [paint("Ground", x, y, 3 if y == 3 else 1) for y in range(6) for x in range(10)]
    edits += [paint("Collision", 9, y, 8) for y in range(6)]
    edits += [paint("Decor", x, 1, 2) for x in range(2, 5)]
else:
    edits += [paint("Ground", x, y, 3 if y == 6 else 1) for y in range(-2, 14) for x in range(-2, 24)]
    edits += [paint("Collision", 8, y, 8) for y in range(-2, 14)]
    edits += [spawn(64.0, 96.0, "Hero", "player.spawn"), spawn(64.0, 224.0, "Oak", "prop.oak_tree"),
              spawn(320.0, 288.0, "Bram", "npc.villager"), spawn(160.0, 32.0, "Rowan", "npc.ranger")]

calls = []
for i in range(0, len(edits), 256):  # a transaction holds at most 256 edits
    calls.append({"name": "transaction_apply", "arguments": {
        "expected_revision": str(len(calls)), "label": f"Build {kind}", "dry_run": False,
        "edits": edits[i:i + 256]}})
revision = str(len(calls))
calls.append({"name": "scene_save", "arguments": {"expected_revision": revision}})
calls.append({"name": "scene_export", "arguments": {"target": target, "expected_revision": revision}})
run = subprocess.run([mcp, "--batch", "--project", root, "--scene", "scene.scene.json", "--write"],
                     input=json.dumps(calls), text=True, capture_output=True, check=False)
if run.returncode != 0:
    sys.exit(run.stderr)
out = json.loads(run.stdout)[-1]
print(os.path.join(root, out["directory"]))
