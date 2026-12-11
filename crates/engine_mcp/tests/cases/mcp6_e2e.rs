use super::*;

fn synth_tiny_wav() -> Vec<u8> {
    // Valid 44-byte header + 32-byte 16-bit mono PCM silence @ 8000 Hz.
    let data_len: u32 = 32;
    let riff_len: u32 = 36 + data_len;
    let mut out = Vec::with_capacity((8 + riff_len) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&8000u32.to_le_bytes()); // sample rate
    out.extend_from_slice(&16000u32.to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits/sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

fn stub_web_player(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("index.html"), "<!doctype html><canvas></canvas>").unwrap();
    fs::write(
        dir.join("authored_scene.js"),
        "export default function(){};",
    )
    .unwrap();
    fs::write(dir.join("authored_scene_bg.wasm"), b"\0asm\x01\0\0\0").unwrap();
    fs::write(dir.join("icon-192.png"), b"png192").unwrap();
    fs::write(dir.join("icon-512.png"), b"png512").unwrap();
    fs::write(dir.join("manifest.webmanifest"), "{}").unwrap();
}

fn stub_host_player(path: &Path) -> &'static str {
    let (magic, target) = if cfg!(target_os = "linux") {
        (b"\x7fELF\x02\x01\x01\0".as_slice(), "linux")
    } else if cfg!(target_os = "windows") {
        (b"MZ\x90\0\x03\0\0\0".as_slice(), "windows")
    } else {
        (b"\xCF\xFA\xED\xFE\x07\0\0\x01".as_slice(), "macos")
    };
    fs::write(path, magic).unwrap();
    target
}

#[test]
fn mcp6_headless_agent_builds_plays_debugs_and_exports_complete_2d_level() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("harbor-quest");
    let data_root = tempfile::tempdir().unwrap();
    let web_tpl = parent.path().join("web-tpl");
    stub_web_player(&web_tpl);
    let native_tpl = parent.path().join("patina-player");
    let host_target = stub_host_player(&native_tpl);

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_patina-mcp"));
    cmd.arg("--stdio")
        .arg("--project")
        .arg(&root)
        .arg("--write")
        .arg("--execute")
        .env("PATINA_DEBUG_DATA_ROOT", data_root.path())
        .env("PATINA_WEB_PLAYER", &web_tpl)
        .env("PATINA_NATIVE_PLAYER", &native_tpl);
    let mut c = Client::launch(cmd);

    // 1. Cold-create a genuinely empty project over MCP and verify schema size stays within budget.
    c.call(
        "project_create",
        json!({"expected_revision":"0","dry_run":false,"project":{"name":"Harbor Quest","tile_size":16}}),
        true,
    );
    c.call(
        "project_history",
        json!({"expected_revision":"1","operation":"persist"}),
        true,
    );
    let mut change = String::new();
    c.output.read_line(&mut change).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&change).unwrap()["method"],
        "notifications/tools/list_changed"
    );
    let tools_list = c.rpc("tools/list", json!({}));
    assert!(
        tools_list.to_string().len() < 32768,
        "tools/list exceeded 32 KiB budget: {}",
        tools_list.to_string().len()
    );
    assert_eq!(
        c.call("scene_summary", json!({}), true)["entity_count"],
        json!(0)
    );

    // Supply external binary inputs (art & audio files) inside the project directory.
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/aseprite");
    fs::copy(corpus.join("basic-16x16.png"), root.join("hero.png")).unwrap();
    fs::copy(corpus.join("tilemap.aseprite"), root.join("dock.aseprite")).unwrap();
    fs::create_dir_all(root.join("audio")).unwrap();
    fs::write(root.join("audio/bell.wav"), synth_tiny_wav()).unwrap();
    fs::write(
        root.join("audio/bell.wav.meta.json"),
        json!({"loop_start_sample": 0, "loop_end_sample": 16}).to_string(),
    )
    .unwrap();

    // 2. Stage & author hero sprite + collision hitboxes, then place hero & native Aseprite tilemap.
    let source = "sprites/hero/hero.sprite.json";
    c.call(
        "sprite_import_stage",
        json!({"name":"hero","paths":["hero.png"]}),
        true,
    );
    c.call(
        "sprite_import_edit",
        json!({
            "source": source,
            "expected_revision": "0",
            "dry_run": false,
            "edit": {
                "op": "replace",
                "definition": {
                    "version": 1,
                    "id": "hero",
                    "name": "Hero",
                    "sources": [{"id": "idle", "path": "sprites/hero/hero.png"}],
                    "layout": {"kind": "images"}
                }
            }
        }),
        true,
    );
    c.call(
        "sprite_import_edit",
        json!({
            "source": source,
            "expected_revision": "1",
            "dry_run": false,
            "edit": {
                "op": "set_hitboxes",
                "scope": "frame",
                "key": "idle",
                "rectangles": [{"id": 1, "rect": [2, 2, 12, 12], "sensor": false}]
            }
        }),
        true,
    );
    c.call(
        "sprite_import_history",
        json!({"source": source, "expected_revision": "2", "operation": "persist"}),
        true,
    );

    let placed_hero = c.call(
        "sprite_place",
        json!({"source": source, "sheet": "merged", "clip": "default", "position": [48.0, 32.0], "expected_revision": "0", "dry_run": false}),
        true,
    );
    assert_eq!(placed_hero["entity"], "1");
    let placed_map = c.call(
        "sprite_place_tilemap",
        json!({"source": "dock.aseprite", "frame": 0, "include_hidden": false, "position": [8.0, 32.0], "expected_revision": "1", "dry_run": false}),
        true,
    );
    assert_eq!(placed_map["entity"], "2");

    // 3. Spawn standalone Beacon entity (GPU particles + spatial audio) and a temporary entity,
    //    then exercise component.remove & entity.delete + undo/redo over the shared command bus.
    let spawn_args = json!({
        "label": "Spawn Harbor Beacon and scratch entity",
        "expected_revision": "2",
        "dry_run": true,
        "edits": [
            {
                "op": "entity.spawn",
                "position": [80.0, 32.0],
                "name": "Harbor Beacon",
                "components": {
                    "engine.particle_emitter_2d": {
                        "enabled": true,
                        "interval_ticks": 2,
                        "per_interval": 1,
                        "initial_burst": 2,
                        "lifetime_min_ticks": 30,
                        "lifetime_max_ticks": 30
                    },
                    "engine.audio_emitter_2d": {
                        "enabled": true,
                        "sound": "audio/bell.wav",
                        "bus": "sfx",
                        "spatial": true,
                        "near_px": 24.0,
                        "far_px": 240.0
                    }
                }
            },
            {
                "op": "entity.spawn",
                "position": [12.0, 12.0],
                "name": "Scratch",
                "components": {"engine.visibility": {"visible": false}}
            }
        ]
    });
    let spawn_dry = c.call("transaction_apply", spawn_args.clone(), true);
    assert_eq!(spawn_dry["changes"][0]["entity"], "3");
    assert_eq!(spawn_dry["changes"][1]["entity"], "4");

    let mut commit_spawn = spawn_args;
    commit_spawn["dry_run"] = json!(false);
    let spawn_tx = c.call("transaction_apply", commit_spawn, true);
    assert_eq!(spawn_tx["created_entities"], json!(["3", "4"]));

    c.call(
        "transaction_apply",
        json!({
            "label": "Remove visibility override and delete scratch entity",
            "expected_revision": "3",
            "dry_run": false,
            "edits": [
                {"op": "component.remove", "entity": "4", "component": "engine.visibility"},
                {"op": "entity.delete", "entity": "4"}
            ]
        }),
        true,
    );
    assert_eq!(
        c.call("scene_summary", json!({}), true)["entity_count"],
        json!(3)
    );
    c.call("undo", json!({"expected_revision": "4"}), true);
    assert_eq!(
        c.call("entity_get", json!({"entity": "4"}), true)["components"]["engine.visibility"]["visible"],
        json!(false)
    );
    c.call("redo", json!({"expected_revision": "5"}), true);
    assert_eq!(
        c.call("scene_summary", json!({}), true)["entity_count"],
        json!(3)
    );

    // 4. Author accessible menu property and verify interactive preview via ui_accessibility.
    let menu: Value =
        serde_json::from_str(include_str!("../../../../testdata/accessibility/menu.json")).unwrap();
    c.call(
        "transaction_apply",
        json!({
            "label": "Attach accessible harbor menu",
            "expected_revision": "6",
            "dry_run": false,
            "edits": [{"op": "scene.property.set", "field": "accessible_menu", "value": menu}]
        }),
        true,
    );
    let ui_report = c.call(
        "ui_accessibility",
        json!({
            "text_scale": 2,
            "reduced_motion": true,
            "actions": [
                {"target": "name", "input": {"action": "set_value", "value": "Marin"}},
                {"target": "speak", "input": {"action": "activate"}}
            ]
        }),
        true,
    );
    assert_eq!(ui_report["page"], "ferry");
    assert_eq!(ui_report["normal_text_contrast_pass"], true);

    c.call("scene_save", json!({"expected_revision": "7"}), true);
    let saved_scene = fs::read_to_string(root.join("scenes/main.scene.json")).unwrap();

    // 5. Play, debug, capture, pin, export ZIP, and deterministically verify replay over MCP.
    c.call("debug_session", json!({"op": "start", "hz": 60}), true);
    let stepped = c.call(
        "debug_session",
        json!({"op": "step", "ticks": 20, "entity": "1", "movement": [1.0, 0.0], "speed": 60.0}),
        true,
    );
    assert_eq!(stepped["tick"], 20);
    let digest = stepped["state_digest"].as_str().unwrap().to_owned();
    let inspected = c.call(
        "debug_session",
        json!({"op": "inspect", "entity": "1"}),
        true,
    );
    let moved_x = inspected["entity_detail"]["components"]["engine.transform"]["xy"][0]
        .as_f64()
        .unwrap();
    assert!(
        moved_x > 60.0,
        "expected hero to move right, got x={moved_x}"
    );
    let cap = c.call(
        "debug_session",
        json!({"op": "capture", "entity": "1"}),
        true,
    );
    assert_eq!(
        (cap["width"].as_u64(), cap["height"].as_u64()),
        (Some(320), Some(180))
    );

    let pin = c.call(
        "debug_pins",
        json!({"op": "create", "note": "MCP-6 hero motion check", "entity": "1"}),
        true,
    );
    let pin_id = pin["id"].as_str().unwrap().to_owned();
    let zip = c.call(
        "debug_pins",
        json!({"op": "export_zip", "id": pin_id}),
        true,
    );
    assert!(Path::new(zip["zip_path"].as_str().unwrap()).is_file());
    let verified = c.call(
        "debug_pins",
        json!({"op": "verify_replay", "id": pin_id}),
        true,
    );
    assert_eq!(verified["verified"], true);
    assert_eq!(verified["state_digest"], digest);
    c.call("debug_session", json!({"op": "stop"}), true);

    // 6. Export BOTH Web and host Desktop standalone bundles and verify all bundled assets.
    let web_export = c.call(
        "scene_export",
        json!({"expected_revision": "7", "target": "web"}),
        true,
    );
    let web_dir = root.join(web_export["directory"].as_str().unwrap());
    assert!(web_dir.join("assets/sprites/hero/hero.png").is_file());
    assert!(web_dir.join("assets/dock.aseprite").is_file());
    assert!(web_dir.join("assets/audio/bell.wav").is_file());
    assert!(web_dir.join("assets/audio/bell.wav.meta.json").is_file());

    let desktop_export = c.call(
        "scene_export",
        json!({"expected_revision": "7", "target": host_target}),
        true,
    );
    assert_eq!(desktop_export["target"], host_target);
    let desktop_dir = root.join(desktop_export["directory"].as_str().unwrap());
    assert!(
        desktop_export["files"]
            .as_object()
            .unwrap()
            .keys()
            .any(|k| k.ends_with("assets/audio/bell.wav"))
    );
    assert!(desktop_dir.exists());

    // Authored scene file was never mutated by debugging or export.
    assert_eq!(
        fs::read_to_string(root.join("scenes/main.scene.json")).unwrap(),
        saved_scene
    );
}
