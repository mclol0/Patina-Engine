use super::*;

#[test]
fn depot_body_and_joint_transactions_use_the_reflected_types_and_history() {
    let root = tempfile::tempdir().unwrap();
    let scene_path = root.path().join("map.scene.json");
    fs::write(
        &scene_path,
        include_str!("../../../../testdata/dynamics/depot.scene.json"),
    )
    .unwrap();
    let mut c = Client::new(root.path(), true);
    let body = "engine.rigid_body_2d";
    let joint = "engine.joint_2d";
    let docs = c.call("docs_search", json!({"query":"rigid body"}), true);
    assert!(
        docs["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["component"] == body)
    );

    for (component, property) in [(body, "collider"), (joint, "anchor_first")] {
        let info = c.call("schema_describe", json!({"component":component}), true);
        assert_eq!(info["fields"][0]["key"], "settings");
        assert!(info["fields"][0]["schema"]["properties"][property].is_object());
    }
    let get = json!({"entity":"2"});
    let original = c.call("entity_get", get.clone(), true)["components"][body]["settings"].clone();
    let mut ice = original.clone();
    ice["collider"]["material"]["friction"] = json!(0.08);
    let mut edit = json!({"label":"Tune dock ice","expected_revision":"0","dry_run":true,"edits":[
        {"op":"component.set","entity":"2","component":body,"field":"settings","value":ice}
    ]});
    let mut invalid = edit.clone();
    invalid["edits"][0]["value"]["collider"]["material"]["friction"] = json!(-1);
    c.call("transaction_apply", invalid, false);
    assert_eq!(
        c.call("transaction_apply", edit.clone(), true)["revision"],
        "0"
    );
    assert_eq!(
        c.call("entity_get", get.clone(), true)["components"][body]["settings"],
        original
    );
    edit["dry_run"] = json!(false);
    c.call("transaction_apply", edit, true);
    assert_eq!(
        c.call("entity_get", get.clone(), true)["components"][body]["settings"],
        ice
    );
    c.call("undo", revision(1), true);
    assert_eq!(
        c.call("entity_get", get, true)["components"][body]["settings"],
        original
    );
    c.call("redo", revision(2), true);
    let hinge =
        c.call("entity_get", json!({"entity":"20"}), true)["components"][joint]["settings"].clone();
    let mut invalid = hinge.clone();
    invalid["second"] = invalid["first"].clone();
    let change_joint = |value| json!({"label":"Move pin","expected_revision":"3","dry_run":false,"edits":[{"op":"component.set","entity":"20","component":joint,"field":"settings","value":value}]});
    c.call("transaction_apply", change_joint(invalid), false);
    let mut moved = hinge;
    moved["anchor_first"] = json!([53, -8]);
    c.call("transaction_apply", change_joint(moved.clone()), true);
    c.call("scene_save", revision(4), true);
    let stored = SceneDocument::load_from_path(&scene_path).unwrap();
    assert_eq!(
        stored.entities[&SceneEntityId(20)].components[joint]["settings"],
        moved
    );
    assert_eq!(
        stored.entities[&SceneEntityId(2)].components[body]["settings"],
        ice
    );
}
