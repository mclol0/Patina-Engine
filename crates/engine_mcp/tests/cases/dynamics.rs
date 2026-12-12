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

#[test]
fn depot_debugger_steps_dynamic_bodies_captures_gizmos_and_verifies_replay_over_stdio() {
    let root = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    let scene_path = root.path().join("map.scene.json");
    let raw_depot = include_str!("../../../../testdata/dynamics/depot.scene.json");
    fs::write(&scene_path, raw_depot).unwrap();

    let mut cmd = command(root.path(), "map.scene.json", true);
    cmd.arg("--execute")
        .env("PATINA_DEBUG_DATA_ROOT", data_root.path());
    let mut c = Client::launch(cmd);

    let started = c.call("debug_session", json!({"op": "start", "hz": 60}), true);
    assert_eq!(started["tick"], 0);

    let stepped = c.call("debug_session", json!({"op": "step", "ticks": 45}), true);
    assert_eq!(stepped["tick"], 45);
    let digest = stepped["state_digest"].as_str().unwrap().to_owned();

    let inspected = c.call(
        "debug_session",
        json!({"op": "inspect", "entity": "16", "log_limit": 64}),
        true,
    );
    assert_eq!(inspected["dynamics_issues"], json!([]));
    let plank_y = inspected["entity_detail"]["components"]["engine.transform"]["xy"][1]
        .as_f64()
        .unwrap();
    assert!(
        plank_y > 147.5,
        "expected drawbridge plank-2 to sag under gravity, got y={plank_y}"
    );
    let events = inspected["events"].as_array().unwrap();
    assert!(
        events.iter().any(|ev| ev["kind"] == "dynamic_contact"),
        "expected dynamic_contact events during depot settle, got {events:?}"
    );

    // Capture centered on the bridge/crates and verify dynamic body & hinge gizmo pixels appear.
    let cap = c.call(
        "debug_session",
        json!({"op": "capture", "entity": "16"}),
        true,
    );
    use base64::Engine as _;
    let png_bytes = base64::engine::general_purpose::STANDARD
        .decode(cap["image"]["data"].as_str().unwrap())
        .unwrap();
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0u8; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height), (320, 180));
    let mut has_dynamic_amber = false;
    let mut has_hinge_gold = false;
    for &px in pixels[..info.buffer_size()].as_chunks::<4>().0 {
        if px == [245, 164, 66, 255] {
            has_dynamic_amber = true;
        }
        if px == [255, 214, 96, 255] {
            has_hinge_gold = true;
        }
    }
    assert!(
        has_dynamic_amber,
        "capture missing dynamic body gizmo pixels"
    );
    assert!(has_hinge_gold, "capture missing hinge joint gizmo pixels");

    // Create a shared DBG-* pin and deterministically verify its replay digest.
    let pin = c.call(
        "debug_pins",
        json!({"op": "create", "note": "Check drawbridge hinge sag", "entity": "16"}),
        true,
    );
    let pin_id = pin["id"].as_str().unwrap().to_owned();
    let verified = c.call(
        "debug_pins",
        json!({"op": "verify_replay", "id": pin_id}),
        true,
    );
    assert_eq!(verified["verified"], true);
    assert_eq!(verified["state_digest"], digest);

    c.call("debug_session", json!({"op": "stop"}), true);
    // Authored scene document on disk was never mutated by the isolated physics preview.
    assert_eq!(fs::read_to_string(&scene_path).unwrap(), raw_depot);
}

#[test]
fn a_convex_polygon_collider_is_discovered_edited_refused_undone_and_simulated_over_stdio() {
    let root = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    let scene_path = root.path().join("map.scene.json");
    fs::write(
        &scene_path,
        include_str!("../../../../testdata/dynamics/depot.scene.json"),
    )
    .unwrap();
    let body = "engine.rigid_body_2d";
    let mut cmd = command(root.path(), "map.scene.json", true);
    cmd.arg("--execute")
        .env("PATINA_DEBUG_DATA_ROOT", data_root.path());
    let mut c = Client::launch(cmd);

    // Discover: the reflected schema offers polygons, and docs_search finds them.
    let info = c.call("schema_describe", json!({"component":body}), true);
    let shapes =
        info["fields"][0]["schema"]["properties"]["collider"]["properties"]["shape"]["oneOf"]
            .as_array()
            .unwrap()
            .clone();
    let polygon = shapes
        .iter()
        .find(|s| s["properties"]["kind"]["const"] == "polygon")
        .expect("polygon shape in the reflected schema");
    assert_eq!(polygon["properties"]["points"]["maxItems"], 16);
    let docs = c.call("docs_search", json!({"query":"convex polygon"}), true);
    assert!(
        docs["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["component"] == body),
        "{docs}"
    );

    // Read crate-5 and turn it into a wedge of rubble.
    let get = json!({"entity":"13"});
    let original = c.call("entity_get", get.clone(), true)["components"][body]["settings"].clone();
    let mut wedge = original.clone();
    wedge["collider"]["shape"] = json!({"kind":"polygon","points":[[-7,5],[7,5],[2,-6]]});
    let edit = |value: &Value, revision: &str, dry_run: bool| {
        json!({"label":"Rubble wedge","expected_revision":revision,"dry_run":dry_run,"edits":[
            {"op":"component.set","entity":"13","component":body,"field":"settings","value":value}
        ]})
    };
    // Refused with the reason, and nothing changes: concave, a straight corner, a star.
    for (points, reason) in [
        (json!([[0, 0], [8, 4], [0, 8], [3, 4]]), "wrong way"),
        (json!([[0, 0], [4, 0], [8, 0], [0, 8]]), "straight"),
        (json!([[0, 0], [1, 0]]), "3 to 16"),
    ] {
        let mut bad = original.clone();
        bad["collider"]["shape"] = json!({"kind":"polygon","points":points});
        let refused = c.call("transaction_apply", edit(&bad, "0", false), false);
        assert!(refused.to_string().contains(reason), "{refused}");
    }
    assert_eq!(
        c.call("transaction_apply", edit(&wedge, "0", true), true)["revision"],
        "0"
    );
    assert_eq!(
        c.call("entity_get", get.clone(), true)["components"][body]["settings"],
        original
    );
    c.call("transaction_apply", edit(&wedge, "0", false), true);
    assert_eq!(
        c.call("entity_get", get.clone(), true)["components"][body]["settings"],
        wedge
    );
    c.call("undo", revision(1), true);
    assert_eq!(
        c.call("entity_get", get.clone(), true)["components"][body]["settings"],
        original
    );
    c.call("redo", revision(2), true);

    // The solver takes it as authored: the wedge falls onto the crates without issues.
    c.call("debug_session", json!({"op": "start", "hz": 60}), true);
    c.call("debug_session", json!({"op": "step", "ticks": 90}), true);
    let inspected = c.call(
        "debug_session",
        json!({"op": "inspect", "entity": "13", "log_limit": 64}),
        true,
    );
    assert_eq!(inspected["dynamics_issues"], json!([]), "{inspected}");
    let xy = &inspected["entity_detail"]["components"]["engine.transform"]["xy"];
    let y = xy[1].as_f64().unwrap();
    // The wedge's base is 5 px below its origin where the box's was 6 px, so it settles lower.
    assert!(y > 113.5 && y < 125., "wedge rests on the crates, got {xy}");
    c.call("debug_session", json!({"op": "stop"}), true);
    c.call("scene_save", revision(3), true);
    let stored = SceneDocument::load_from_path(&scene_path).unwrap();
    assert_eq!(
        stored.entities[&SceneEntityId(13)].components[body]["settings"],
        wedge
    );
}
