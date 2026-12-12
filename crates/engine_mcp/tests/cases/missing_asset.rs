//! `scene_validate` and Studio's Problems list report a file an entity's component names and
//! export reads (a material, a sound, a particle, rig or terrain image) that the project lacks,
//! alike, with a stable code, the entity, the path and the kind. Validation finds files as export
//! does, reports only, and refuses and writes nothing.
use super::meadowbrook::open;
use super::rename_prefab_references::{GUIDE, KIT, MAIN, with_prefabs};
use super::uncompilable_script::{export_error, mcp_problems, studio, studio_problems};
use engine_editor::StudioState;
use engine_scene::SceneEntityId;
use engine_scene::preview::{ASSET_MISSING, SCRIPT_MISSING};
use serde_json::{Value, json};
use std::path::Path;

const BELL: &str = "audio/bell.ogg";
const INK: &str = "materials/ink.material.json";
const SPARK: &str = "fx/spark.png";

/// `id`'s default value with `patch`'s fields set.
fn component(id: &str, patch: Value) -> Value {
    let s = StudioState::new_with_sample();
    let mut v = (s.registry.get(id).unwrap().default_json)();
    for (k, x) in patch.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn edit_json(root: &Path, rel: &str, edit: impl FnOnce(&mut Value)) {
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
    edit(&mut v);
    std::fs::write(root.join(rel), serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

fn put(root: &Path, entity: &str, name: &str, value: Value) {
    edit_json(root, MAIN, |map| {
        map["entities"][entity]["components"][name] = value
    });
}

fn sound(path: &str) -> Value {
    component("engine.audio_emitter_2d", json!({"sound": path}))
}

/// Meadowbrook with a missing sound on Rowan (#2), a missing material on the spawn (#3), a
/// missing particle image on the signpost (#4), and a missing sound in the kit prefab, which
/// its instance (#12) takes.
fn with_missing_files() -> (tempfile::TempDir, std::path::PathBuf) {
    let (project, root) = with_prefabs();
    put(&root, "2", "engine.audio_emitter_2d", sound(BELL));
    put(
        &root,
        "3",
        "engine.material2d",
        json!({"material": INK, "overrides": {}}),
    );
    put(
        &root,
        "4",
        "engine.particle_emitter_2d",
        component("engine.particle_emitter_2d", json!({"image": SPARK})),
    );
    edit_json(&root, KIT, |kit| {
        kit["components"]["engine.audio_emitter_2d"] = sound("audio/kit.ogg");
    });
    (project, root)
}

/// The missing-file problems among `problems`, as (entity, path, kind).
fn missing(problems: &[Value]) -> Vec<(String, String, String)> {
    problems
        .iter()
        .filter(|p| p["code"] == ASSET_MISSING)
        .map(|p| {
            assert_eq!(p["severity"], "error", "{p}");
            (
                p["entity"].as_str().unwrap().to_owned(),
                p["asset_ref"].as_str().unwrap().to_owned(),
                p["asset_kind"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn found(list: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    list.iter()
        .map(|(e, p, k)| ((*e).to_owned(), (*p).to_owned(), (*k).to_owned()))
        .collect()
}

/// Each missing file is reported on its entity with its kind, word for word alike in both
/// hosts, and export refuses each one. Studio's Play does not read these files, so it starts.
#[test]
fn every_missing_file_is_reported_alike_with_its_kind() {
    let (_p, root) = with_missing_files();
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(
        missing(&mcp),
        found(&[
            ("2", BELL, "audio"),
            ("3", INK, "material"),
            ("4", SPARK, "image"),
            ("12", "audio/kit.ogg", "audio"),
        ])
    );
    assert_eq!(mcp.len(), 4, "{mcp:?}");
    assert_eq!(
        mcp[0]["message"],
        "Entity #2's sound `audio/bell.ogg` is missing, so export refuses this map. Restore the file, or choose another in the Inspector."
    );
    let mut s = studio(&root);
    assert_eq!(studio_problems(&s), mcp, "the same problems, word for word");
    s.start_play().unwrap();
    s.stop_play();
    drop(s);
    let export = export_error(&mut c).unwrap();
    assert!(export.contains(BELL), "{export}");
}

/// Export refuses each kind on its own, and validation names the same file.
#[test]
fn validation_names_the_file_export_refuses() {
    for (entity, name, path) in [
        ("2", "engine.audio_emitter_2d", BELL),
        ("3", "engine.material2d", INK),
        ("4", "engine.particle_emitter_2d", SPARK),
    ] {
        let (_p, root) = with_prefabs();
        let value = match name {
            "engine.material2d" => json!({"material": INK, "overrides": {}}),
            "engine.audio_emitter_2d" => sound(BELL),
            _ => component(name, json!({"image": SPARK})),
        };
        put(&root, entity, name, value);
        let mut c = open(&root, true);
        let mcp = mcp_problems(&mut c);
        assert_eq!(missing(&mcp).len(), 1, "{name}: {mcp:?}");
        assert_eq!(mcp[0]["asset_ref"], path);
        let export = export_error(&mut c).unwrap();
        assert!(export.contains(path), "{name}: {export}");
    }
}

/// A rig's images (each once, however many slot variants use it) and a terrain's fill and cap
/// images take the same check, and a file two of one entity's components name is reported once.
#[test]
fn rig_and_terrain_images_are_reported_once_each() {
    let (_p, root) = with_prefabs();
    let mut rig = serde_json::to_value(engine_core::Rig2dConfig::sample_puppet()).unwrap();
    rig["meshes"][0]["image"] = json!("art/cloak.png");
    let slot = rig["slots"]
        .as_array()
        .unwrap()
        .iter()
        .position(|s| !s["variants"].as_object().unwrap().is_empty())
        .unwrap();
    for (_, variant) in rig["slots"][slot]["variants"].as_object_mut().unwrap() {
        variant["image"] = json!("art/lantern.png");
    }
    put(&root, "5", "engine.rig_2d", json!({"settings": rig}));
    let mut hill = serde_json::to_value(engine_core::SplineTerrain2dConfig::sample_hill()).unwrap();
    hill["fill_image"] = json!("art/soil.png");
    hill["cap_image"] = json!("art/grass.png");
    put(
        &root,
        "6",
        "engine.spline_terrain_2d",
        json!({"settings": hill}),
    );
    put(
        &root,
        "6",
        "engine.particle_emitter_2d",
        component(
            "engine.particle_emitter_2d",
            json!({"image": "art/soil.png"}),
        ),
    );
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(
        missing(&mcp),
        found(&[
            ("5", "art/cloak.png", "image"),
            ("5", "art/lantern.png", "image"),
            ("6", "art/soil.png", "image"),
            ("6", "art/grass.png", "image"),
        ])
    );
    let mut s = studio(&root);
    assert_eq!(studio_problems(&s), mcp);
    s.start_play().unwrap();
    s.stop_play();
    drop(s);
    assert!(export_error(&mut c).unwrap().contains("art/cloak.png"));
}

/// Several entities sharing one missing file each get one problem, and restoring the file
/// clears them all in both hosts.
#[test]
fn restoring_a_shared_missing_file_clears_every_problem() {
    let (_p, root) = with_prefabs();
    put(&root, "2", "engine.audio_emitter_2d", sound(BELL));
    put(&root, "3", "engine.audio_emitter_2d", sound(BELL));
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(
        missing(&mcp),
        found(&[("2", BELL, "audio"), ("3", BELL, "audio")])
    );
    let mut s = studio(&root);
    assert_eq!(studio_problems(&s), mcp);
    std::fs::create_dir_all(root.join("audio")).unwrap();
    std::fs::write(root.join(BELL), b"OggS").unwrap();
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    s.refresh_validation();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    drop(s);
    assert_eq!(export_error(&mut c), None, "export reads it now");
}

/// Present files and empty paths stay clean; an outside-project path and a missing script
/// keep exactly their one existing problem.
#[test]
fn nothing_is_reported_twice_or_without_cause() {
    let (_p, root) = with_prefabs();
    std::fs::create_dir_all(root.join("audio")).unwrap();
    std::fs::write(root.join(BELL), b"OggS").unwrap();
    put(&root, "2", "engine.audio_emitter_2d", sound(BELL));
    put(&root, "3", "engine.audio_emitter_2d", sound(""));
    put(
        &root,
        "4",
        "engine.material2d",
        json!({"material": "", "overrides": {}}),
    );
    let mut c = open(&root, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(studio_problems(&studio(&root)), Vec::<Value>::new());
    drop(c);

    for (name, value) in [
        ("engine.audio_emitter_2d", sound("../outside.ogg")),
        (
            "engine.material2d",
            json!({"material": "../outside.material.json", "overrides": {}}),
        ),
    ] {
        let (_q, root) = with_prefabs();
        put(&root, "3", name, value);
        let mut c = open(&root, true);
        let mcp = mcp_problems(&mut c);
        assert_eq!(mcp.len(), 1, "{name}: {mcp:?}");
        assert_ne!(mcp[0]["code"], ASSET_MISSING, "{name}");
        assert_eq!(studio_problems(&studio(&root)), mcp, "{name}");
    }

    // A missing script and a missing sound on one entity: one problem each.
    let (_r, root) = with_prefabs();
    std::fs::remove_file(root.join(GUIDE)).unwrap();
    put(&root, "2", "engine.audio_emitter_2d", sound(BELL));
    edit_json(&root, KIT, |kit| {
        kit["components"]["patina.behavior"]["asset"] = json!("behaviors/kit.pscript");
    });
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    let codes: Vec<(&str, &str)> = mcp
        .iter()
        .map(|p| (p["entity"].as_str().unwrap(), p["code"].as_str().unwrap()))
        .collect();
    assert_eq!(
        codes,
        [
            ("2", SCRIPT_MISSING),
            ("12", SCRIPT_MISSING),
            ("2", ASSET_MISSING)
        ]
    );
    assert_eq!(studio_problems(&studio(&root)), mcp);
}

/// A material Studio holds unsaved in its Material Editor is not on disk, so export cannot read
/// it: Studio reports it as MCP does, and validating writes nothing.
#[test]
fn a_material_held_unsaved_is_judged_by_its_file() {
    let (_p, root) = with_prefabs();
    put(
        &root,
        "3",
        "engine.material2d",
        json!({"material": INK, "overrides": {}}),
    );
    std::fs::create_dir_all(root.join("materials")).unwrap();
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(missing(&mcp), found(&[("3", INK, "material")]));
    let mut s = studio(&root);
    let project = s.files.project_root.clone().unwrap();
    s.material_drafts
        .open(&project, INK)
        .unwrap()
        .set_text(include_str!("../../../../testdata/materials/ink.material.json").into());
    assert_eq!(s.material_drafts.unsaved(), [INK]);
    s.refresh_validation();
    assert_eq!(studio_problems(&s), mcp);
    assert!(!root.join(INK).exists(), "validation writes no held draft");
}

/// With missing files, both hosts still save the map, and validating changes nothing.
#[test]
fn a_missing_file_refuses_nothing() {
    let (_p, root) = with_missing_files();
    let before = std::fs::read(root.join(MAIN)).unwrap();
    let mut c = open(&root, true);
    let first = c.call("scene_validate", json!({}), true);
    assert_eq!(c.call("scene_validate", json!({}), true), first);
    assert_eq!(first["revision"], "0");
    assert_eq!(std::fs::read(root.join(MAIN)).unwrap(), before);
    c.call("scene_save", json!({"expected_revision":"0"}), true);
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
    assert_eq!(missing(&studio_problems(&s)).len(), 4);
    assert!(!root.join(BELL).exists() && !root.join(INK).exists());
}
