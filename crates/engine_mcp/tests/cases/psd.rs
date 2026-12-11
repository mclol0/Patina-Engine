use super::*;
use engine_sprite_import::{PsdBlendMode, PsdWriteEntry, encode_psd_rgba8};

#[test]
fn layered_psd_stages_inspects_edits_places_and_exports_over_stdio() {
    let solid = |rgba: [u8; 4], w: usize, h: usize| -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * 4);
        for _ in 0..(w * h) {
            out.extend_from_slice(&rgba);
        }
        out
    };
    let body = solid([210, 72, 64, 255], 16, 16);
    let helm = solid([52, 188, 240, 255], 8, 6);
    let guide = solid([255, 0, 255, 255], 16, 16);
    let psd = encode_psd_rgba8(
        16,
        16,
        &[
            PsdWriteEntry::Pixel {
                name: "Body",
                left: 0,
                top: 0,
                width: 16,
                height: 16,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Normal,
                rgba8: &body,
            },
            PsdWriteEntry::GroupEnd,
            PsdWriteEntry::Pixel {
                name: "Helmet",
                left: 4,
                top: 0,
                width: 8,
                height: 6,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Normal,
                rgba8: &helm,
            },
            PsdWriteEntry::GroupHeader {
                name: "Armor",
                visible: true,
                opacity: 255,
            },
            PsdWriteEntry::Pixel {
                name: "Guide",
                left: 0,
                top: 0,
                width: 16,
                height: 16,
                opacity: 255,
                visible: false,
                blend: PsdBlendMode::Normal,
                rgba8: &guide,
            },
        ],
        true,
    )
    .unwrap();

    let root = tempfile::tempdir().unwrap();
    SceneDocument::new_template("PsdStage", 16)
        .save_to_path(&root.path().join("map.scene.json"))
        .unwrap();
    fs::write(root.path().join("knight.psd"), &psd).unwrap();

    // Deterministic synthetic web player template so scene_export passes on clean CI machines
    // without requiring a prebuilt target/web-dist/authored_scene bundle.
    let templates = tempfile::tempdir().unwrap();
    let web_dir = templates.path().join("web");
    fs::create_dir(&web_dir).unwrap();
    for name in [
        "index.html",
        "authored_scene.js",
        "icon-192.png",
        "icon-512.png",
        "manifest.webmanifest",
    ] {
        fs::write(web_dir.join(name), name).unwrap();
    }
    fs::write(web_dir.join("authored_scene_bg.wasm"), b"\0asm\x01\0\0\0").unwrap();

    let mut cmd = command(root.path(), "map.scene.json", true);
    cmd.env("PATINA_WEB_PLAYER", &web_dir);
    let mut c = Client::launch(cmd);

    // 1. tools/list stays compact (< 32 KiB) with zero hand-wired PSD tools.
    let tools_list = c.rpc("tools/list", json!({}));
    assert!(serde_json::to_vec(&tools_list).unwrap().len() < 32 * 1024);

    // 2. Stage layered PSD through existing sprite_import_stage and verify layers metadata.
    let stage = c.call(
        "sprite_import_stage",
        json!({"name": "knight", "paths": ["knight.psd"]}),
        true,
    );
    let source = stage["source"].as_str().unwrap().to_owned();
    assert_eq!(source, "sprites/knight/knight.sprite.json");
    assert_eq!(stage["preview"]["layer_count"], 4);
    assert_eq!(stage["preview"]["layers"][0]["key"], "Guide");
    assert_eq!(stage["preview"]["layers"][0]["visible"], false);
    assert_eq!(stage["preview"]["layers"][2]["key"], "Armor/Helmet");

    // 3. Reject unknown PSD layer key cleanly without advancing revision.
    let mut bad_def = stage["definition"].clone();
    bad_def["layout"] = json!({"kind": "psd_layers", "source": "image_0", "layers": ["Missing"]});
    c.call(
        "sprite_import_edit",
        json!({
            "source": source,
            "expected_revision": "0",
            "dry_run": false,
            "edit": {"op": "replace", "definition": bad_def}
        }),
        false,
    );

    // 4. Switch to psd_layers with named clip + hitboxes, preview, commit, undo/redo, persist.
    let mut def = stage["definition"].clone();
    def["layout"] = json!({"kind": "psd_layers", "source": "image_0", "include_hidden": false});
    def["clips"] = json!([{
        "id": "equip",
        "name": "Equip",
        "frames": [
            {"frame": "image_0@Body", "duration_ms": 120},
            {"frame": "image_0@Armor/Helmet", "duration_ms": 120}
        ]
    }]);
    let dry = c.call(
        "sprite_import_edit",
        json!({
            "source": source,
            "expected_revision": "0",
            "dry_run": true,
            "edit": {"op": "replace", "definition": def}
        }),
        true,
    );
    assert_eq!(dry["preview"]["frame_count"], 2);
    assert!(!root.path().join(&source).exists());

    c.call(
        "sprite_import_edit",
        json!({
            "source": source,
            "expected_revision": "0",
            "dry_run": false,
            "edit": {"op": "replace", "definition": def}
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
                "key": "image_0@Body",
                "rectangles": [{"id": 1, "rect": [2, 2, 12, 12], "sensor": false}]
            }
        }),
        true,
    );
    c.call(
        "sprite_import_history",
        json!({"source": source, "expected_revision": "2", "operation": "undo"}),
        true,
    );
    c.call(
        "sprite_import_history",
        json!({"source": source, "expected_revision": "3", "operation": "redo"}),
        true,
    );
    c.call(
        "sprite_import_history",
        json!({"source": source, "expected_revision": "4", "operation": "persist"}),
        true,
    );

    // 5. Place into scene, save, and verify unified web export bundles the .psd & recipe cleanly.
    c.call(
        "sprite_place",
        json!({
            "source": source,
            "sheet": "merged",
            "clip": "equip",
            "position": [64.0, 48.0],
            "expected_revision": "0",
            "dry_run": false
        }),
        true,
    );
    c.call("scene_save", json!({"expected_revision": "1"}), true);
    let exported = c.call(
        "scene_export",
        json!({"expected_revision": "1", "target": "web"}),
        true,
    );
    let files = exported["files"].as_object().unwrap();
    assert!(files.contains_key("assets/sprites/knight/knight.psd"));
    assert!(files.contains_key("assets/sprites/knight/knight.sprite.json"));
    let out_dir = root.path().join(exported["directory"].as_str().unwrap());
    assert_eq!(
        fs::read(out_dir.join("assets/sprites/knight/knight.psd")).unwrap(),
        psd
    );
}
