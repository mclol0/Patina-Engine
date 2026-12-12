//! A material file an entity's `engine.material2d` names that export refuses, because it does
//! not parse as a material definition or does not validate, is reported by `scene_validate` and
//! Studio's Problems list alike, judged by export's own check
//! (`engine_sprite::project::export::material_definition`), with a stable code, the entity and
//! the material. Validation reports only, and refuses and writes nothing.
use super::meadowbrook::open;
use super::rename_prefab_references::{KIT, MAIN, with_prefabs};
use super::uncompilable_script::{export_error, mcp_problems, studio, studio_problems};
use engine_scene::SceneEntityId;
use engine_scene::material::project::MaterialEdit;
use engine_scene::preview::{ASSET_MISSING, MATERIAL_INVALID};
use serde_json::{Value, json};
use std::path::Path;

const INK: &str = "materials/ink.material.json";
const WATER: &str = include_str!("../../../../testdata/materials/water.material.json");
const SHADER: &str = include_str!("../../../../testdata/materials/water.wgsl");

fn edit_json(root: &Path, rel: &str, edit: impl FnOnce(&mut Value)) {
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
    edit(&mut v);
    std::fs::write(root.join(rel), serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

fn binding(material: &str) -> Value {
    json!({"material": material, "overrides": {}})
}

/// The water material with `patch`'s fields set, as text.
fn water(patch: Value) -> String {
    let mut v: Value = serde_json::from_str(WATER).unwrap();
    for (k, x) in patch.as_object().unwrap() {
        v[k] = x.clone();
    }
    serde_json::to_string_pretty(&v).unwrap()
}

/// The item 68 fixture with the water shader, `INK` holding `bytes`, and the spawn (#3) and
/// signpost (#4) both bound to it.
fn with_material(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let (project, root) = with_prefabs();
    std::fs::write(root.join("water.wgsl"), SHADER).unwrap();
    std::fs::create_dir_all(root.join("materials")).unwrap();
    std::fs::write(root.join(INK), bytes).unwrap();
    edit_json(&root, MAIN, |m| {
        m["entities"]["3"]["components"]["engine.material2d"] = binding(INK);
        m["entities"]["4"]["components"]["engine.material2d"] = binding(INK);
    });
    (project, root)
}

/// The message validation gives entity `id` for a material export refuses for `reason`.
fn message(id: u64, reason: &str) -> String {
    format!(
        "Entity #{id}'s material `{INK}` is not a material export accepts ({reason}), so export refuses this map. Fix the file, or choose another material in the Inspector."
    )
}

/// The invalid-material problems among `problems`, as (entity, material, message).
fn invalid(problems: &[Value]) -> Vec<(String, String, String)> {
    problems
        .iter()
        .filter(|p| p["code"] == MATERIAL_INVALID)
        .map(|p| {
            assert_eq!(
                (&p["severity"], &p["asset_kind"]),
                (&json!("error"), &json!("material"))
            );
            (
                p["entity"].as_str().unwrap().to_owned(),
                p["asset_ref"].as_str().unwrap().to_owned(),
                p["message"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Every way a material file fails export's check, parsing or validating, is reported once on
/// each entity that names it, word for word alike in both hosts, with export's own reason; and
/// export refuses it exactly as before.
#[test]
fn every_refused_definition_is_reported_alike_with_exports_reason() {
    let cases: [(&str, Vec<u8>, &str); 10] = [
        ("syntax", b"{ not json".to_vec(), "key must be a string at line 1 column 3"),
        (
            "unknown field",
            water(json!({"colour": 1})).into_bytes(),
            "unknown field `colour`",
        ),
        (
            "missing field",
            br#"{"id": "ink", "shader": "water.wgsl"}"#.to_vec(),
            "missing field `stage`",
        ),
        (
            "unknown stage",
            water(json!({"stage": "sideways"})).into_bytes(),
            "unknown variant `sideways`",
        ),
        (
            "not UTF-8",
            b"{\"id\": \"ink\xff\", \"shader\": \"water.wgsl\", \"stage\": \"surface\"}".to_vec(),
            "invalid unicode code point",
        ),
        (
            "bad ID",
            water(json!({"id": "1water"})).into_bytes(),
            "expected an ASCII material ID starting with a letter",
        ),
        (
            "bad shader path",
            water(json!({"shader": "water.txt"})).into_bytes(),
            "expected a relative WGSL asset path",
        ),
        (
            "repeated binding",
            water(json!({"uniforms": [{"name": "a", "default": 1.0}, {"name": "a", "default": 2.0}]}))
                .into_bytes(),
            "invalid or repeated material binding \"a\"",
        ),
        (
            "too many uniforms",
            water(json!({"uniforms": [
                {"name": "a", "default": [1.0, 2.0, 3.0, 4.0]},
                {"name": "b", "default": [1.0, 2.0, 3.0, 4.0]},
                {"name": "c", "default": 1.0}]}))
            .into_bytes(),
            "material uniforms exceed two aligned vec4s",
        ),
        (
            "non-finite default",
            br#"{"id": "ink", "shader": "water.wgsl", "stage": "surface", "uniforms": [{"name": "a", "default": 1e39}]}"#.to_vec(),
            "non-finite default for a",
        ),
    ];
    for (kind, bytes, expected) in cases {
        let (_p, root) = with_material(&bytes);
        let mut c = open(&root, true);
        let refused = export_error(&mut c).unwrap_or_else(|| panic!("{kind}: export accepts it"));
        let reason = refused
            .strip_prefix(&format!("{INK}: "))
            .unwrap_or_else(|| panic!("{kind}: export's words changed: {refused}"));
        assert!(reason.contains(expected), "{kind}: {reason}");
        let mcp = mcp_problems(&mut c);
        assert_eq!(
            invalid(&mcp),
            [
                ("3".to_owned(), INK.to_owned(), message(3, reason)),
                ("4".to_owned(), INK.to_owned(), message(4, reason)),
            ],
            "{kind}"
        );
        assert_eq!(mcp.len(), 2, "{kind}: nothing else: {mcp:?}");
        assert_eq!(
            studio_problems(&studio(&root)),
            mcp,
            "{kind}: word for word"
        );
    }
}

/// A material named by the kit prefab file, or by an instance's own binding, is reported on the
/// instance (#12), alike.
#[test]
fn prefab_and_instance_bindings_are_judged_alike() {
    let bad = water(json!({"id": "1water"}));
    for in_prefab in [true, false] {
        let (_p, root) = with_prefabs();
        std::fs::write(root.join("water.wgsl"), SHADER).unwrap();
        std::fs::create_dir_all(root.join("materials")).unwrap();
        std::fs::write(root.join(INK), &bad).unwrap();
        if in_prefab {
            edit_json(&root, KIT, |k| {
                k["components"]["engine.material2d"] = binding(INK);
            });
        } else {
            edit_json(&root, MAIN, |m| {
                m["entities"]["12"]["components"]["engine.material2d"] = binding(INK);
            });
        }
        let mut c = open(&root, true);
        let mcp = mcp_problems(&mut c);
        let reason = "expected an ASCII material ID starting with a letter";
        assert_eq!(
            invalid(&mcp),
            [("12".to_owned(), INK.to_owned(), message(12, reason))],
            "in prefab: {in_prefab}"
        );
        assert_eq!(mcp.len(), 1);
        assert_eq!(studio_problems(&studio(&root)), mcp);
        assert_eq!(export_error(&mut c), Some(format!("{INK}: {reason}")));
    }
}

/// A valid material and an empty binding stay clean, and export accepts them; a missing material
/// keeps its one missing-file problem.
#[test]
fn valid_empty_and_missing_materials_are_reported_as_before() {
    let (_p, root) = with_material(WATER.as_bytes());
    edit_json(&root, MAIN, |m| {
        m["entities"]["4"]["components"]["engine.material2d"] = binding("");
    });
    let mut c = open(&root, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(studio_problems(&studio(&root)), Vec::<Value>::new());
    assert_eq!(export_error(&mut c), None);
    drop(c);

    std::fs::remove_file(root.join(INK)).unwrap();
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    let codes: Vec<_> = mcp
        .iter()
        .map(|p| (p["entity"].clone(), p["code"].clone()))
        .collect();
    assert_eq!(codes, [(json!("3"), json!(ASSET_MISSING))]);
    assert_eq!(studio_problems(&studio(&root)), mcp);
}

/// Validation judges the file export reads: an unsaved fix held in a material draft (MCP's
/// `material_edit`, Studio's Material Editor) does not clear it, and saving the fix clears both
/// hosts, after which export accepts the map.
#[test]
fn saving_the_fixed_definition_clears_both_hosts() {
    let fixed: Value = serde_json::from_str(WATER).unwrap();
    let edit = json!({"op": "material.replace", "definition": fixed});

    let (_p, root) = with_material(water(json!({"id": "1water"})).as_bytes());
    let mut c = open(&root, true);
    c.call(
        "material_edit",
        json!({"path": INK, "expected_revision": "0", "dry_run": false, "edit": edit}),
        true,
    );
    assert_eq!(
        invalid(&mcp_problems(&mut c)).len(),
        2,
        "an unsaved fix is not exported"
    );
    c.call(
        "material_persist",
        json!({"path": INK, "expected_revision": "1"}),
        true,
    );
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(export_error(&mut c), None);
    drop(c);

    let (_q, root) = with_material(water(json!({"id": "1water"})).as_bytes());
    let mut s = studio(&root);
    let draft = s.material_drafts.open(&root, INK).unwrap();
    let edit: MaterialEdit = serde_json::from_value(edit).unwrap();
    draft.edit_at(0, edit, false).unwrap();
    s.refresh_validation();
    assert_eq!(invalid(&studio_problems(&s)).len(), 2);
    s.material_drafts
        .get_mut(&root, INK)
        .unwrap()
        .persist(1)
        .unwrap();
    s.refresh_validation();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
}

/// Validating a map with a refused material changes no file, and both hosts still save it.
#[test]
fn a_refused_material_refuses_nothing_else() {
    let (_p, root) = with_material(b"{ not json");
    let before = (
        std::fs::read(root.join(MAIN)).unwrap(),
        std::fs::read(root.join(INK)).unwrap(),
    );
    let mut c = open(&root, true);
    let first = c.call("scene_validate", json!({}), true);
    assert_eq!(c.call("scene_validate", json!({}), true), first);
    assert_eq!(first["revision"], "0");
    let after = (
        std::fs::read(root.join(MAIN)).unwrap(),
        std::fs::read(root.join(INK)).unwrap(),
    );
    assert_eq!(after, before);
    c.call("scene_save", json!({"expected_revision": "0"}), true);
    drop(c);
    let mut s = studio(&root);
    s.set_entity_property(
        SceneEntityId(2),
        "sample.npc",
        "display_name",
        json!("Rowan the Guide"),
        None,
    )
    .unwrap();
    s.save_scene().unwrap();
    assert_eq!(invalid(&studio_problems(&s)).len(), 2);
    assert_eq!(std::fs::read(root.join(INK)).unwrap(), before.1);
}
