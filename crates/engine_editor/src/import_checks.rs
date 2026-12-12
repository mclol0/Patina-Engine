//! Import checks for sprites and tilemaps placed in a scene, for Studio's Problems list.
//!
//! An entity's `engine.sprite_source` / `engine.tile_source` names an Aseprite file or
//! `.sprite.json` that is imported when drawn. A broken import (missing file, bad settings, a
//! clip that no longer exists) used to show only as a blank entity. The check is the same one
//! MCP placement uses ([`engine_sprite::project::binding_sources`]), and its result is kept
//! until one of the files it read changes, so validating again is cheap.
use engine_scene::sprite_source::{SpriteSource, TileSource};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A file's modification time and size, or `None` if it is missing.
pub(crate) type Stamp = Option<(SystemTime, u64)>;

pub(crate) fn stamp(file: &Path) -> Stamp {
    let m = std::fs::metadata(file).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// A file changed this recently may change again within its timestamp's resolution without
/// its size changing, or may have been written while it was being read, so a stamp taken
/// then cannot prove the file unchanged later.
pub(crate) const SETTLE: Duration = Duration::from_secs(2);

/// Whether every stamp in `files` is old enough, at `read_at`, to detect the next change.
pub(crate) fn settled(files: &[(PathBuf, Stamp)], read_at: SystemTime) -> bool {
    files.iter().all(|(_, t)| match t {
        Some((modified, _)) => read_at
            .duration_since(*modified)
            .is_ok_and(|age| age >= SETTLE),
        None => true,
    })
}

/// The files whose change could fix a failed import: the source, its import settings and the
/// folder holding them (which changes when a missing file appears).
pub(crate) fn failure_watch(root: &Path, source: &str) -> Vec<(PathBuf, Stamp)> {
    let source = root.join(source);
    let mut sidecar = source.clone().into_os_string();
    sidecar.push(".import.json");
    let mut watch = vec![source.clone(), PathBuf::from(sidecar)];
    if let Some(parent) = source.parent() {
        watch.push(parent.to_path_buf());
    }
    stamped(watch)
}

fn stamped(files: Vec<PathBuf>) -> Vec<(PathBuf, Stamp)> {
    files
        .into_iter()
        .map(|p| {
            let t = stamp(&p);
            (p, t)
        })
        .collect()
}

struct Checked {
    files: Vec<(PathBuf, Stamp)>,
    settled: bool,
    error: Option<String>,
    used: bool,
}

/// Cached import checks for one project.
#[derive(Default)]
pub(crate) struct ImportChecks {
    root: PathBuf,
    entries: HashMap<String, Checked>,
}

impl ImportChecks {
    /// Start a validation pass over the scene in `root`.
    pub fn begin(&mut self, root: &Path) {
        if self.root != root {
            self.entries.clear();
            root.clone_into(&mut self.root);
        }
        for e in self.entries.values_mut() {
            e.used = false;
        }
    }

    /// Forget checks no reference used in this pass.
    pub fn finish(&mut self) {
        self.entries.retain(|_, e| e.used);
    }

    /// Why `sprite` cannot be drawn, if it cannot.
    pub fn sprite(&mut self, sprite: &SpriteSource) -> Option<String> {
        let key = format!(
            "sprite\0{}\0{}\0{}",
            sprite.source, sprite.sheet, sprite.clip
        );
        let root = self.root.clone();
        self.check(key, &sprite.source, || {
            engine_sprite::project::binding_sources(&root, sprite)
        })
    }

    /// Why `tile` cannot be drawn, if it cannot.
    pub fn tile(&mut self, tile: &TileSource) -> Option<String> {
        let key = format!(
            "tile\0{}\0{}\0{}",
            tile.source, tile.frame, tile.include_hidden
        );
        let root = self.root.clone();
        self.check(key, &tile.source, || {
            engine_sprite::project::tile_sources(&root, tile)
        })
    }

    fn check(
        &mut self,
        key: String,
        source: &str,
        run: impl FnOnce() -> Result<Vec<String>, String>,
    ) -> Option<String> {
        if let Some(e) = self.entries.get_mut(&key)
            && e.settled
            && e.files.iter().all(|(p, t)| stamp(p) == *t)
        {
            e.used = true;
            return e.error.clone();
        }
        let read_at = SystemTime::now();
        let (files, error) = match run() {
            Ok(files) => (
                stamped(files.into_iter().map(|f| self.root.join(f)).collect()),
                None,
            ),
            Err(error) => (failure_watch(&self.root, source), Some(error)),
        };
        let settled = settled(&files, read_at);
        self.entries.insert(
            key,
            Checked {
                files,
                settled,
                error: error.clone(),
                used: true,
            },
        );
        error
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn fresh_stamps_are_not_trusted_until_they_settle() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hero.png");
        std::fs::write(&file, b"x").unwrap();
        let files = vec![(file.clone(), stamp(&file))];
        let now = SystemTime::now();
        // Just written: a same-size rewrite within the timestamp resolution would be missed.
        assert!(!settled(&files, now));
        assert!(settled(&files, now + SETTLE + Duration::from_millis(10)));
        // Missing files are watched by presence, which is always reliable.
        assert!(settled(&[(dir.path().join("gone.png"), None)], now));
    }

    #[test]
    fn a_failed_import_watches_its_source_settings_and_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("art")).unwrap();
        let watch = failure_watch(dir.path(), "art/hero.aseprite");
        let paths: Vec<_> = watch.iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(
            paths,
            [
                dir.path().join("art/hero.aseprite"),
                dir.path().join("art/hero.aseprite.import.json"),
                dir.path().join("art"),
            ]
        );
        // The missing source is stamped as absent, so creating it is a change.
        assert_eq!(watch[0].1, None);
        std::fs::write(dir.path().join("art/hero.aseprite"), b"x").unwrap();
        assert_ne!(stamp(&watch[0].0), watch[0].1);
    }

    #[test]
    fn a_broken_reference_is_reported_and_checked_again_only_after_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut checks = ImportChecks::default();
        checks.begin(dir.path());
        let sprite = SpriteSource {
            source: "art/hero.aseprite".into(),
            sheet: "main".into(),
            clip: "idle".into(),
        };
        let mut runs = 0;
        for _ in 0..2 {
            let got = checks.check("k".into(), &sprite.source, || {
                runs += 1;
                Err("missing".into())
            });
            assert_eq!(got.as_deref(), Some("missing"));
        }
        // Nothing it watches exists yet, so those stamps are reliable: checked once.
        assert_eq!(runs, 1);
        // The real check names the problem.
        assert!(checks.sprite(&sprite).is_some());
        checks.finish();
        assert_eq!(checks.entries.len(), 2);
        checks.begin(dir.path());
        checks.finish();
        assert!(checks.entries.is_empty(), "unused checks are dropped");
    }
}
