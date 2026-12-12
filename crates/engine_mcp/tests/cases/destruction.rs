use super::*;
use engine_scene::destruction::inspect;

const FOUR: &str = "four_pillars.structure.json";
const ONE: &str = "one_pillar.structure.json";

fn set(rev: u32, entity: &str, edits: &[(&str, Value)], dry_run: bool) -> Value {
    let edits: Vec<_> = edits
        .iter()
        .map(|(field, value)| json!({"op":"component.set","entity":entity,"component":"engine.destructible","field":field,"value":value}))
        .collect();
    json!({"expected_revision":rev.to_string(),"label":"Destructible","dry_run":dry_run,"edits":edits})
}

fn codes(findings: &Value) -> Vec<String> {
    findings
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn destructible_component_and_checks_discover_edit_validate_undo_over_stdio_and_match_studio() {
    let root = tempfile::tempdir().unwrap();
    for (name, raw) in [
        (
            FOUR,
            include_str!("../../../../testdata/destruction/four_pillars.structure.json"),
        ),
        (
            ONE,
            include_str!("../../../../testdata/destruction/one_pillar.structure.json"),
        ),
    ] {
        fs::write(root.path().join(name), raw).unwrap();
    }
    let mut baseline = SceneDocument::new_template("House", 16);
    let house = baseline.allocate_entity_id();
    let crate_id = baseline.allocate_entity_id();
    for id in [house, crate_id] {
        baseline.entities.insert(
            id,
            EntityRecord {
                id,
                prefab: None,
                components: Default::default(),
            },
        );
    }
    let path = root.path().join("map.scene.json");
    baseline.save_to_path(&path).unwrap();
    let h = house.0.to_string();

    // Discover and read without write access: the component by registration, the checks
    // as read tools.
    let mut ro = Client::new(root.path(), false);
    let tools = ro.rpc("tools/list", json!({}));
    assert!(
        tools.to_string().len() < 32768,
        "{}",
        tools.to_string().len()
    );
    let names: Vec<_> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(names.contains(&"destruction_validate".to_owned()));
    assert!(names.contains(&"destruction_report".to_owned()));
    let docs = ro.call("docs_search", json!({"query":"destruction"}), true);
    assert!(
        docs["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["component"] == "engine.destructible"),
        "{docs}"
    );
    let schema = ro.call(
        "schema_describe",
        json!({"component":"engine.destructible"}),
        true,
    );
    let fields = schema["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 3);
    assert!(
        fields[0]["schema"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("multiplayer_safe"))
    );
    assert_eq!(
        fields[2]["schema"]["x-patina-asset"],
        "destruction_structure"
    );
    let none = ro.call("destruction_validate", json!({}), true);
    assert_eq!(none["ok"], true);
    assert_eq!(none["destructibles"], 0);
    assert_eq!(
        ro.call("destruction_report", json!({"entity":h}), false)["code"],
        "not_destructible"
    );
    assert_eq!(
        ro.call("destruction_report", json!({"entity":"999999"}), false)["code"],
        "unknown_entity"
    );
    assert_eq!(
        ro.call("destruction_validate", json!({"entity":"01"}), false)["code"],
        "invalid_id"
    );
    assert_eq!(
        ro.call("destruction_validate", json!({"scene":"x"}), false)["code"],
        "invalid_arguments"
    );
    let denied = ro.call(
        "transaction_apply",
        set(0, &h, &[("preset", json!("structural"))], false),
        false,
    );
    assert_eq!(denied["code"], "permission_denied");
    drop(ro);

    let mut c = Client::new(root.path(), true);
    // Invalid values are refused before anything applies.
    c.call(
        "transaction_apply",
        set(0, &h, &[("preset", json!("everything"))], false),
        false,
    );
    c.call(
        "transaction_apply",
        set(
            0,
            &h,
            &[("structure", json!("../outside.structure.json"))],
            false,
        ),
        false,
    );
    // A dry run changes nothing.
    let make = [("preset", json!("structural")), ("structure", json!(FOUR))];
    assert_eq!(
        c.call("transaction_apply", set(0, &h, &make, true), true)["revision"],
        "0"
    );
    assert!(
        c.call("entity_get", json!({"entity":h}), true)["components"]
            .get("engine.destructible")
            .is_none()
    );
    assert_eq!(
        c.call("destruction_validate", json!({}), true)["destructibles"],
        0
    );

    // Make it destructible on four pillars: valid, with the support numbers to show for it.
    c.call("transaction_apply", set(0, &h, &make, false), true);
    let got = c.call("entity_get", json!({"entity":h}), true)["components"]["engine.destructible"]
        .clone();
    assert_eq!(got["structure"], FOUR);
    let ok = c.call("destruction_validate", json!({}), true);
    assert_eq!(
        (
            ok["ok"].clone(),
            ok["destructibles"].clone(),
            ok["errors"].clone()
        ),
        (json!(true), json!(1), json!(0)),
        "{ok}"
    );
    let report = c.call("destruction_report", json!({"entity":h}), true);
    let a = &report["structures"][0]["analysis"];
    assert_eq!(
        (&a["pieces"], &a["anchors"], &a["bonds"], &a["overloaded"]),
        (&json!(6), &json!(1), &json!(8), &json!(0)),
        "{report}"
    );
    assert_eq!(a["unsupported"], json!([]));
    assert_eq!(a["cooked_hash"].as_str().unwrap().len(), 16);
    assert!(a["weak_points"].as_array().unwrap().len() <= 8);
    assert_eq!(a["budgets_3d"]["active_bodies"], 512);
    assert_eq!(a["budgets_3d_weak"]["active_bodies"], 256);

    // One corner pillar does not hold the floor: an authoring error pointing into the file.
    c.call(
        "transaction_apply",
        set(1, &h, &[("structure", json!(ONE))], false),
        true,
    );
    let bad = c.call("destruction_validate", json!({"entity":h}), true);
    assert_eq!(bad["ok"], false);
    let f = &bad["findings"][0];
    assert_eq!(f["code"], "destruction.overloaded_at_rest", "{bad}");
    assert_eq!(f["severity"], "error");
    assert_eq!(f["entity"], h);
    assert!(
        f["path"]
            .as_str()
            .unwrap()
            .starts_with("one_pillar.structure.json#")
    );
    assert!(!f["hint"].as_str().unwrap().is_empty());

    // Undo and redo move the check with the scene.
    c.call("undo", revision(2), true);
    assert_eq!(c.call("destruction_validate", json!({}), true)["ok"], true);
    c.call("redo", revision(3), true);
    assert_eq!(c.call("destruction_validate", json!({}), true)["ok"], false);

    // A missing file and an uncooked destructible are distinct, structured findings.
    c.call(
        "transaction_apply",
        set(4, &h, &[("structure", json!("gone.structure.json"))], false),
        true,
    );
    let missing = c.call("destruction_validate", json!({}), true);
    assert_eq!(
        codes(&missing["findings"]),
        ["destruction.structure_missing"]
    );
    assert_eq!(
        missing["findings"][0]["path"],
        format!("scene/entities/{h}/components/engine.destructible/structure")
    );
    c.call(
        "transaction_apply",
        set(5, &h, &[("structure", json!(""))], false),
        true,
    );
    let uncooked = c.call("destruction_validate", json!({}), true);
    assert_eq!(codes(&uncooked["findings"]), ["destruction.not_cooked"]);
    assert_eq!(
        (&uncooked["ok"], &uncooked["warnings"]),
        (&json!(true), &json!(1))
    );
    c.call(
        "transaction_apply",
        set(6, &h, &[("structure", json!(FOUR))], false),
        true,
    );
    c.call("scene_save", revision(7), true);
    let committed = SceneDocument::load_from_path(&path).unwrap();
    let mcp_report = c.call("destruction_report", json!({}), true);
    // Exported games do not run destruction yet, so export says so instead of dropping it.
    let export = c.call(
        "scene_export",
        json!({"target":"web","expected_revision":"7","dry_run":true}),
        false,
    );
    assert!(
        export["message"]
            .as_str()
            .unwrap()
            .contains("engine.destructible"),
        "{export}"
    );

    // Studio makes the same edits through its inspector path and sees the same report.
    let mut studio = StudioState::new_with_sample();
    studio.doc = baseline;
    studio.files.project_root = Some(root.path().to_owned());
    for (field, value) in make {
        studio
            .set_entity_property(house, "engine.destructible", field, value, None)
            .unwrap();
    }
    assert_eq!(studio.doc, committed);
    let studio_report = inspect(
        studio.files.project_root.as_deref(),
        &studio.doc,
        &studio.registry,
        &studio.prefabs,
        None,
    )
    .unwrap();
    // Compared as the text an agent receives, parsed the same way.
    let studio_text = serde_json::to_string(&studio_report).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&studio_text).unwrap(),
        mcp_report["structures"]
    );
}
