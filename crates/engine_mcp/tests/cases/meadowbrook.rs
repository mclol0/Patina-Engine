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
