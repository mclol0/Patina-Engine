use super::*;
use engine_core::SplineTerrain2dConfig;

#[test]
fn spline_terrain_reflects_edits_captures_and_verifies_replay_over_stdio() {
    let root = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    SceneDocument::new_template("RidgeStage", 16)
        .save_to_path(&root.path().join("map.scene.json"))
        .unwrap();

    let mut cmd = command(root.path(), "map.scene.json", true);
    cmd.arg("--execute")
        .env("PATINA_DEBUG_DATA_ROOT", data_root.path());
    let mut c = Client::launch(cmd);

    // 1. Discover engine.spline_terrain_2d via docs_search & schema_describe (zero hand-wired tools).
    let docs = c.call("docs_search", json!({"query": "spline terrain"}), true);
    assert!(
        docs["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["component"] == "engine.spline_terrain_2d")
    );
    let schema = c.call(
        "schema_describe",
        json!({"component": "engine.spline_terrain_2d"}),
        true,
    );
    assert_eq!(schema["fields"][0]["key"], "settings");
    assert!(schema["fields"][0]["schema"]["properties"]["points"].is_object());
    assert!(schema["fields"][0]["schema"]["properties"]["closed"].is_object());
    assert!(schema["fields"][0]["schema"]["properties"]["subdivisions"].is_object());

    // Keep tools/list compact (< 32 KiB).
    let tools_list = c.rpc("tools/list", json!({}));
    assert!(
        serde_json::to_vec(&tools_list).unwrap().len() < 32 * 1024,
        "tools/list exceeded 32 KiB budget"
    );

    // 2. Spawn spline terrain via shared entity.spawn, reject invalid <2 points, raise crest, undo/redo.
    let mut hill = SplineTerrain2dConfig::sample_hill();
    let orig_crest_y = hill.points[2].position[1];
    let spawned = c.call(
        "transaction_apply",
        json!({
            "label": "Spawn spline terrain",
            "expected_revision": "0",
            "dry_run": false,
            "edits": [{
                "op": "entity.spawn",
                "position": [160.0, 120.0],
                "name": "RollingRidge",
                "components": {"engine.spline_terrain_2d": {"settings": hill}}
            }]
        }),
        true,
    );
    let eid = spawned["created_entities"][0].as_str().unwrap().to_owned();

    let mut invalid = hill.clone();
    invalid.points.truncate(1);
    c.call(
        "transaction_apply",
        json!({
            "label": "Too few spline points",
            "expected_revision": "1",
            "dry_run": false,
            "edits": [{"op": "component.set", "entity": eid, "component": "engine.spline_terrain_2d", "field": "settings", "value": invalid}]
        }),
        false,
    );

    hill.points[2].position[1] = orig_crest_y - 26.0;
    c.call(
        "transaction_apply",
        json!({
            "label": "Raise hill crest",
            "expected_revision": "1",
            "dry_run": false,
            "edits": [{"op": "component.set", "entity": eid, "component": "engine.spline_terrain_2d", "field": "settings", "value": hill}]
        }),
        true,
    );
    let edited: SplineTerrain2dConfig = serde_json::from_value(
        c.call("entity_get", json!({"entity": eid}), true)["components"]
            ["engine.spline_terrain_2d"]["settings"]
            .clone(),
    )
    .unwrap();
    assert!((edited.points[2].position[1] - (orig_crest_y - 26.0)).abs() < 1e-4);

    c.call("undo", json!({"expected_revision": "2"}), true);
    let undone: SplineTerrain2dConfig = serde_json::from_value(
        c.call("entity_get", json!({"entity": eid}), true)["components"]
            ["engine.spline_terrain_2d"]["settings"]
            .clone(),
    )
    .unwrap();
    assert!((undone.points[2].position[1] - orig_crest_y).abs() < 1e-4);
    c.call("redo", json!({"expected_revision": "3"}), true);

    // 3. Inspect, capture fill + grass cap + control-handle pixels, and verify deterministic replay.
    c.call("debug_session", json!({"op": "start", "hz": 60}), true);
    let step5 = c.call("debug_session", json!({"op": "step", "ticks": 5}), true);
    let digest5 = step5["state_digest"].as_str().unwrap().to_owned();

    let cap = c.call(
        "debug_session",
        json!({"op": "capture", "entity": eid}),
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
    let mut has_fill_brown = false;
    let mut has_cap_green = false;
    let mut has_handle_yellow = false;
    for &px in pixels[..info.buffer_size()].as_chunks::<4>().0 {
        if px == [107, 74, 51, 255] {
            has_fill_brown = true;
        }
        if px == [61, 184, 97, 255] {
            has_cap_green = true;
        }
        if px == [245, 255, 168, 255] {
            has_handle_yellow = true;
        }
    }
    assert!(has_fill_brown, "debug capture missing spline fill pixels");
    assert!(has_cap_green, "debug capture missing spline cap pixels");
    assert!(
        has_handle_yellow,
        "debug capture missing spline control-point pixels"
    );

    let pin = c.call(
        "debug_pins",
        json!({"op": "create", "note": "Check raised spline crest", "entity": eid}),
        true,
    );
    let pin_id = pin["id"].as_str().unwrap().to_owned();
    let verified = c.call(
        "debug_pins",
        json!({"op": "verify_replay", "id": pin_id}),
        true,
    );
    assert_eq!(verified["verified"], true);
    assert_eq!(verified["state_digest"], digest5);
    c.call("debug_session", json!({"op": "stop"}), true);
}
