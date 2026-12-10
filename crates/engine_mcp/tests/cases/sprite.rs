use super::*;
use engine_sprite::project::{Edit, SpriteDocument};
const NATIVE: &[u8] =
    include_bytes!("../../../engine_aseprite/tests/fixtures/current/indexed-opacity.ase");
const PNG: &[u8] =
    include_bytes!("../../../engine_aseprite/tests/fixtures/current/indexed-opacity-rgba.png");
fn project() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    initial()
        .save_to_path(&root.path().join("map.scene.json"))
        .unwrap();
    fs::write(root.path().join("bell.ase"), NATIVE).unwrap();
    fs::write(root.path().join("idle.png"), PNG).unwrap();
    fs::write(root.path().join("step.png"), PNG).unwrap();
    root
}
#[test]
fn imported_bytes_clip_selection_reimport_scene_binding_and_undo_work_across_clients() {
    let root = project();
    let mut client = Client::new(root.path(), true);
    let stage = client.call(
        "sprite_import_stage",
        json!({"name":"sailor","paths":["idle.png","step.png"]}),
        true,
    );
    let source = stage["source"].as_str().unwrap();
    let mut def = stage["definition"].clone();
    def["clips"] = json!([{"id":"walk","name":"Walk east","frames":[{"frame":"image_1","duration_ms":250},{"frame":"image_0","duration_ms":50},{"frame":"image_1"}]}]);
    let edit = |preview| json!({"source":source,"expected_revision":"0","dry_run":preview,"edit":{"op":"replace","definition":def}});
    let before = client.call("sprite_import_edit", edit(true), true);
    assert!(!root.path().join(source).exists());
    assert_eq!(before["preview"]["frames"][0]["duration_ms"], 250);
    let mut studio = SpriteDocument::stage_project_files(
        root.path(),
        "sailor",
        &["idle.png".into(), "step.png".into()],
    )
    .unwrap();
    let shared = studio
        .edit(
            0,
            Edit::Replace {
                definition: def.clone(),
            },
            true,
            None,
        )
        .unwrap();
    assert_eq!(before["preview"], shared.report(0, 64));
    let result = client.call("sprite_import_edit", edit(false), true);
    assert_eq!(result["revision"], "1");
    let history =
        |rev: &str, op: &str| json!({"source":source,"expected_revision":rev,"operation":op});
    client.call("sprite_import_history", history("1", "persist"), true);
    assert_eq!(
        fs::read(root.path().join("sprites/sailor/step.png")).unwrap(),
        PNG
    );
    let mut second = Client::new(root.path(), false);
    let reimport = |c: &mut Client| {
        c.call(
            "sprite_reimport",
            json!({"source":source,"offset":1,"limit":1}),
            true,
        )
    };
    let reopened = reimport(&mut second);
    assert_eq!(reopened["preview"]["frames"][0]["id"], "image_0");
    assert_eq!(reopened["preview"]["frame_count"], 3);
    let entity = initial().entities.keys().next().unwrap().0.to_string();
    let bind = |clip: &str, dry_run: bool| json!({"source":source,"sheet":"merged","clip":clip,"entity":entity,"expected_revision":"0","dry_run":dry_run});
    assert_eq!(
        second.call("sprite_bind", bind("walk", false), false)["code"],
        "permission_denied"
    );
    assert_eq!(
        client.call("sprite_bind", bind("unknown", true), false)["code"],
        "sprite_import_error"
    );
    client.call("sprite_bind", bind("walk", true), true);
    client.call("sprite_bind", bind("walk", false), true);
    client.call("undo", revision(1), true);
    client.call("sprite_import_history", history("1", "undo"), true);
    client.call("sprite_import_history", history("2", "persist"), true);
    assert!(!root.path().join("sprites/sailor").exists());
    client.call("sprite_import_history", history("2", "redo"), true);
    client.call("sprite_import_history", history("3", "persist"), true);
    assert_eq!(reimport(&mut second)["preview"], reopened["preview"]);
    fs::write(root.path().join("sprites/sailor/notes.txt"), "artist note").unwrap();
    client.call("sprite_import_history", history("3", "undo"), true);
    client.call("sprite_import_history", history("4", "persist"), false);
    assert!(root.path().join(source).is_file());
}
#[test]
fn native_import_preserves_authored_bytes_and_rejects_stale_sources_or_settings() {
    let root = project();
    let mut c = Client::new(root.path(), true);
    let base = c.call("sprite_reimport", json!({"source":"bell.ase"}), true);
    assert_eq!(base["preview"]["layer_count"], 2);
    let mut settings = base["definition"].clone();
    settings["layers"] = json!("individual");
    settings["padding"] = json!(0);
    let edit = |hash: Value, dry_run| json!({"source":"bell.ase","expected_revision":"0","dry_run":dry_run,"expected_source_digest":hash,"edit":{"op":"replace","definition":settings}});
    assert_eq!(
        c.call("sprite_import_edit", edit(json!("wrong"), true), false)["code"],
        "sprite_import_error"
    );
    let valid = c.call(
        "sprite_import_edit",
        edit(base["preview"]["source_digest"].clone(), false),
        true,
    );
    assert_eq!(valid["preview"]["clip_count"], 2);
    let save = json!({"source":"bell.ase","operation":"persist","expected_revision":"1"});
    fs::write(root.path().join("bell.ase.import.json"), "{}").unwrap();
    assert_eq!(
        c.call("sprite_import_history", save.clone(), false)["code"],
        "sprite_import_error"
    );
    fs::remove_file(root.path().join("bell.ase.import.json")).unwrap();
    c.call("sprite_import_history", save, true);
    assert_eq!(fs::read(root.path().join("bell.ase")).unwrap(), NATIVE);
    assert_eq!(
        c.call("sprite_import_read", json!({"source":"../bell.ase"}), false)["code"],
        "sprite_import_error"
    );
    assert_eq!(
        c.call("sprite_import_schema", json!({"format":"native"}), true)["properties"]["padding"]["maximum"],
        64
    );
}
#[test]
fn named_upstream_aseprite_export_has_same_pixels_in_stdio_and_runtime() {
    let root = project();
    let ase = include_bytes!("../../../../testdata/aseprite/basic-16x16.aseprite");
    let img = engine_assets_for_fixture(include_bytes!(
        "../../../../testdata/aseprite/basic-16x16.png"
    ));
    fs::write(root.path().join("pilot.aseprite"), ase).unwrap();
    let mut c = Client::new(root.path(), true);
    let r=c.call("sprite_import_edit",json!({"source":"pilot.aseprite","dry_run":true,"expected_revision":"0","edit":{"op":"replace","definition":{"trim":false,"padding":0}}}),true);
    let preview = &r["preview"];
    assert_eq!(preview["native"]["canvas"], json!([16, 16]));
    assert_eq!(preview["pages"][0]["size"], json!([16, 16]));
    assert_eq!(preview["pages"][0]["rgba_sha256"], img["rgba_sha256"]);
}
fn engine_assets_for_fixture(data: &[u8]) -> Value {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("gold.png"), data).unwrap();
    let d = SpriteDocument::stage_project_files(root.path(), "reference", &["gold.png".into()])
        .unwrap();
    d.preview().unwrap().report(0, 1)["pages"][0].clone()
}

#[test]
fn place_sprite_and_tilemap_in_empty_scene_save_and_reopen_original_ids() {
    use engine_scene::SceneDocument;
    let dir = project();
    let root = dir.path();
    SceneDocument::new_template("First scene", 16)
        .save_to_path(&root.join("map.scene.json"))
        .unwrap();
    fs::write(
        root.join("town.aseprite"),
        include_bytes!("../../../../testdata/aseprite/tilemap.aseprite"),
    )
    .unwrap();
    let mut client = Client::new(root, true);
    let mut reader = Client::new(root, false);
    let sprite = |dry| json!({"source":"bell.ase","sheet":"merged","clip":"default","position":[-12.0,9.5],"expected_revision":"0","dry_run":dry});
    assert_eq!(
        reader.call("sprite_place", sprite(false), false)["code"],
        "permission_denied"
    );
    assert_eq!(
        reader.call("sprite_place", sprite(true), true)["entity"],
        "1"
    );
    assert_eq!(
        client.call("sprite_place", sprite(false), true)["entity"],
        "1"
    );
    let view = client.call(
        "sprite_tilemap",
        json!({"source":"town.aseprite","offset":1,"limit":1}),
        true,
    );
    assert_eq!(view["cell_count"], 4);
    assert_eq!(view["cells"].as_array().unwrap().len(), 1);
    let tile = |frame| json!({"source":"town.aseprite","position":[1.,2.],"frame":frame,"include_hidden":false,"expected_revision":"1","dry_run":false});
    client.call("sprite_place_tilemap", tile(65535), false);
    assert_eq!(
        client.call("sprite_place_tilemap", tile(0), true)["entity"],
        "2"
    );
    client.call("undo", revision(2), true);
    client.call("entity_get", json!({"entity":"2"}), false);
    client.call("redo", revision(3), true);
    client.call("scene_save", revision(4), true);
    let mut reopened = Client::new(root, false);
    assert_eq!(
        reopened.call("entity_get", json!({"entity":"2"}), true)["components"]["engine.aseprite_tilemap"]
            ["frame"],
        0
    );
    assert_eq!(
        reopened.call("entity_get", json!({"entity":"1"}), true)["components"]["engine.transform"]
            ["xy"],
        json!([-12., 9.5])
    );
}
