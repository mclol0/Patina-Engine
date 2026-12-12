//! `scene_validate` reports exactly what Studio's Problems list shows for the same scene.
use super::meadowbrook::{meadowbrook_copy, open};
use super::{Client, command};
use engine_editor::StudioState;
use serde_json::{Value, json};
use std::{fs, path::Path};

/// Studio's Problems list for `scene` in `project`, in the shape `scene_validate` returns.
fn studio_problems(project: &Path, scene: &str) -> Vec<Value> {
    let mut studio = StudioState::new_with_sample();
    studio.open_scene_from(&project.join(scene)).unwrap();
    studio.refresh_validation();
    studio
        .problems
        .iter()
        .map(|p| {
            json!({
                "severity": p.severity.as_str(),
                "message": p.message,
                "entity": p.entity.map(|id| id.0.to_string()),
                "asset_ref": p.asset_ref,
            })
        })
        .collect()
}

fn mcp_problems(c: &mut Client) -> Value {
    let report = c.call("scene_validate", json!({}), true);
    assert_eq!(report["truncated"], false, "{report}");
    assert_eq!(
        report["total"].as_u64().unwrap(),
        report["errors"].as_u64().unwrap() + report["warnings"].as_u64().unwrap()
    );
    report["problems"].clone()
}

#[test]
fn a_clean_starter_scene_has_no_problems_in_studio_or_over_mcp() {
    let project = meadowbrook_copy();
    let root = project.path().canonicalize().unwrap();
    let mut c = open(&root, false);
    assert_eq!(mcp_problems(&mut c), json!([]));
    assert!(studio_problems(&root, "scenes/meadowbrook.scene.json").is_empty());
    let found = c.call("docs_search", json!({ "query": "problems" }), true);
    assert!(found.to_string().contains("scene_validate"), "{found}");
}

#[test]
fn a_broken_scene_lists_the_same_problems_over_mcp_as_in_studio() {
    let project = meadowbrook_copy();
    let root = project.path().canonicalize().unwrap();
    let scene = "scenes/meadowbrook.scene.json";
    let mut c = open(&root, true);
    let edits = json!({
        "expected_revision": "0",
        "label": "Break the scene",
        "dry_run": false,
        "edits": [
            {"op":"entity.spawn","position":[100000.0,0.0],"name":"Lost crate"},
            {"op":"entity.spawn","position":[64.0,64.0],"name":"Ghost","components":{
                "engine.sprite_source":{"source":"art/missing.aseprite","sheet":"main","clip":"idle"}}},
            {"op":"entity.spawn","position":[96.0,64.0],"name":"Statue","prefab":"npc.ranger","components":{
                "sample.npc":{"patrol_mode":"ping_pong","walk_speed":0.0}}},
        ],
    });
    c.call("transaction_apply", edits, true);
    // Unsaved edits are validated, as Studio validates its open document.
    let unsaved = mcp_problems(&mut c);
    let messages = unsaved.to_string();
    assert!(messages.contains("outside map bounds"), "{unsaved}");
    assert!(
        messages.contains("cannot draw `art/missing.aseprite`"),
        "{unsaved}"
    );
    assert!(messages.contains("Walk Speed is 0.0"), "{unsaved}");
    assert!(
        unsaved
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["entity"].is_string())
    );
    c.call("scene_save", json!({ "expected_revision": "1" }), true);
    assert_eq!(mcp_problems(&mut c), unsaved);
    assert_eq!(Value::from(studio_problems(&root, scene)), unsaved);
    // Undo restores a clean scene.
    c.call("undo", json!({ "expected_revision": "1" }), true);
    assert_eq!(mcp_problems(&mut c), json!([]));
}

#[test]
fn a_missing_prefab_is_the_same_error_over_mcp_as_in_studio() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let mut doc = engine_scene::SceneDocument::new_template("Broken", 32);
    doc.entities.insert(
        engine_scene::SceneEntityId(7),
        engine_scene::EntityRecord {
            extra: Default::default(),
            id: engine_scene::SceneEntityId(7),
            prefab: Some("missing.prefab".into()),
            components: Default::default(),
        },
    );
    doc.next_entity_id = 8;
    doc.save_to_path(&root.join("broken.scene.json")).unwrap();
    let mut c = Client::launch(command(&root, "broken.scene.json", false));
    let problems = mcp_problems(&mut c);
    let errors: Vec<_> = problems
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["severity"] == "error")
        .collect();
    assert_eq!(errors.len(), 1, "{problems}");
    assert_eq!(errors[0]["entity"], "7");
    assert_eq!(
        Value::from(studio_problems(&root, "broken.scene.json")),
        problems
    );
    assert!(fs::read_to_string(root.join("broken.scene.json")).is_ok());
}
