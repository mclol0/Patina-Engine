//! Crash-recovery files for drafts Studio keeps outside the map's undo stack (scripts,
//! prefabs, audio loop points). A draft that is unsaved when its autosave timer fires is
//! written next to the file it edits as `<file>.autosave.json`, the same name map autosaves
//! use. It is offered back when the file is next opened, and removed when the draft is saved
//! or discarded.
#![cfg(not(target_family = "wasm"))]

use std::io::Write;
use std::path::{Path, PathBuf};

/// Where the recovery file for `file` lives.
pub(crate) fn path_for(file: &Path) -> PathBuf {
    engine_scene::document::autosave_path_for(file)
}

/// Atomically write `bytes` as `file`'s recovery file.
pub(crate) fn write(file: &Path, bytes: &[u8]) -> Result<(), String> {
    engine_scene::document::write_replacement(&path_for(file), |f| f.write_all(bytes))
        .map_err(|e| e.to_string())
}

/// Remove `file`'s recovery file. Missing is the usual case; a file left behind by some
/// other failure is older than `file`'s next save and is then ignored by [`read`].
pub(crate) fn remove(file: &Path) {
    let _ = std::fs::remove_file(path_for(file));
}

/// The text of `file`'s recovery file, if there is a regular one of a sane size that is not
/// older than `reference` (the file it recovers, or what was last saved from it). A missing
/// `reference` does not make it stale.
/// The rule is `engine_scene::document::draft_recovery_is_current`, which a script rename uses
/// too, so re-pointing a recovery file never changes whether it is offered.
pub(crate) fn read(file: &Path, reference: &Path) -> Option<String> {
    if !engine_scene::document::draft_recovery_is_current(file, reference) {
        return None;
    }
    std::fs::read_to_string(path_for(file)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn a_recovery_file_older_than_its_reference_is_stale() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.prefab.json");
        std::fs::write(&file, "{}").unwrap();
        write(&file, b"draft").unwrap();
        assert_eq!(read(&file, &file).as_deref(), Some("draft"));
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();
        assert_eq!(read(&file, &file), None);
        // With the reference gone, the draft is all that is left.
        std::fs::remove_file(&file).unwrap();
        assert_eq!(read(&file, &file).as_deref(), Some("draft"));
        remove(&file);
        assert_eq!(read(&file, &file), None);
    }
}
