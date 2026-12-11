"""Build a first-hour sprite game with the installed tools and verify the published scene and pixels."""
import argparse
import hashlib
import json
import platform
import shutil
import subprocess
from pathlib import Path

HOST_DESKTOP_TARGETS = {
    "Linux": "linux",
    "Windows": "windows",
    "Darwin": "macos",
}


def _run_batch(executable, project, calls):
    process = subprocess.run([executable, "--batch", "--project", project, "--write"],
                             input=json.dumps([{"name": op, "arguments": args} for op, args in calls]),
                             text=True, capture_output=True, cwd=project.parent)
    if process.returncode:
        raise ValueError(process.stderr)
    return json.loads(process.stdout)


def author(executable, project, corpus):
    project.parent.mkdir(parents=True, exist_ok=True)

    def run(calls):
        return _run_batch(executable, project, calls)

    create = dict(project=dict(name="Paper town", tile_size=16), expected_revision="0", dry_run=False)
    creation = run([
        ("project_create", dict(create, dry_run=True)),
        ("project_create", create),
        ("project_history", dict(expected_revision="1", operation="undo")),
        ("project_history", dict(expected_revision="2", operation="redo")),
        ("project_history", dict(expected_revision="3", operation="persist")),
        ("scene_summary", {}),
        ("scene_export_targets", {}),
    ])
    assert creation[0]["dry_run"] and creation[2]["project"] is None
    assert creation[-3]["scene"] == "scenes/main.scene.json"
    saved = json.loads((project / creation[-3]["scene"]).read_text())
    assert saved["next_entity_id"] == 1 and not saved["entities"]
    assert [layer["name"] for layer in saved["tile_layers"]] == ["Ground", "Decor", "Collision"]
    assert not any(layer["chunks"] for layer in saved["tile_layers"])

    host_desktop = HOST_DESKTOP_TARGETS.get(platform.system())
    targets = {entry["target"]: entry for entry in creation[-1]["targets"]}
    assert set(targets) == {"web", "windows", "macos", "linux"}
    assert targets["web"]["available"] and targets["web"]["reason"] is None
    for name, entry in targets.items():
        if name == "web" or name == host_desktop:
            assert entry["available"] and entry["reason"] is None
        else:
            assert not entry["available"] and entry["reason"].startswith("Build this target on ")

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
        ("sprite_import_edit", dict(source=source, expected_revision="1", dry_run=False,
                                    edit=dict(op="set_hitboxes", scope="frame", key="picture",
                                              rectangles=[dict(id=1, rect=[2, 2, 12, 12], sensor=False)]))),
        ("sprite_import_history", dict(source=source, expected_revision="2", operation="persist")),
        ("sprite_place", dict(sprite, dry_run=True)),
        ("sprite_place", sprite),
        ("undo", dict(expected_revision="1")),
        ("redo", dict(expected_revision="2")),
        ("sprite_place_tilemap", tile),
        ("transaction_apply", dict(
            expected_revision="4",
            label="Attach authored GPU particle emitter",
            dry_run=False,
            edits=[
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="offset", value=[40.0, 0.0]),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="position_spread", value=[0.0, 0.0]),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="height_velocity", value=0.0),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="velocity_spread", value=[0.0, 0.0]),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="height_velocity_spread", value=0.0),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="height_acceleration", value=0.0),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="wind_response", value=0.0),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="interval_ticks", value=1),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="per_interval", value=1),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="initial_burst", value=1),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="lifetime_min_ticks", value=60),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="lifetime_max_ticks", value=60),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="size_start", value=[8.0, 8.0]),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="size_mid", value=[8.0, 8.0]),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="size_end", value=[8.0, 8.0]),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="color_start", value=[1.0, 0.0, 1.0, 1.0]),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="color_mid", value=[1.0, 0.0, 1.0, 1.0]),
                dict(op="component.set", entity="1", component="engine.particle_emitter_2d", field="color_end", value=[1.0, 0.0, 1.0, 1.0]),
            ],
        )),
        ("scene_save", dict(expected_revision="5")),
        ("scene_export", dict(expected_revision="5", target="web")),
    ])
    assert receipts[4]["entity"] == receipts[5]["entity"] == "1"
    assert receipts[8]["entity"] == "2"
    export = receipts[-1]
    assert export["target"] == "web"
    assert run([("scene_export_web", dict(expected_revision="0"))])[0] == export

    # Non-host desktop targets must fail with an explicit host-OS reason.
    for other, entry in targets.items():
        if not entry["available"]:
            try:
                run([("scene_export", dict(expected_revision="0", target=other))])
            except ValueError as error:
                assert entry["reason"] in str(error), error
            else:
                raise AssertionError(f"unexpected success exporting {other} on {platform.system()}")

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
        run([("scene_export", dict(expected_revision="0", target="web"))])
    except ValueError as error:
        assert "previous export was modified" in str(error), error
    else:
        raise AssertionError("unexpected overwrite of a modified export")
    assert published.read_bytes() == b"modified by the artist"
    published.write_bytes(original)
    return game


def verify_desktop_export(executable, project):
    target = HOST_DESKTOP_TARGETS[platform.system()]
    export = _run_batch(executable, project, [("scene_export", dict(expected_revision="0", target=target))])[0]
    assert export["target"] == target
    assert _run_batch(executable, project, [("scene_export", dict(expected_revision="0", target=target))])[0] == export
    desktop = project / export["directory"]
    for path, expected in export["files"].items():
        assert hashlib.sha256((desktop / path).read_bytes()).hexdigest() == expected
    assert not list(desktop.rglob("unrelated.txt"))
    if target == "macos":
        entry = project / export["entry"]
        assert entry.is_dir() and entry.name.endswith(".app")
        binaries = [desktop / p for p in export["files"] if "/Contents/MacOS/" in p]
        assert len(binaries) == 1
        assert any(p.endswith("/Contents/Info.plist") for p in export["files"])
        binary = binaries[0]
        assets = entry / "Contents" / "Resources" / "assets"
    else:
        binary = project / export["entry"]
        assert binary.is_file()
        assets = desktop / "assets"
    assert (assets / "scene.json").is_file()
    assert (assets / "sprites/pilot/actor.png").is_file()
    assert (assets / "town.aseprite").is_file()

    published = assets / "sprites/pilot/actor.png"
    original = published.read_bytes()
    published.write_bytes(b"modified desktop export")
    try:
        _run_batch(executable, project, [("scene_export", dict(expected_revision="0", target=target))])
    except ValueError as error:
        assert "previous export was modified" in str(error), error
    else:
        raise AssertionError("unexpected overwrite of a modified desktop export")
    assert published.read_bytes() == b"modified desktop export"
    published.write_bytes(original)
    return desktop, binary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("new_project", type=Path)
    parser.add_argument("aseprite_corpus", type=Path)
    parser.add_argument("--verify-desktop", action="store_true")
    args = parser.parse_args()
    web = author(args.executable.resolve(), args.new_project.resolve(), args.aseprite_corpus.resolve())
    if args.verify_desktop:
        verify_desktop_export(args.executable.resolve(), args.new_project.resolve())
    print(web)
