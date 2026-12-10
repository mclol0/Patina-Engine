use super::*;
#[test]
fn exported_clip_ids_fixed_events_and_graph_edits_are_shared_over_stdio() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    for (name, data) in [
        (
            "map.scene.json",
            include_bytes!("../../../../testdata/animator/courier.scene.json").as_slice(),
        ),
        (
            "courier.sprite.json",
            include_bytes!("../../../../testdata/animator/courier.sprite.json").as_slice(),
        ),
        (
            "courier.png",
            include_bytes!("../../../../testdata/animator/courier.png").as_slice(),
        ),
    ] {
        fs::write(root.join(name), data).unwrap();
    }
    let mut studio = StudioState::new_with_sample();
    studio.doc = SceneDocument::load_from_path(&root.join("map.scene.json")).unwrap();
    let mut c = Client::new(root, true);
    let schema = c.call(
        "schema_describe",
        json!({"component":"engine.animator"}),
        true,
    );
    assert!(
        schema["fields"][0]["schema"]["properties"]["states"]["additionalProperties"].is_object()
    );
    let props = c.call("entity_get", json!({"entity":"1"}), true);
    let original = props["components"]["engine.animator"]["definition"].clone();
    let sample =
        json!({"entity":"1","ticks":17,"inputs":[{"tick":2,"parameter":"wave","value":"fire"}]});
    let before = c.call("animator_sample", sample.clone(), true);
    let image=c.rpc("tools/call",json!({"name":"animator_sample","arguments":{"entity":"1","ticks":17,"image":true,"region":[0,0,24,28]}}));
    let frame = &image["result"]["content"][1];
    assert_eq!(frame["mimeType"], "image/png");
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(frame["data"].as_str().unwrap())
        .unwrap();
    let reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    assert_eq!((reader.info().width, reader.info().height), (24, 28));

    assert_eq!(before["sample"]["state"]["state"], "signal");
    assert_eq!(before["sample"]["clip"], "Signal");
    assert!(
        before["sample"]["signals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["tick"] == 15 && e["names"] == json!(["flag_up"]))
    );
    let mut definition = original.clone();
    definition["transitions"][0]["min_ticks"] = json!(40);
    let mut edit = json!({"label":"Hold idle before signaling","expected_revision":"0","dry_run":true,"edits":[{"op":"component.set","entity":"1","component":"engine.animator","field":"definition","value":definition}]});
    let mut invalid = edit.clone();
    invalid["edits"][0]["value"]["initial"] = json!("missing");
    c.call("transaction_apply", invalid, false);
    c.call("transaction_apply", edit.clone(), true);
    assert_eq!(c.call("animator_sample", sample.clone(), true), before);
    edit["dry_run"] = json!(false);
    c.call("transaction_apply", edit, true);
    studio
        .set_entity_property(
            SceneEntityId(1),
            "engine.animator",
            "definition",
            definition.clone(),
            None,
        )
        .unwrap();
    let mut draft = sample.clone();
    draft["definition"] = original.clone();
    assert_eq!(c.call("animator_sample", draft, true), before);
    let after = c.call("animator_sample", sample.clone(), true);
    assert_eq!(after["sample"]["state"]["state"], "idle");
    assert_ne!(
        before["sample"]["pixels_sha256"],
        after["sample"]["pixels_sha256"]
    );
    c.call("undo", revision(1), true);
    assert_eq!(c.call("animator_sample", sample.clone(), true), before);
    c.call("redo", revision(2), true);
    c.call("scene_save", revision(3), true);
    assert_eq!(
        SceneDocument::load_from_path(&root.join("map.scene.json")).unwrap(),
        studio.doc
    );
    assert_eq!(c.call("animator_sample", sample, true), after);
    c.call(
        "animator_sample",
        json!({"entity":"1","ticks":12,"inputs":[{"tick":1,"parameter":"wave","value":true}]}),
        false,
    );
}
