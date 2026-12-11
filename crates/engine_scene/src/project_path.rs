//! Project-relative paths. Every file Studio, MCP or a game reads or writes for a project is
//! named by a path relative to the project folder, and must stay inside it: a scene, script
//! or command from an untrusted project must not read, overwrite, move or delete anything
//! else on the machine.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// Longest project-relative path accepted, in bytes. A policy limit.
pub const MAX_PROJECT_PATH_BYTES: usize = 1024;

/// Check that `rel` names a file inside the project: `/`-separated, not empty, not absolute,
/// with no `.`/`..`/empty segment, no `\`, `:`, NUL or control characters, and at most
/// [`MAX_PROJECT_PATH_BYTES`]. The error says what is wrong, for a validation message.
pub fn validate_rel(rel: &str) -> Result<(), String> {
    if rel.is_empty() {
        return Err("the path is empty".into());
    }
    if rel.len() > MAX_PROJECT_PATH_BYTES {
        return Err(format!(
            "the path is {} bytes; at most {MAX_PROJECT_PATH_BYTES} are allowed",
            rel.len()
        ));
    }
    if rel.starts_with('/') {
        return Err(format!(
            "`{rel}` is absolute; use a path relative to the project folder"
        ));
    }
    if let Some(c) = rel
        .chars()
        .find(|c| matches!(c, '\\' | ':') || c.is_control())
    {
        return Err(format!(
            "`{}` contains {c:?}; use `/` between folders and no drive letters",
            rel.escape_debug()
        ));
    }
    if rel.split('/').any(|seg| matches!(seg, "" | "." | "..")) {
        return Err(format!(
            "`{rel}` has an empty, `.` or `..` segment; name a file inside the project"
        ));
    }
    Ok(())
}

/// Resolve `rel`, written relative to the project folder `base` (itself project-relative,
/// `""` for the root), to a project-relative path. `..` may climb toward the root but not past
/// it: `("scenes", "../tiles/a.png")` is `tiles/a.png`, `("scenes", "../../a.png")` is an error.
pub fn resolve_rel(base: &str, rel: &str) -> Result<String, String> {
    if rel.starts_with('/') || rel.contains(['\\', ':']) || rel.chars().any(char::is_control) {
        return Err(format!(
            "`{}` must be a `/`-separated path relative to its folder",
            rel.escape_debug()
        ));
    }
    let mut out: Vec<&str> = Vec::new();
    for seg in base.split('/').chain(rel.split('/')) {
        match seg {
            "" | "." => {}
            ".." => {
                if out.pop().is_none() {
                    return Err(format!("`{rel}` climbs out of the project folder"));
                }
            }
            seg => out.push(seg),
        }
    }
    let joined = out.join("/");
    validate_rel(&joined)?;
    Ok(joined)
}

/// `root.join(rel)` once `rel` passes [`validate_rel`] and, where `root` exists on disk, once
/// the deepest existing folder on the way is still inside `root` after following symlinks, so
/// a link inside the project cannot lead a write outside it.
pub fn confined_join(root: &Path, rel: &str) -> Result<PathBuf, String> {
    validate_rel(rel)?;
    let full = root.join(rel);
    // Without a filesystem (the browser) there is nothing to follow.
    let Ok(real_root) = root.canonicalize() else {
        return Ok(full);
    };
    let mut probe = full.parent();
    while let Some(dir) = probe {
        if let Ok(real) = dir.canonicalize() {
            if !real.starts_with(&real_root) {
                return Err(format!("`{rel}` leads outside the project through a link"));
            }
            break;
        }
        probe = dir.parent();
    }
    // The file itself may be a link too.
    if let Ok(meta) = std::fs::symlink_metadata(&full)
        && meta.file_type().is_symlink()
        && !full
            .canonicalize()
            .is_ok_and(|real| real.starts_with(&real_root))
    {
        return Err(format!("`{rel}` is a link to a file outside the project"));
    }
    Ok(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_inside_the_project_pass() {
        for ok in ["a.pscript", "behaviors/guide.pscript", "a/b/c d.png"] {
            assert_eq!(validate_rel(ok), Ok(()), "{ok}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x.pscript",
            "behaviors/../../x",
            "./x",
            "a//b",
            "a/",
            "C:/x",
            "a\\b",
            "a\0b",
            "a\nb",
        ] {
            assert!(validate_rel(bad).is_err(), "{bad:?}");
        }
        assert!(validate_rel(&"a".repeat(MAX_PROJECT_PATH_BYTES)).is_ok());
        assert!(validate_rel(&"a".repeat(MAX_PROJECT_PATH_BYTES + 1)).is_err());
    }

    #[test]
    fn relative_references_resolve_without_leaving_the_project() {
        assert_eq!(
            resolve_rel("scenes", "../tiles/ground.png").unwrap(),
            "tiles/ground.png"
        );
        assert_eq!(resolve_rel("", "tiles/a.png").unwrap(), "tiles/a.png");
        assert_eq!(resolve_rel("a/b", "./../c.png").unwrap(), "a/c.png");
        for bad in [
            "../../outside.png",
            "../../../../tmp/x.png",
            "/abs.png",
            "..",
            "C:\\x",
        ] {
            assert!(resolve_rel("scenes", bad).is_err(), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_refused() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("proj");
        std::fs::create_dir_all(root.join("behaviors")).unwrap();
        std::fs::create_dir_all(outer.path().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(outer.path().join("elsewhere"), root.join("out")).unwrap();
        std::fs::write(outer.path().join("secret.txt"), "x").unwrap();
        std::os::unix::fs::symlink(outer.path().join("secret.txt"), root.join("s.txt")).unwrap();

        assert!(confined_join(&root, "behaviors/new.pscript").is_ok());
        assert!(confined_join(&root, "behaviors/deeper/new.pscript").is_ok());
        assert!(confined_join(&root, "out/new.pscript").is_err());
        assert!(confined_join(&root, "out/deeper/new.pscript").is_err());
        assert!(confined_join(&root, "s.txt").is_err());
        // A project that does not exist yet has nothing to follow.
        assert!(confined_join(&outer.path().join("none"), "a/b.png").is_ok());
    }
}
