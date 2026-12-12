//! A file an entity's component names, or that a material it names names, which is larger than
//! export reads for that kind (`export::file_cap`: 64 KiB for a material definition, 64 MiB for
//! other files), is reported by `scene_validate` and Studio's Problems list alike, with a stable
//! code, the entity, the file, its kind, its size and the limit. Validation checks the file's
//! length (`export::over_cap`) rather than reading it, reports only, and refuses and writes
//! nothing. Oversized files here are sparse, so they take no disk space.
use super::meadowbrook::open;
use super::rename_prefab_references::{KIT, MAIN, with_prefabs};
use super::uncompilable_script::{export_error, mcp_problems, studio, studio_problems};
use engine_editor::StudioState;
use engine_scene::SceneEntityId;
use engine_scene::preview::{ASSET_MISSING, ASSET_TOO_LARGE};
use serde_json::{Value, json};
use std::path::Path;

pub(super) const FILE_CAP: u64 = 64 << 20;
const MATERIAL_CAP: u64 = 64 << 10;
pub(super) const BELL: &str = "audio/bell.ogg";
pub(super) const SPARK: &str = "fx/spark.png";
pub(super) const INK: &str = "materials/ink.material.json";
const BIG_SHADER: &str = "shaders/big.wgsl";
pub(super) const NOISE: &str = "art/noise.png";
const WATER: &str = include_str!("../../../../testdata/materials/water.material.json");
const SHADER: &str = include_str!("../../../../testdata/materials/water.wgsl");

pub(super) fn edit_json(root: &Path, rel: &str, edit: impl FnOnce(&mut Value)) {
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
    edit(&mut v);
    std::fs::write(root.join(rel), serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

/// `id`'s default value with `patch`'s fields set.
pub(super) fn component(id: &str, patch: Value) -> Value {
    let s = StudioState::new_with_sample();
    let mut v = (s.registry.get(id).unwrap().default_json)();
    for (k, x) in patch.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

pub(super) fn put(root: &Path, entity: &str, name: &str, value: Value) {
    edit_json(root, MAIN, |m| {
        m["entities"][entity]["components"][name] = value;
    });
}

/// A file of `len` bytes that takes no disk space.
pub(super) fn sparse(root: &Path, rel: &str, len: u64) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::File::create(&path).unwrap().set_len(len).unwrap();
}

/// The water material, its definition padded with spaces to `len` bytes when given, naming
/// `shader` and the `NOISE` texture, bound on the spawn (#3).
fn bind_water(root: &Path, shader: &str, len: Option<u64>) {
    let mut def: Value = serde_json::from_str(WATER).unwrap();
    def["shader"] = json!(shader);
    def["textures"] = json!([{"name": "noise", "path": NOISE}]);
    let mut text = serde_json::to_string(&def).unwrap();
    if let Some(len) = len {
        let len = usize::try_from(len).unwrap();
        text.extend(std::iter::repeat_n(' ', len - text.len()));
    }
    std::fs::create_dir_all(root.join("materials")).unwrap();
    std::fs::write(root.join(INK), text).unwrap();
    put(
        root,
        "3",
        "engine.material2d",
        json!({"material": INK, "overrides": {}}),
    );
}

/// The item 68 fixture with the water shader, a noise texture, a material on the spawn (#3), a
/// sound on Rowan (#2) and a particle image on the signpost (#4), all within export's limits.
pub(super) fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    let (project, root) = with_prefabs();
    std::fs::write(root.join("water.wgsl"), SHADER).unwrap();
    sparse(&root, NOISE, 16);
    sparse(&root, BELL, 16);
    sparse(&root, SPARK, 16);
    bind_water(&root, "water.wgsl", None);
    put(
        &root,
        "2",
        "engine.audio_emitter_2d",
        component("engine.audio_emitter_2d", json!({"sound": BELL})),
    );
    put(
        &root,
        "4",
        "engine.particle_emitter_2d",
        component("engine.particle_emitter_2d", json!({"image": SPARK})),
    );
    (project, root)
}

/// The problem validation reports for entity `id`'s `kind` file `file` of `bytes`, over `cap`,
/// named through `material` when one names it.
fn problem(id: u64, kind: &str, file: &str, bytes: u64, cap: u64, material: Option<&str>) -> Value {
    let what = if kind == "audio" { "sound" } else { kind };
    let (subject, fix) = match material {
        Some(m) => (
            format!("material `{m}` names a {what} `{file}` that"),
            "fix the material",
        ),
        None => (
            format!("{what} `{file}`"),
            "choose another in the Inspector",
        ),
    };
    let mut p = json!({
        "severity": "error",
        "message": format!("Entity #{id}'s {subject} is {bytes} bytes, over export's {cap}-byte limit, so export refuses this map. Use a smaller file, or {fix}."),
        "entity": id.to_string(),
        "asset_ref": file,
        "code": ASSET_TOO_LARGE,
        "asset_kind": kind,
        "size": {"bytes": bytes.to_string(), "cap": cap.to_string()},
    });
    if let Some(m) = material {
        p["material"] = json!(m);
    }
    p
}

pub(super) fn export_for_real(c: &mut super::Client) -> Option<String> {
    let out = c.rpc(
        "tools/call",
        json!({"name": "scene_export", "arguments":
            {"expected_revision": "0", "target": "web", "dry_run": false}}),
    );
    out["result"]["structuredContent"]["message"]
        .as_str()
        .map(str::to_owned)
}

/// Each kind of file one byte over export's limit is reported on its entity with its size and
/// the limit, word for word alike in both hosts. Preflight and export refuse each in their
/// own words; preflight judges a material's shader and textures as the export's copy reads
/// them (item 84).
#[test]
fn every_file_over_exports_limit_is_reported_alike() {
    type Case = (&'static str, u64, Value, Option<&'static str>);
    let cases: [Case; 5] = [
        (
            "sound",
            FILE_CAP + 1,
            problem(2, "audio", BELL, FILE_CAP + 1, FILE_CAP, None),
            Some(BELL),
        ),
        (
            "image",
            FILE_CAP + 1,
            problem(4, "image", SPARK, FILE_CAP + 1, FILE_CAP, None),
            Some(SPARK),
        ),
        (
            "material",
            MATERIAL_CAP + 1,
            problem(3, "material", INK, MATERIAL_CAP + 1, MATERIAL_CAP, None),
            Some(INK),
        ),
        (
            "shader",
            FILE_CAP + 1,
            problem(3, "shader", BIG_SHADER, FILE_CAP + 1, FILE_CAP, Some(INK)),
            Some(BIG_SHADER),
        ),
        (
            "texture",
            FILE_CAP + 1,
            problem(3, "texture", NOISE, FILE_CAP + 1, FILE_CAP, Some(INK)),
            Some(NOISE),
        ),
    ];
    for (name, len, expected, preflight_refuses) in cases {
        let (_p, root) = fixture();
        let file = match name {
            "sound" => BELL,
            "image" => SPARK,
            "texture" => NOISE,
            "shader" => {
                bind_water(&root, BIG_SHADER, None);
                BIG_SHADER
            }
            _ => {
                bind_water(&root, "water.wgsl", Some(len));
                INK
            }
        };
        if name != "material" {
            sparse(&root, file, len);
        }
        let mut c = open(&root, true);
        let mcp = mcp_problems(&mut c);
        assert_eq!(mcp, [expected], "{name}");
        assert_eq!(
            studio_problems(&studio(&root)),
            mcp,
            "{name}: word for word"
        );
        let refusal = |limit: u64| format!("{file} exceeds the {limit}-byte sprite import limit");
        let cap = if name == "material" {
            MATERIAL_CAP
        } else {
            FILE_CAP
        };
        match preflight_refuses {
            Some(INK) => assert_eq!(
                export_error(&mut c),
                Some(format!("Scene entity 3 material {INK}: {}", refusal(cap)))
            ),
            Some(_) => assert_eq!(export_error(&mut c), Some(refusal(cap)), "{name}"),
            None => assert_eq!(export_error(&mut c), None, "{name}: preflight, as before"),
        }
        let real = export_for_real(&mut c).unwrap_or_else(|| panic!("{name}: export accepts it"));
        assert!(real.ends_with(&refusal(cap)), "{name}: {real}");
    }
}

/// A file at exactly export's limit is clean in both hosts, and export accepts it.
#[test]
fn a_file_at_exactly_the_limit_is_clean() {
    let (_p, root) = fixture();
    sparse(&root, BELL, FILE_CAP);
    bind_water(&root, "water.wgsl", Some(MATERIAL_CAP));
    let mut c = open(&root, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(studio_problems(&studio(&root)), Vec::<Value>::new());
    assert_eq!(export_error(&mut c), None);
    assert_eq!(export_for_real(&mut c), None);
}

/// A sound in the kit prefab file, or on the instance itself, is reported on the instance (#12).
#[test]
fn prefab_and_instance_files_are_judged_alike() {
    for in_prefab in [true, false] {
        let (_p, root) = fixture();
        sparse(&root, "audio/kit.ogg", FILE_CAP + 1);
        let sound = component("engine.audio_emitter_2d", json!({"sound": "audio/kit.ogg"}));
        if in_prefab {
            edit_json(&root, KIT, |k| {
                k["components"]["engine.audio_emitter_2d"] = sound;
            });
        } else {
            put(&root, "12", "engine.audio_emitter_2d", sound);
        }
        let mut c = open(&root, true);
        let mcp = mcp_problems(&mut c);
        assert_eq!(
            mcp,
            [problem(
                12,
                "audio",
                "audio/kit.ogg",
                FILE_CAP + 1,
                FILE_CAP,
                None
            )],
            "in prefab: {in_prefab}"
        );
        assert_eq!(studio_problems(&studio(&root)), mcp);
    }
}

/// A file named twice by one entity, directly and through its material, is reported once, as
/// the component's; a sound shared by two entities is reported on each; a missing file keeps its
/// one missing-file problem.
#[test]
fn nothing_is_reported_twice() {
    let (_p, root) = fixture();
    sparse(&root, NOISE, FILE_CAP + 1);
    put(
        &root,
        "3",
        "engine.particle_emitter_2d",
        component("engine.particle_emitter_2d", json!({"image": NOISE})),
    );
    put(
        &root,
        "4",
        "engine.audio_emitter_2d",
        component("engine.audio_emitter_2d", json!({"sound": BELL})),
    );
    sparse(&root, BELL, FILE_CAP + 1);
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(
        mcp,
        [
            problem(2, "audio", BELL, FILE_CAP + 1, FILE_CAP, None),
            problem(3, "image", NOISE, FILE_CAP + 1, FILE_CAP, None),
            problem(4, "audio", BELL, FILE_CAP + 1, FILE_CAP, None),
        ]
    );
    assert_eq!(studio_problems(&studio(&root)), mcp);
    drop(c);

    std::fs::remove_file(root.join(BELL)).unwrap();
    let mut c = open(&root, true);
    let codes: Vec<_> = mcp_problems(&mut c)
        .iter()
        .map(|p| (p["entity"].clone(), p["code"].clone()))
        .collect();
    assert_eq!(
        codes,
        [
            (json!("2"), json!(ASSET_MISSING)),
            (json!("3"), json!(ASSET_TOO_LARGE)),
            (json!("4"), json!(ASSET_MISSING)),
        ]
    );
}

/// Shrinking or replacing the file clears both hosts, and export then accepts the map.
#[test]
fn shrinking_the_file_clears_both_hosts() {
    let (_p, root) = fixture();
    sparse(&root, BELL, FILE_CAP + 1);
    let mut c = open(&root, true);
    let mut s = studio(&root);
    assert_eq!(mcp_problems(&mut c).len(), 1);
    assert_eq!(studio_problems(&s).len(), 1);
    sparse(&root, BELL, FILE_CAP);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    s.refresh_validation();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    assert_eq!(export_error(&mut c), None);
}

/// Validating a map with an over-limit file changes no file, and both hosts still save it.
#[test]
fn an_over_limit_file_refuses_nothing_else() {
    let (_p, root) = fixture();
    sparse(&root, BELL, FILE_CAP + 1);
    let before = std::fs::read(root.join(MAIN)).unwrap();
    let mut c = open(&root, true);
    let first = c.call("scene_validate", json!({}), true);
    assert_eq!(c.call("scene_validate", json!({}), true), first);
    assert_eq!(first["revision"], "0");
    assert_eq!(std::fs::read(root.join(MAIN)).unwrap(), before);
    assert_eq!(
        std::fs::metadata(root.join(BELL)).unwrap().len(),
        FILE_CAP + 1
    );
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
    assert_eq!(studio_problems(&s).len(), 1);
}
