use super::*;
use engine_core::Rig2dConfig;

#[test]
fn rig2d_reflects_edits_swaps_steps_captures_and_verifies_replay_over_stdio() {
    let root = tempfile::tempdir().unwrap();
    let data_root = tempfile::tempdir().unwrap();
    SceneDocument::new_template("PuppetStage", 16)
        .save_to_path(&root.path().join("map.scene.json"))
        .unwrap();

    let mut cmd = command(root.path(), "map.scene.json", true);
    cmd.arg("--execute")
        .env("PATINA_DEBUG_DATA_ROOT", data_root.path());
    let mut c = Client::launch(cmd);

    // 1. Discover engine.rig_2d via docs_search & schema_describe (zero hand-wired tools).
    let docs = c.call("docs_search", json!({"query": "skeletal rig"}), true);
    assert!(
        docs["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["component"] == "engine.rig_2d")
    );
    let schema = c.call(
        "schema_describe",
        json!({"component": "engine.rig_2d"}),
        true,
    );
    assert_eq!(schema["fields"][0]["key"], "settings");
    assert!(schema["fields"][0]["schema"]["properties"]["bones"].is_object());
    assert!(schema["fields"][0]["schema"]["properties"]["ik"].is_object());
    assert!(schema["fields"][0]["schema"]["properties"]["slots"].is_object());
    assert!(schema["fields"][0]["schema"]["properties"]["meshes"].is_object());

    // 2. Spawn puppet via shared entity.spawn, reject invalid cycle, edit IK + sprite swap, undo/redo.
    let mut puppet = Rig2dConfig::sample_puppet();
    let spawned = c.call(
        "transaction_apply",
        json!({
            "label": "Spawn puppet rig",
            "expected_revision": "0",
            "dry_run": false,
            "edits": [{
                "op": "entity.spawn",
                "position": [160.0, 120.0],
                "name": "Puppet",
                "components": {"engine.rig_2d": {"settings": puppet}}
            }]
        }),
        true,
    );
    let eid = spawned["created_entities"][0].as_str().unwrap().to_owned();

    let mut invalid = puppet.clone();
    invalid.bones[0].parent = Some(1);
    c.call(
        "transaction_apply",
        json!({
            "label": "Broken bone cycle",
            "expected_revision": "1",
            "dry_run": false,
            "edits": [{"op": "component.set", "entity": eid, "component": "engine.rig_2d", "field": "settings", "value": invalid}]
        }),
        false,
    );

    puppet.set_ik_target("arm_reach", [22.0, -36.0]).unwrap();
    puppet.set_slot_variant("tool", "banner").unwrap();
    c.call(
        "transaction_apply",
        json!({
            "label": "Reach high and swap to banner",
            "expected_revision": "1",
            "dry_run": false,
            "edits": [{"op": "component.set", "entity": eid, "component": "engine.rig_2d", "field": "settings", "value": puppet}]
        }),
        true,
    );
    let live_val = c.call("entity_get", json!({"entity": eid}), true)["components"]["engine.rig_2d"]
        ["settings"]
        .clone();
    let parsed: Rig2dConfig = serde_json::from_value(live_val).unwrap();
    assert_eq!(parsed.slots[4].active_variant, "banner");
    assert_eq!(parsed.ik[0].target, [22.0, -36.0]);

    c.call("undo", json!({"expected_revision": "2"}), true);
    let undone: Rig2dConfig = serde_json::from_value(
        c.call("entity_get", json!({"entity": eid}), true)["components"]["engine.rig_2d"]
            ["settings"]
            .clone(),
    )
    .unwrap();
    assert_eq!(undone.slots[4].active_variant, "lantern");
    c.call("redo", json!({"expected_revision": "3"}), true);

    // 3. Step rig in isolated debug_session, verify bone + IK capture pixels and deterministic replay.
    c.call("debug_session", json!({"op": "start", "hz": 60}), true);
    let step0 = c.call("debug_session", json!({"op": "inspect"}), true)["state_digest"]
        .as_str()
        .unwrap()
        .to_owned();
    let step30 = c.call("debug_session", json!({"op": "step", "ticks": 30}), true);
    let digest30 = step30["state_digest"].as_str().unwrap().to_owned();
    assert_ne!(
        step0, digest30,
        "rig clip advance should update canonical digest"
    );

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
    let mut has_bone_cyan = false;
    let mut has_ik_magenta = false;
    let mut has_banner_green = false;
    for &px in pixels[..info.buffer_size()].as_chunks::<4>().0 {
        if px == [180, 230, 255, 255] {
            has_bone_cyan = true;
        }
        if px == [244, 114, 182, 255] {
            has_ik_magenta = true;
        }
        if px == [56, 224, 163, 255] {
            has_banner_green = true;
        }
    }
    assert!(has_bone_cyan, "debug capture missing skeletal bone pixels");
    assert!(
        has_ik_magenta,
        "debug capture missing 2-bone IK target pixels"
    );
    assert!(
        has_banner_green,
        "debug capture missing swapped banner slot pixels"
    );

    let pin = c.call(
        "debug_pins",
        json!({"op": "create", "note": "Check 2-bone IK + swapped banner", "entity": eid}),
        true,
    );
    let pin_id = pin["id"].as_str().unwrap().to_owned();
    let verified = c.call(
        "debug_pins",
        json!({"op": "verify_replay", "id": pin_id}),
        true,
    );
    assert_eq!(verified["verified"], true);
    assert_eq!(verified["state_digest"], digest30);
    c.call("debug_session", json!({"op": "stop"}), true);
}
