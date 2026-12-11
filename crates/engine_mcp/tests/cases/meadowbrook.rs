//! The Meadowbrook starter template, driven by an agent over MCP alone.
use super::{Client, command};
use serde_json::{Value, json};
use std::{fs, path::Path};

/// A fresh copy of the template that ships in every download.
pub(crate) fn meadowbrook_copy() -> tempfile::TempDir {
    let template = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/distribution/templates/Meadowbrook");
    let temp = tempfile::tempdir().unwrap();
    let mut stack = vec![template.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let to = temp.path().join(path.strip_prefix(&template).unwrap());
            if path.is_dir() {
                fs::create_dir_all(&to).unwrap();
                stack.push(path);
            } else {
                fs::create_dir_all(to.parent().unwrap()).unwrap();
                fs::copy(&path, &to).unwrap();
            }
        }
    }
    temp
}

pub(crate) fn open(project: &Path, write: bool) -> Client {
    Client::launch(command(project, "scenes/meadowbrook.scene.json", write))
}

#[test]
fn agents_can_inspect_and_edit_meadowbrooks_starter_components() {
    let project = meadowbrook_copy();
    let mut c = open(project.path(), true);
    for component in [
        "sample.npc",
        "sample.prop",
        "sample.player_spawn",
        "patina.behavior",
    ] {
        let schema = c.call("schema_describe", json!({ "component": component }), true);
        assert_eq!(schema["component"], component);
        assert!(!schema["fields"].as_array().unwrap().is_empty(), "{schema}");
    }
    let hits = c.call("docs_search", json!({ "query": "patrol" }), true);
    assert!(hits.to_string().contains("sample.npc"), "{hits}");
    // Rename the guide on its prefab instance, as Studio's Inspector does.
    let edit = |dry_run: bool, value: &str| {
        json!({
            "expected_revision": "0",
            "label": "Rename the guide",
            "dry_run": dry_run,
            "edits": [{
                "op": "component.set",
                "entity": "2",
                "component": "sample.npc",
                "field": "display_name",
                "value": value,
            }],
        })
    };
    c.call("transaction_apply", edit(true, "Rowan the Guide"), true);
    let applied = c.call("transaction_apply", edit(false, "Rowan the Guide"), true);
    assert_eq!(applied["revision"], "1", "{applied}");
    let got = c.call("entity_get", json!({ "entity": "2" }), true);
    assert_eq!(
        got["components"]["sample.npc"]["display_name"],
        "Rowan the Guide"
    );
    c.call("undo", json!({ "expected_revision": "1" }), true);
    let got: Value = c.call("entity_get", json!({ "entity": "2" }), true);
    assert!(got["components"].get("sample.npc").is_none(), "{got}");
}

/// Synthetic web player files, enough for export to package.
pub(crate) fn stub_web_player(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    for name in [
        "index.html",
        "authored_scene.js",
        "icon-192.png",
        "icon-512.png",
        "manifest.webmanifest",
    ] {
        fs::write(dir.join(name), name).unwrap();
    }
    fs::write(dir.join("authored_scene_bg.wasm"), b"\0asm\x01\0\0\0demo").unwrap();
}

#[test]
fn painted_starter_tiles_export_with_the_starter_art() {
    let project = tempfile::tempdir().unwrap();
    let templates = tempfile::tempdir().unwrap();
    stub_web_player(templates.path());
    engine_scene::SceneDocument::new_template("Paint", 32)
        .save_to_path(&project.path().join("paint.scene.json"))
        .unwrap();
    let mut cmd = command(project.path(), "paint.scene.json", true);
    cmd.env("PATINA_WEB_PLAYER", templates.path());
    let mut c = Client::launch(cmd);
    let mut edits = Vec::new();
    for y in 0..4 {
        for x in 0..6 {
            let tile = if y == 2 { 3 } else { 1 };
            edits.push(json!({"op":"tile.paint","layer":"Ground","cell":[x,y],"tile":tile}));
        }
        edits.push(json!({"op":"tile.paint","layer":"Collision","cell":[5,y],"tile":8}));
    }
    edits.push(
        json!({"op":"entity.spawn","position":[32.0,32.0],"name":"Hero","prefab":"player.spawn"}),
    );
    edits.push(
        json!({"op":"entity.spawn","position":[96.0,32.0],"name":"Rowan","prefab":"npc.ranger"}),
    );
    let painted = c.call(
        "transaction_apply",
        json!({"expected_revision":"0","label":"Paint a field","dry_run":false,"edits":edits}),
        true,
    );
    assert_eq!(painted["revision"], "1");
    let out = c.call(
        "scene_export",
        json!({"target":"web","expected_revision":"1"}),
        true,
    );
    let dir = project.path().join(out["directory"].as_str().unwrap());
    let atlas = fs::read(dir.join("assets/patina/starter_atlas.png")).unwrap();
    assert_eq!(
        atlas,
        engine_scene::starter_art::atlas_png().unwrap(),
        "the starter art Studio draws"
    );
    let scene: Value =
        serde_json::from_slice(&fs::read(dir.join("assets/scene.json")).unwrap()).unwrap();
    assert_eq!(
        scene["manifest"]["files"]["patina/starter_atlas.png"],
        "patina/starter_atlas.png"
    );
    // Starter actors export flattened, with the components the player draws them from.
    let entities = scene["scene"]["entities"].as_object().unwrap();
    let with = |component: &str| {
        entities
            .values()
            .filter(|e| e["components"].get(component).is_some())
            .count()
    };
    assert_eq!(with("sample.player_spawn"), 1);
    assert_eq!(with("sample.npc"), 1);
    assert!(
        entities
            .values()
            .any(|e| e["components"]["sample.npc"]["look"] == "guide")
    );
    assert!(
        entities
            .values()
            .all(|e| e.get("prefab").is_none_or(Value::is_null))
    );
    let layers = scene["scene"]["tile_layers"].as_array().unwrap();
    assert!(
        layers
            .iter()
            .any(|l| l["name"] == "Collision" && !l["chunks"].as_object().unwrap().is_empty())
    );

    // A layer painted from its own tileset image is refused with a way forward.
    drop(c);
    let mut doc = engine_scene::SceneDocument::new_template("Own tiles", 32);
    let ground = doc.layer_mut("Ground").unwrap();
    ground.tileset_rel_path = Some("tiles/own.png".into());
    ground.set_tile(glam::IVec2::ZERO, 1);
    doc.save_to_path(&project.path().join("own.scene.json"))
        .unwrap();
    let mut cmd = command(project.path(), "own.scene.json", true);
    cmd.env("PATINA_WEB_PLAYER", templates.path());
    let mut c = Client::launch(cmd);
    let refused = c.call(
        "scene_export",
        json!({"target":"web","expected_revision":"0"}),
        false,
    );
    assert!(
        refused.to_string().contains("own tileset image"),
        "{refused}"
    );
}

#[test]
fn meadowbrook_exports_with_its_guide_script_and_a_broken_script_is_refused() {
    let project = meadowbrook_copy();
    let templates = tempfile::tempdir().unwrap();
    stub_web_player(templates.path());
    let mut cmd = command(project.path(), "scenes/meadowbrook.scene.json", true);
    cmd.env("PATINA_WEB_PLAYER", templates.path());
    let mut c = Client::launch(cmd);
    let out = c.call(
        "scene_export",
        json!({"target":"web","expected_revision":"0"}),
        true,
    );
    let dir = project.path().join(out["directory"].as_str().unwrap());
    let scene: Value =
        serde_json::from_slice(&fs::read(dir.join("assets/scene.json")).unwrap()).unwrap();
    let guide = fs::read_to_string(project.path().join("behaviors/guide.pscript")).unwrap();
    assert_eq!(scene["scripts"]["behaviors/guide.pscript"], guide);
    let entities = scene["scene"]["entities"].as_object().unwrap();
    assert_eq!(
        entities["2"]["components"]["patina.behavior"]["asset"],
        "behaviors/guide.pscript"
    );
    assert!(dir.join("assets/patina/starter_atlas.png").is_file());
    drop(c);

    // A script that does not compile stops the export and says where.
    fs::write(
        project.path().join("behaviors/guide.pscript"),
        guide.replace("say \"Welcome", "sayy \"Welcome"),
    )
    .unwrap();
    let mut cmd = command(project.path(), "scenes/meadowbrook.scene.json", true);
    cmd.env("PATINA_WEB_PLAYER", templates.path());
    let mut c = Client::launch(cmd);
    let refused = c.call(
        "scene_export",
        json!({"target":"web","expected_revision":"0"}),
        false,
    );
    assert!(
        refused
            .to_string()
            .contains("behaviors/guide.pscript line 7"),
        "{refused}"
    );
}
