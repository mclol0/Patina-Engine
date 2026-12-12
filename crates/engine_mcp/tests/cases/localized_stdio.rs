use super::*;

#[test]
fn author_and_undo_a_keyed_message_using_reflected_fields() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("map.scene.json");
    let mut document = SceneDocument::new_template("Inn sign", 16);
    let id = document.allocate_entity_id();
    document.entities.insert(
        id,
        EntityRecord {
            extra: Default::default(),
            id,
            prefab: None,
            components: Default::default(),
        },
    );
    document.save_to_path(&file).unwrap();
    let mut client = Client::new(dir.path(), true);
    let descriptor = client.call(
        "schema_describe",
        json!({"component":"engine.localized_text"}),
        true,
    );
    assert!(
        descriptor["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["key"] == "args")
    );
    let entity = id.0.to_string();
    let read = json!({"entity":entity});
    let changes = [("key",json!("inn-sign")),("args",json!({"rooms":2}))].map(|(field,value)| {
        json!({"op":"component.set","entity":entity,"component":"engine.localized_text","field":field,"value":value})
    });
    let mut batch = json!({"label":"Translate inn sign","expected_revision":"0","dry_run":true,"edits":changes});
    let mut invalid = batch.clone();
    invalid["edits"][1]["value"] = json!({"rooms":[]});
    client.call("transaction_apply", invalid, false);
    client.call("transaction_apply", batch.clone(), true);
    assert!(
        client.call("entity_get", read.clone(), true)["components"]["engine.localized_text"]
            .is_null()
    );
    batch["dry_run"] = json!(false);
    client.call("transaction_apply", batch, true);
    assert_eq!(
        client.call("entity_get", read.clone(), true)["components"]["engine.localized_text"],
        json!({"key":"inn-sign","args":{"rooms":2}})
    );
    client.call("undo", revision(1), true);
    assert!(client.call("entity_get", read, true)["components"]["engine.localized_text"].is_null());
}
