use super::*;

#[test]
fn author_preview_undo_and_redo_an_animated_gate() {
    let project = tempfile::tempdir().unwrap();
    let file = project.path().join("map.scene.json");
    let mut document = SceneDocument::new_template("Tween authoring", 16);
    let id = document.allocate_entity_id();
    document.entities.insert(
        id,
        EntityRecord {
            id,
            prefab: None,
            components: [("engine.transform".to_owned(), json!({"xy":[0,0]}))].into(),
        },
    );
    document.save_to_path(&file).unwrap();
    let mut client = Client::new(project.path(), true);
    let description = client.call(
        "schema_describe",
        json!({"component":"engine.tweens"}),
        true,
    );
    let schema = &description["fields"][0]["schema"];
    assert_eq!(
        schema["$defs"]["clip"]["properties"]["span"]["type"],
        "object"
    );
    let get = json!({"entity":id.0.to_string()});
    let original = client.call("entity_get", get.clone(), true)["components"].clone();
    let span = json!({"open":{"span":{
        "target":{"component":"engine.transform","field":"xy"},
        "from":[0,0],"to":[0,16],"ticks":6,"ease":{"in":"sine"}
    }}});
    let mut transaction = json!({
        "label":"Animate gate", "expected_revision":"0", "dry_run":true,
        "edits":[{"op":"component.set","entity":id.0.to_string(),"component":"engine.tweens","field":"clips","value":span}]
    });
    let mut invalid = transaction.clone();
    invalid["edits"][0]["value"]["open"]["span"]["ticks"] = json!(0);
    client.call("transaction_apply", invalid, false);
    let preview = client.call("transaction_apply", transaction.clone(), true);
    assert_eq!(preview["revision"], "0");
    assert_eq!(
        client.call("entity_get", get.clone(), true)["components"],
        original
    );
    transaction["dry_run"] = json!(false);
    assert_eq!(
        client.call("transaction_apply", transaction, true)["revision"],
        "1"
    );
    assert_eq!(
        client.call("entity_get", get.clone(), true)["components"]["engine.tweens"]["clips"],
        span
    );
    client.call("undo", revision(1), true);
    assert_eq!(
        client.call("entity_get", get.clone(), true)["components"],
        original
    );
    client.call("redo", revision(2), true);
    client.call("scene_save", revision(3), true);
    assert_eq!(
        SceneDocument::load_from_path(&file).unwrap().entities[&id].components["engine.tweens"]["clips"],
        span
    );
}
