use super::*;
#[test]
fn menu_semantics_ime_caption_navigation_and_palette_are_shared_with_studio() {
    let tmp = tempfile::tempdir().unwrap();
    initial()
        .save_to_path(&tmp.path().join("map.scene.json"))
        .unwrap();
    let menu: Value =
        serde_json::from_str(include_str!("../../../../testdata/accessibility/menu.json")).unwrap();
    let mut c = Client::new(tmp.path(), true);
    let schema = c.call("scene_properties", json!({}), true);
    assert!(
        schema["fields"].as_array().unwrap().iter().any(
            |f| f["key"] == "accessible_menu" && f["schema"]["properties"]["pages"].is_object()
        )
    );
    let tx = |m: &Value, preview: bool| json!({"label":"Harbor office menu","expected_revision":"0","dry_run":preview,"edits":[{"op":"scene.property.set","field":"accessible_menu","value":m}]});
    let mut invalid = menu.clone();
    invalid["pages"]["ferry"]["items"][0]["text"] = json!("");
    assert_eq!(
        c.call("transaction_apply", tx(&invalid, true), false)["code"],
        "invalid_edit"
    );
    c.call("transaction_apply", tx(&menu, true), true);
    assert_eq!(
        c.call("ui_accessibility", json!({}), false)["code"],
        "ui_accessibility_error"
    );
    c.call("transaction_apply", tx(&menu, false), true);
    let mut studio = StudioState::new_with_sample();
    studio.doc = initial();
    studio
        .set_scene_property("accessible_menu", Some(menu))
        .unwrap();
    let inspect = json!({"reduced_motion":true,"text_scale":2,"actions":[{"target":"name","input":{"action":"focus"}},{"target":"name","input":{"action":"preedit","text":"か"}},{"target":"name","input":{"action":"commit","text":"海"}}]});
    let actual = c.call("ui_accessibility", inspect.clone(), true);
    let shared = engine_ui::accessibility::menu::preview(
        serde_json::from_value(studio.doc.properties["accessible_menu"].clone()).unwrap(),
        &serde_json::from_value::<Vec<_>>(inspect["actions"].clone()).unwrap(),
        &engine_ui::UiSettings {
            reduced_motion: true,
            text_scale: 2,
            ..Default::default()
        },
    )
    .unwrap();
    let mut wire = actual.clone();
    let mut reference = shared;
    let ratio = |v: &mut Value| {
        v.as_object_mut()
            .unwrap()
            .remove("contrast_ratio")
            .unwrap()
            .as_f64()
            .unwrap()
    };
    assert!((ratio(&mut wire) - ratio(&mut reference)).abs() < 1e-12);
    assert_eq!(wire, reference);
    assert_eq!(actual["missing_control_labels"], json!([]));
    assert_eq!(actual["normal_text_contrast_pass"], true);
    assert_eq!(actual["button_flash_allowed"], false);
    assert!(
        actual["tree"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["role"] == "text_input" && n["value"] == "Ari海")
    );
    let next = c.call(
        "ui_accessibility",
        json!({"actions":[{"target":"speak","input":{"action":"activate"}}]}),
        true,
    );
    assert_eq!(next["page"], "ferry");
    assert!(
        next["tree"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["role"] == "status" && n["label"] == "Harbor bell: Two bells ring.")
    );
    c.call("undo", revision(1), true);
    assert_eq!(
        c.call("ui_accessibility", json!({}), false)["code"],
        "ui_accessibility_error"
    );
}
