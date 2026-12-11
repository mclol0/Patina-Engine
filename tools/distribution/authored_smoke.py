"""Build a first-hour sprite game with the installed tools and verify the published scene and pixels."""
import argparse
import hashlib
import json
import shutil
import subprocess
from pathlib import Path


def author(executable, project, corpus):
    project.parent.mkdir(parents=True, exist_ok=True)

    def run(calls):
        process = subprocess.run([executable, "--batch", "--project", project, "--write"],
                                 input=json.dumps([{"name": op, "arguments": args} for op, args in calls]),
                                 text=True, capture_output=True, cwd=project.parent)
        if process.returncode:
            raise ValueError(process.stderr)
        return json.loads(process.stdout)

    create = dict(project=dict(name="Paper town", tile_size=16), expected_revision="0", dry_run=False)
    creation = run([
        ("project_create", dict(create, dry_run=True)),
        ("project_create", create),
        ("project_history", dict(expected_revision="1", operation="undo")),
        ("project_history", dict(expected_revision="2", operation="redo")),
        ("project_history", dict(expected_revision="3", operation="persist")),
        ("scene_summary", {}),
    ])
    assert creation[0]["dry_run"] and creation[2]["project"] is None
    assert creation[-2]["scene"] == "scenes/main.scene.json"
    saved = json.loads((project / creation[-2]["scene"]).read_text())
    assert saved["next_entity_id"] == 1 and not saved["entities"]
    assert [layer["name"] for layer in saved["tile_layers"]] == ["Ground", "Decor", "Collision"]
    assert not any(layer["chunks"] for layer in saved["tile_layers"])

    shutil.copyfile(corpus / "basic-16x16.png", project / "actor.png")
    shutil.copyfile(corpus / "tilemap.aseprite", project / "town.aseprite")
    (project / "unrelated.txt").write_text("Never published")

    source = "sprites/pilot/pilot.sprite.json"
    sprite = dict(source=source, sheet="merged", clip="default", position=[48, 32],
                  expected_revision="0", dry_run=False)
    tile = dict(source="town.aseprite", frame=0, include_hidden=False, position=[8, 32],
                expected_revision="3", dry_run=False)
    definition = dict(version=1, id="pilot", name="Pilot", sources=[dict(id="picture", path="sprites/pilot/actor.png")],
                      layout=dict(kind="images"))
    receipts = run([
        ("sprite_import_stage", dict(name="pilot", paths=["actor.png"])),
        ("sprite_import_edit", dict(source=source, expected_revision="0", dry_run=False,
                                    edit=dict(op="replace", definition=definition))),
        ("sprite_import_history", dict(source=source, expected_revision="1", operation="persist")),
        ("sprite_place", dict(sprite, dry_run=True)),
        ("sprite_place", sprite),
        ("undo", dict(expected_revision="1")),
        ("redo", dict(expected_revision="2")),
        ("sprite_place_tilemap", tile),
        ("scene_save", dict(expected_revision="4")),
        ("scene_export_web", dict(expected_revision="4")),
    ])
    assert receipts[3]["entity"] == receipts[4]["entity"] == "1"
    assert receipts[7]["entity"] == "2"
    export = receipts[-1]
    assert run([("scene_export_web", dict(expected_revision="0"))])[0] == export
    game = project / export["directory"]
    for path, expected in export["files"].items():
        assert hashlib.sha256((game / path).read_bytes()).hexdigest() == expected
    assert (game / "assets/sprites/pilot/actor.png").read_bytes() == (corpus / "basic-16x16.png").read_bytes()
    assert (game / "assets/town.aseprite").read_bytes() == (corpus / "tilemap.aseprite").read_bytes()
    assert not list(game.rglob("unrelated.txt"))
    assert {(e["id"], tuple(e["components"]["engine.transform"]["xy"]))
            for e in json.loads((game / "assets/scene.json").read_text())["scene"]["entities"].values()} == {
                (1, (48, 32)), (2, (8, 32))}
    # Failed exports keep the edited delivery and the artist's original source intact.
    published = game / "assets/sprites/pilot/actor.png"
    original = published.read_bytes()
    published.write_bytes(b"modified by the artist")
    try:
        run([("scene_export_web", dict(expected_revision="0"))])
    except ValueError as error:
        assert "previous export was modified" in str(error), error
    else:
        raise AssertionError("unexpected overwrite of a modified export")
    assert published.read_bytes() == b"modified by the artist"
    published.write_bytes(original)
    return game


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("new_project", type=Path)
    parser.add_argument("aseprite_corpus", type=Path)
    args = parser.parse_args()
    print(author(args.executable.resolve(), args.new_project.resolve(), args.aseprite_corpus.resolve()))
