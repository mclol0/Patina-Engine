use super::*;

#[test]
fn guard_brain_authors_over_stdio_through_the_studio_command_bus() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("map.scene.json");
    let mut doc = SceneDocument::new_template("Gate", 16);
    let id = doc.allocate_entity_id();
    doc.entities.insert(
        id,
        EntityRecord {
            extra: Default::default(),
            id,
            prefab: None,
            components: Default::default(),
        },
    );
    doc.save_to_path(&file).unwrap();
    let mut client = Client::new(temp.path(), true);
    assert!(
        client.call("docs_search", json!({"query":"blackboard"}), true)["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|field| field["component"] == "engine.brain" && field["field"] == "definition")
    );
    let schema = client.call("schema_describe", json!({"component":"engine.brain"}), true);
    assert_eq!(
        schema["fields"][0]["schema"]["$defs"]["node"]["oneOf"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    let guard: Value =
        serde_json::from_str(include_str!("../../../../testdata/brains/guard.brain.json")).unwrap();
    let get = json!({"entity":id.0.to_string()});
    let mut tx = json!({"label":"Guard brain","expected_revision":"0","dry_run":true,
        "edits":[{"op":"component.set","entity":id.0.to_string(),"component":"engine.brain","field":"definition","value":guard}]});
    let mut bad = tx.clone();
    bad["edits"][0]["value"]["nodes"]["watch"]["children"][0] = json!("watch");
    assert!(
        client
            .call("transaction_apply", bad, false)
            .to_string()
            .contains("cyclic")
    );
    client.call("transaction_apply", tx.clone(), true);
    assert!(
        client.call("entity_get", get.clone(), true)["components"]
            .get("engine.brain")
            .is_none()
    );
    tx["dry_run"] = json!(false);
    client.call("transaction_apply", tx, true);
    assert_eq!(
        client.call("entity_get", get.clone(), true)["components"]["engine.brain"]["definition"],
        guard
    );
    client.call("undo", revision(1), true);
    assert!(
        client.call("entity_get", get.clone(), true)["components"]
            .get("engine.brain")
            .is_none()
    );
    client.call("redo", revision(2), true);
    client.call("scene_save", revision(3), true);
    assert_eq!(
        SceneDocument::load_from_path(&file).unwrap().entities[&id].components["engine.brain"]["definition"],
        guard
    );
}
