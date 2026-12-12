//! A shader or texture that a material export accepts names, and that the project lacks, is
//! reported by `scene_validate` and Studio's Problems list alike, found as export's preflight
//! finds files (`export::material_files`, `export::asset_is_file`), with a stable code, the
//! entity, the missing file and the material. Validation reports only, and refuses and writes
//! nothing.
use super::meadowbrook::open;
use super::rename_prefab_references::{KIT, MAIN, with_prefabs};
use super::uncompilable_script::{export_error, mcp_problems, studio, studio_problems};
use engine_scene::SceneEntityId;
use engine_scene::material::project::MaterialEdit;
use engine_scene::preview::{ASSET_MISSING, MATERIAL_FILE_MISSING, MATERIAL_INVALID};
use serde_json::{Value, json};
use std::path::Path;

const INK: &str = "materials/ink.material.json";
const SHADER_PATH: &str = "water.wgsl";
const NOISE: &str = "art/noise.png";
const WATER: &str = include_str!("../../../../testdata/materials/water.material.json");
const SHADER: &str = include_str!("../../../../testdata/materials/water.wgsl");

fn edit_json(root: &Path, rel: &str, edit: impl FnOnce(&mut Value)) {
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
    edit(&mut v);
    std::fs::write(root.join(rel), serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

fn binding() -> Value {
    json!({"material": INK, "overrides": {}})
}

/// The water material, with `textures`.
fn water(textures: Value) -> Value {
    let mut def: Value = serde_json::from_str(WATER).unwrap();
    def["textures"] = textures;
    def
}

/// The item 68 fixture with `INK` holding `def`, its shader and noise texture present, and the
/// spawn (#3) and signpost (#4) bound to it.
fn with_material(def: &Value) -> (tempfile::TempDir, std::path::PathBuf) {
    let (project, root) = with_prefabs();
    std::fs::write(root.join(SHADER_PATH), SHADER).unwrap();
    std::fs::create_dir_all(root.join("art")).unwrap();
    std::fs::write(root.join(NOISE), b"noise").unwrap();
    std::fs::create_dir_all(root.join("materials")).unwrap();
    std::fs::write(root.join(INK), serde_json::to_string_pretty(def).unwrap()).unwrap();
    edit_json(&root, MAIN, |m| {
        m["entities"]["3"]["components"]["engine.material2d"] = binding();
        m["entities"]["4"]["components"]["engine.material2d"] = binding();
    });
    (project, root)
}

fn noise() -> Value {
    json!([{"name": "noise", "path": NOISE}])
}

/// The message validation gives entity `id` for `kind` `file` that `INK` names.
fn message(id: u64, kind: &str, file: &str) -> String {
    format!(
        "Entity #{id}'s material `{INK}` names a {kind} `{file}` that is missing, so export refuses this map. Restore the file, or fix the material."
    )
}

/// One expected problem, as `scene_validate` reports it.
fn problem(id: u64, kind: &str, file: &str) -> Value {
    json!({
        "severity": "error",
        "message": message(id, kind, file),
        "entity": id.to_string(),
        "asset_ref": file,
        "code": MATERIAL_FILE_MISSING,
        "asset_kind": kind,
        "material": INK,
    })
}

/// What preflight and export refuse with, unchanged.
fn refusal(file: &str) -> String {
    format!("missing or invalid sprite file: {file}")
}

fn export_for_real(c: &mut super::Client) -> Option<String> {
    let out = c.rpc(
        "tools/call",
        json!({"name": "scene_export", "arguments":
            {"expected_revision": "0", "target": "web", "dry_run": false}}),
    );
    out["result"]["structuredContent"]["message"]
        .as_str()
        .map(str::to_owned)
}

/// A case: its name, the material, the files removed, the (kind, file) problems expected on
/// each entity, and the file preflight refuses.
type Case = (
    &'static str,
    Value,
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
    &'static str,
);

/// A missing shader, a missing texture, or both, are reported once on each entity whose
/// material names them, word for word alike in both hosts with the file and the material; a
/// texture named by two bindings is reported once per entity. Preflight and export refuse
/// them exactly as before.
#[test]
fn every_missing_shader_and_texture_is_reported_alike() {
    let both_bindings = json!([{"name": "noise", "path": NOISE}, {"name": "grain", "path": NOISE}]);
    let cases: [Case; 4] = [
        (
            "shader",
            water(noise()),
            &[SHADER_PATH],
            &[("shader", SHADER_PATH)],
            SHADER_PATH,
        ),
        (
            "texture",
            water(noise()),
            &[NOISE],
            &[("texture", NOISE)],
            NOISE,
        ),
        (
            "both",
            water(noise()),
            &[SHADER_PATH, NOISE],
            &[("shader", SHADER_PATH), ("texture", NOISE)],
            NOISE,
        ),
        (
            "texture twice",
            water(both_bindings),
            &[NOISE],
            &[("texture", NOISE)],
            NOISE,
        ),
    ];
    for (name, def, removed, missing, refused) in cases {
        let (_p, root) = with_material(&def);
        for file in removed {
            std::fs::remove_file(root.join(file)).unwrap();
        }
        let mut c = open(&root, true);
        let expected: Vec<Value> = [3, 4]
            .iter()
            .flat_map(|&id| {
                missing
                    .iter()
                    .map(move |(kind, file)| problem(id, kind, file))
            })
            .collect();
        let mcp = mcp_problems(&mut c);
        assert_eq!(mcp, expected, "{name}");
        assert_eq!(
            studio_problems(&studio(&root)),
            mcp,
            "{name}: word for word"
        );
        assert_eq!(
            export_error(&mut c),
            Some(refusal(refused)),
            "{name}: preflight"
        );
        assert_eq!(
            export_for_real(&mut c),
            Some(refusal(refused)),
            "{name}: export"
        );
    }
}

/// A material named by the kit prefab file, or by an instance's own binding, is judged on the
/// instance (#12), alike.
#[test]
fn prefab_and_instance_bindings_are_judged_alike() {
    for in_prefab in [true, false] {
        let (_p, root) = with_material(&water(noise()));
        edit_json(&root, MAIN, |m| {
            for id in ["3", "4"] {
                m["entities"][id]["components"]
                    .as_object_mut()
                    .unwrap()
                    .remove("engine.material2d");
            }
            if !in_prefab {
                m["entities"]["12"]["components"]["engine.material2d"] = binding();
            }
        });
        if in_prefab {
            edit_json(&root, KIT, |k| {
                k["components"]["engine.material2d"] = binding();
            });
        }
        std::fs::remove_file(root.join(SHADER_PATH)).unwrap();
        let mut c = open(&root, true);
        let mcp = mcp_problems(&mut c);
        assert_eq!(
            mcp,
            [problem(12, "shader", SHADER_PATH)],
            "in prefab: {in_prefab}"
        );
        assert_eq!(studio_problems(&studio(&root)), mcp);
        assert_eq!(export_error(&mut c), Some(refusal(SHADER_PATH)));
    }
}

/// A valid material, with or without textures, stays clean; a missing or refused material keeps
/// its one problem, without its files being judged; and a file a component names itself is
/// reported once, as that component's missing file.
#[test]
fn nothing_is_reported_twice_or_without_cause() {
    for def in [water(noise()), water(json!([]))] {
        let (_p, root) = with_material(&def);
        let mut c = open(&root, true);
        assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
        assert_eq!(studio_problems(&studio(&root)), Vec::<Value>::new());
        assert_eq!(export_error(&mut c), None);
    }

    let codes = |problems: &[Value]| -> Vec<(Value, Value)> {
        problems
            .iter()
            .map(|p| (p["entity"].clone(), p["code"].clone()))
            .collect()
    };
    let (_p, root) = with_material(&water(noise()));
    std::fs::remove_file(root.join(INK)).unwrap();
    std::fs::remove_file(root.join(SHADER_PATH)).unwrap();
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(
        codes(&mcp),
        [
            (json!("3"), json!(ASSET_MISSING)),
            (json!("4"), json!(ASSET_MISSING))
        ]
    );
    assert_eq!(studio_problems(&studio(&root)), mcp);
    drop(c);

    let mut refused = water(noise());
    refused["id"] = json!("1water");
    let (_q, root) = with_material(&refused);
    std::fs::remove_file(root.join(SHADER_PATH)).unwrap();
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(
        codes(&mcp),
        [
            (json!("3"), json!(MATERIAL_INVALID)),
            (json!("4"), json!(MATERIAL_INVALID))
        ]
    );
    assert_eq!(studio_problems(&studio(&root)), mcp);
    drop(c);

    // The signpost's particle image is the material's missing texture: one problem, the
    // particle's, as item 72 reports it.
    let (_r, root) = with_material(&water(noise()));
    std::fs::remove_file(root.join(NOISE)).unwrap();
    let s = engine_editor::StudioState::new_with_sample();
    let mut particle = (s
        .registry
        .get("engine.particle_emitter_2d")
        .unwrap()
        .default_json)();
    particle["image"] = json!(NOISE);
    edit_json(&root, MAIN, |m| {
        m["entities"]["4"]["components"]["engine.particle_emitter_2d"] = particle;
    });
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(
        codes(&mcp),
        [
            (json!("3"), json!(MATERIAL_FILE_MISSING)),
            (json!("4"), json!(ASSET_MISSING))
        ]
    );
    assert_eq!(studio_problems(&studio(&root)), mcp);
}

/// Restoring the file clears both hosts, and export then accepts the map.
#[test]
fn restoring_the_file_clears_both_hosts() {
    let (_p, root) = with_material(&water(noise()));
    std::fs::remove_file(root.join(NOISE)).unwrap();
    let mut c = open(&root, true);
    let mut s = studio(&root);
    assert_eq!(mcp_problems(&mut c).len(), 2);
    assert_eq!(studio_problems(&s).len(), 2);
    std::fs::write(root.join(NOISE), b"noise").unwrap();
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    s.refresh_validation();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    assert_eq!(export_error(&mut c), None);
}

/// Validation judges the material file export reads: an unsaved draft pointing the material at
/// a shader that exists (MCP's `material_edit`, Studio's Material Editor) does not clear it,
/// and saving the draft clears both hosts.
#[test]
fn a_held_draft_is_judged_as_export_judges_it() {
    let mut moved = water(noise());
    moved["shader"] = json!("shaders/gone.wgsl");
    let mut fixed = water(noise());
    fixed["shader"] = json!(SHADER_PATH);
    let edit = json!({"op": "material.replace", "definition": fixed});

    let (_p, root) = with_material(&moved);
    let mut c = open(&root, true);
    let gone = [
        problem(3, "shader", "shaders/gone.wgsl"),
        problem(4, "shader", "shaders/gone.wgsl"),
    ];
    assert_eq!(mcp_problems(&mut c), gone);
    c.call(
        "material_edit",
        json!({"path": INK, "expected_revision": "0", "dry_run": false, "edit": edit}),
        true,
    );
    assert_eq!(
        mcp_problems(&mut c),
        gone,
        "an unsaved draft is not exported"
    );
    c.call(
        "material_persist",
        json!({"path": INK, "expected_revision": "1"}),
        true,
    );
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    drop(c);

    let (_q, root) = with_material(&moved);
    let mut s = studio(&root);
    let edit: MaterialEdit = serde_json::from_value(edit).unwrap();
    s.material_drafts
        .open(&root, INK)
        .unwrap()
        .edit_at(0, edit, false)
        .unwrap();
    s.refresh_validation();
    assert_eq!(studio_problems(&s), gone);
    s.material_drafts
        .get_mut(&root, INK)
        .unwrap()
        .persist(1)
        .unwrap();
    s.refresh_validation();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
}

/// Validating a map whose material's shader is missing changes no file, and both hosts save it.
#[test]
fn a_missing_material_file_refuses_nothing_else() {
    let (_p, root) = with_material(&water(noise()));
    std::fs::remove_file(root.join(SHADER_PATH)).unwrap();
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
    assert!(!root.join(SHADER_PATH).exists());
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
    assert_eq!(studio_problems(&s).len(), 2);
}
