//! Prefab discovery shared by native scene authoring clients.
use crate::{PrefabDocument, PrefabRegistry};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

impl PrefabRegistry {
    /// Load regular *.prefab.json files beneath the project's Prefabs directories.
    /// Nested paths are sorted so conflicting IDs resolve identically on every host.
    /// A broken asset is reported independently and the remaining files are still usable.
    pub fn load_project_prefabs(&mut self, root: &Path) -> Vec<String> {
        #[cfg(feature = "material-authoring")]
        {
            self.project_root = Some(root.to_path_buf());
        }
        let mut errors = Vec::new();
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let mut scan = |dir: &Path, top: bool, dirs: &mut Vec<PathBuf>| -> io::Result<()> {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let kind = entry.file_type()?;
                let name = entry.file_name();
                if kind.is_dir() && (!top || name.eq_ignore_ascii_case("prefabs")) {
                    dirs.push(entry.path());
                } else if !top && kind.is_file() && name.to_string_lossy().ends_with(".prefab.json")
                {
                    files.push(entry.path());
                }
            }
            Ok(())
        };
        if let Err(error) = scan(root, true, &mut dirs) {
            errors.push(format!("{}: {error}", root.display()));
        }
        while let Some(dir) = dirs.pop() {
            if let Err(error) = scan(&dir, false, &mut dirs) {
                errors.push(format!("{}: {error}", dir.display()));
            }
        }
        files.sort();
        for path in files {
            match read_prefab(&path) {
                Ok(asset) => {
                    self.register(asset);
                }
                Err(error) => errors.push(format!("{}: {error}", path.display())),
            }
        }
        errors
    }
}

fn read_prefab(path: &Path) -> Result<PrefabDocument, String> {
    const MAX_BYTES: u64 = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_BYTES {
        return Err("prefab exceeds 32 MiB".into());
    }
    PrefabDocument::from_json(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}
