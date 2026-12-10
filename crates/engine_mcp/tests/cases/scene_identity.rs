use super::*;

#[test]
fn stable_scene_identity_is_discoverable_validated_and_undoable() {
    let project = tempfile::tempdir().unwrap();
    let path = project.path().join("map.scene.json");
    SceneDocument::new_template("Town", 16)
        .save_to_path(&path)
        .unwrap();
    let mut client = Client::new(project.path(), true);
    let get = |c: &mut Client| c.call("scene_properties", json!({}), true);
    assert!(
        get(&mut client)["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["key"] == "scene_id")
    );
    assert_eq!(get(&mut client)["properties"], json!({}));
    assert!(
        client.call("docs_search", json!({"query":"save identity"}), true)["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hit| hit["field"] == "scene_id")
    );
    let edit = |value: Value, dry_run: bool| {
        json!({"expected_revision":"0","label":"Set stable ID","dry_run":dry_run,
        "edits":[{"op":"scene.property.set","field":"scene_id","value":value}]})
    };
    let invalid = client.call("transaction_apply", edit(json!(1), false), false);
    assert_eq!(invalid["expected"]["type"], "string");
    client.call("transaction_apply", edit(json!("gatehouse"), true), true);
    assert_eq!(get(&mut client)["properties"], json!({}));
    client.call("transaction_apply", edit(json!("gatehouse"), false), true);
    assert_eq!(get(&mut client)["properties"]["scene_id"], "gatehouse");
    client.call("undo", revision(1), true);
    assert_eq!(get(&mut client)["properties"], json!({}));
    client.call("redo", revision(2), true);
    client.call("scene_save", revision(3), true);
    let scene = SceneDocument::load_from_path(&path).unwrap();
    assert_eq!(
        scene.persistent_key("renamed.scene.json").unwrap(),
        "gatehouse"
    );
}
