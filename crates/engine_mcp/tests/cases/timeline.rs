use super::*;
#[test]
fn author_timeline_preview_seek_and_undo_through_real_stdio() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("map.scene.json");
    let mut doc = SceneDocument::new_template("Cinematics", 16);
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
    doc.save_to_path(&path).unwrap();
    let mut client = Client::new(tmp.path(), true);
    let entity = id.0.to_string();
    let schema = client.call(
        "schema_describe",
        json!({"component":"engine.timeline"}),
        true,
    );
    assert_eq!(
        schema["fields"][0]["schema"]["$defs"]["track"]["oneOf"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    let data: Value = serde_json::from_str(include_str!(
        "../../../../testdata/timeline/gate-intro.json"
    ))
    .unwrap();
    let mut tx = json!({"expected_revision":"0","label":"Boss intro","dry_run":true,"edits":[{"op":"component.set","entity":entity,"component":"engine.timeline","field":"definition","value":data}]});
    let mut bad = tx.clone();
    bad["edits"][0]["value"]["duration"] = json!(300);
    client.call("transaction_apply", bad, false);
    client.call("transaction_apply", tx.clone(), true);
    let query = json!({"entity":entity,"tick":625});
    client.call("timeline_sample", query.clone(), false);
    tx["dry_run"] = json!(false);
    client.call("transaction_apply", tx, true);
    let frame = client.call("timeline_sample", query.clone(), true)["frame"].clone();
    assert_eq!(frame["subtitle"]["key"], "gate-intro-warning");
    assert_eq!(
        frame,
        serde_json::to_value(engine_scene::timeline::preview(&data, 625).unwrap()).unwrap()
    );
    client.call("undo", revision(1), true);
    client.call("timeline_sample", query.clone(), false);
    client.call("redo", revision(2), true);
    client.call("scene_save", revision(3), true);
    drop(client);
    assert_eq!(
        Client::new(tmp.path(), false).call("timeline_sample", query, true)["frame"],
        frame
    );
}
