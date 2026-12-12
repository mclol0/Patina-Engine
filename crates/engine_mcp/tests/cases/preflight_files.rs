//! Preflight (MCP `scene_export` with `dry_run`, and Studio's Export window, which run the same
//! `preflight_export`) judges every file the export copies as the copy reads it: a material's
//! shader and textures, which nothing reads before the copy, are refused when they are over
//! export's 64 MiB limit or cannot be opened, in the copy's own words. Preflight measures them;
//! it does not read them. Oversized files here are sparse, so they take no disk space.
use super::file_caps::{FILE_CAP, NOISE, export_for_real, fixture, sparse};
use super::meadowbrook::open;
use super::uncompilable_script::{export_error, mcp_problems, studio, studio_problems};
use super::unreadable_files::{SHADER, lock, unlock};
use engine_scene::preview::{ASSET_TOO_LARGE, ASSET_UNREADABLE, MATERIAL_FILE_MISSING};
use engine_sprite::project::export::{ExportTarget, preflight_export};
use serde_json::{Value, json};
use std::os::unix::fs::symlink;
use std::path::Path;

/// Studio's preflight of its open scene, as its Export window runs it.
pub(super) fn studio_preflight(root: &Path) -> Option<String> {
    let s = studio(root);
    preflight_export(
        root,
        &s.doc,
        &s.registry,
        &s.prefabs,
        ExportTarget::Web,
        Err("no player here"),
    )
    .err()
}

fn codes(c: &mut super::Client) -> Vec<Value> {
    mcp_problems(c).iter().map(|p| p["code"].clone()).collect()
}

/// An over-limit or unreadable shader or texture is refused by preflight in both hosts, in the
/// real export's words. Validation reports it as before, and Studio's Play still starts.
#[test]
fn preflight_refuses_the_material_files_the_export_copy_refuses() {
    for file in [SHADER, NOISE] {
        for (what, code) in [
            ("too large", ASSET_TOO_LARGE),
            ("unreadable", ASSET_UNREADABLE),
        ] {
            let (_p, root) = fixture();
            let words = if what == "too large" {
                sparse(&root, file, FILE_CAP + 1);
                format!("{file} exceeds the 67108864-byte sprite import limit")
            } else {
                lock(&root, file);
                format!("{file}: Permission denied (os error 13)")
            };
            let mut c = open(&root, true);
            assert_eq!(export_error(&mut c), Some(words.clone()), "{file} {what}");
            assert_eq!(
                export_for_real(&mut c),
                Some(words.clone()),
                "{file} {what}"
            );
            assert_eq!(codes(&mut c), [json!(code)], "{file} {what}");
            let mcp = mcp_problems(&mut c);
            drop(c);
            assert_eq!(studio_preflight(&root), Some(words), "{file} {what}");
            let mut s = studio(&root);
            assert_eq!(studio_problems(&s), mcp, "{file} {what}");
            assert!(s.start_play().is_ok(), "{file} {what}");
            if what == "unreadable" {
                unlock(&root, file);
            }
        }
    }
}

/// A good shader and texture, and ones of exactly export's limit, pass preflight, which counts
/// their length without reading them. Missing, symlinked and not-a-file ones are refused as
/// before, by preflight and the export alike.
#[test]
fn good_and_at_limit_files_pass_and_missing_ones_are_refused_as_before() {
    let (_p, root) = fixture();
    let mut c = open(&root, true);
    let plan = |c: &mut super::Client| {
        c.rpc(
            "tools/call",
            json!({"name":"scene_export","arguments":{"expected_revision":"0","target":"web","dry_run":true}}),
        )["result"]["structuredContent"]
            .clone()
    };
    let before = plan(&mut c)["estimated_bytes"].as_u64().unwrap();
    assert_eq!(export_error(&mut c), None);
    drop(c);
    for file in [SHADER, NOISE] {
        let (_p, root) = fixture();
        let small = std::fs::metadata(root.join(file)).unwrap().len();
        sparse(&root, file, FILE_CAP);
        let mut c = open(&root, true);
        assert_eq!(export_error(&mut c), None, "{file}");
        assert_eq!(
            plan(&mut c)["estimated_bytes"].as_u64().unwrap(),
            before - small + FILE_CAP,
            "{file}: counted at its length"
        );
        assert_eq!(codes(&mut c), Vec::<Value>::new(), "{file}");
        drop(c);
        assert_eq!(studio_preflight(&root), None, "{file}");
    }
    for file in [SHADER, NOISE] {
        for what in ["missing", "a symlink", "a folder"] {
            let (_p, root) = fixture();
            let p = root.join(file);
            let words = match what {
                "missing" => {
                    std::fs::remove_file(&p).unwrap();
                    format!("missing or invalid sprite file: {file}")
                }
                "a symlink" => {
                    std::fs::rename(&p, root.join("real.bin")).unwrap();
                    symlink(root.join("real.bin"), &p).unwrap();
                    format!("sprite project paths may not contain symlinks: {file}")
                }
                _ => {
                    std::fs::remove_file(&p).unwrap();
                    std::fs::create_dir(&p).unwrap();
                    format!("missing or invalid sprite file: {file}")
                }
            };
            let mut c = open(&root, true);
            assert_eq!(export_error(&mut c), Some(words.clone()), "{file} {what}");
            assert_eq!(
                export_for_real(&mut c),
                Some(words.clone()),
                "{file} {what}"
            );
            assert_eq!(
                codes(&mut c),
                [json!(MATERIAL_FILE_MISSING)],
                "{file} {what}"
            );
            drop(c);
            assert_eq!(studio_preflight(&root), Some(words), "{file} {what}");
        }
    }
}

/// Shrinking an over-limit file, or making an unreadable one readable, lets preflight pass in
/// both hosts, and the export then goes through.
#[test]
fn fixing_the_file_lets_preflight_pass() {
    let (_p, root) = fixture();
    sparse(&root, NOISE, FILE_CAP + 1);
    lock(&root, SHADER);
    let mut c = open(&root, true);
    assert_eq!(
        export_error(&mut c),
        Some(format!(
            "{NOISE} exceeds the 67108864-byte sprite import limit"
        ))
    );
    sparse(&root, NOISE, 16);
    assert_eq!(
        export_error(&mut c),
        Some(format!("{SHADER}: Permission denied (os error 13)"))
    );
    unlock(&root, SHADER);
    assert_eq!(export_error(&mut c), None);
    assert_eq!(studio_preflight(&root), None);
    assert_eq!(export_for_real(&mut c), None);
}
