//! Studio's Files-panel operations (create a script, rename, move, Trash, Undo File Action),
//! shared by Studio and MCP so both change a project the same way.
//!
//! The operations work on a [`ProjectExplorerState`] (the project's file list, its tabs and its
//! file undo records) and on disk. What else the caller holds open (script drafts, the open map
//! and its undo stack) is reached through [`ProjectFileHost`]. A renamed or moved script is
//! re-pointed in the open map by [`point_script_references`]: scene edits on the map's own undo
//! stack, leaving the map unsaved. Maps that are not open are not rewritten.
use crate::command_bus::SceneEdit;
use crate::project_files::{
    FileUndoRecord, ProjectExplorerState, ProjectFileEntry, ProjectItemKind,
};
use crate::{
    ComponentRegistry, PrefabRegistry, SceneDocument, SceneEntityId, SceneSdkError, UndoStack,
};
use serde_json::Value;

/// What a project file operation needs from the program holding the project open.
pub trait ProjectFileHost {
    /// The project's file list.
    fn files(&self) -> &ProjectExplorerState;
    /// The project's file list, to change.
    fn files_mut(&mut self) -> &mut ProjectExplorerState;
    /// Project-relative path of the open map, which cannot be trashed.
    fn active_map(&self) -> String;
    /// The text of `rel` as the host holds it open, unsaved edits included.
    fn script_source(&self, rel: &str) -> Option<String>;
    /// Whether an entity in the open map still uses `rel` as its script.
    fn has_dependents(&self, rel: &str) -> bool;
    /// An operation was refused; `banner` is the message Studio shows.
    fn refused(&mut self, banner: String);
    /// A script was created at `rel` with `source` (on disk when `wrote_disk`): open it.
    fn created_script(&mut self, rel: &str, source: &str, wrote_disk: bool);
    /// `old` is now `new`: move what the host holds open for it and point the open map's
    /// references (only `restrict`'s entities, when given) at `new`. Returns the entities
    /// re-pointed.
    fn relocated(
        &mut self,
        old: &str,
        new: &str,
        kind: ProjectItemKind,
        restrict: Option<&[u64]>,
    ) -> Vec<u64>;
    /// `rel` left the project (Trash, or Undo of its creation): close what the host has open.
    fn removed(&mut self, rel: &str);
    /// A trashed `rel` is back, with the text it had open when trashed.
    fn restored(&mut self, rel: &str, script_source: Option<String>);
}

fn refuse<H: ProjectFileHost + ?Sized>(host: &mut H, message: String) -> SceneSdkError {
    host.refused(message.clone());
    SceneSdkError::Io(message)
}

fn path_error<H: ProjectFileHost + ?Sized>(host: &mut H, reason: String) -> SceneSdkError {
    host.refused(format!("Project files stay inside the project: {reason}."));
    SceneSdkError::ValidationFailed {
        component: "project".to_owned(),
        field: "rel_path".to_owned(),
        reason,
    }
}

fn check_rel<H: ProjectFileHost + ?Sized>(host: &mut H, rel: &str) -> Result<(), SceneSdkError> {
    crate::project_path::validate_rel(rel).map_err(|reason| path_error(host, reason))
}

/// The path a new script asked for as `rel_path` gets: `.pscript` is added, and a bare name
/// goes in `behaviors/`.
pub fn new_script_path(rel_path: &str) -> Result<String, SceneSdkError> {
    let mut norm = rel_path.trim().replace('\\', "/");
    if norm.is_empty() {
        return Err(SceneSdkError::Io("File name cannot be empty.".to_owned()));
    }
    if !norm.ends_with(".pscript") {
        norm.push_str(".pscript");
    }
    if !norm.contains('/') {
        norm = format!("behaviors/{norm}");
    }
    Ok(norm)
}

/// Where renaming `old_rel` to `new_basename` puts it: the same folder, keeping a known
/// extension (`.scene.json`, `.pscript`, ...) the new name leaves off.
pub fn rename_target(old_rel: &str, new_basename: &str) -> Result<String, SceneSdkError> {
    let old_norm = old_rel.trim().replace('\\', "/");
    let mut base = new_basename.trim().replace(['\\', '/'], "");
    if base.is_empty() {
        return Err(SceneSdkError::Io("New name cannot be empty.".to_owned()));
    }
    let old_lower = old_norm.to_ascii_lowercase();
    if let Some(suffix) = [
        ".scene.json",
        ".prefab.json",
        ".pscript",
        ".png",
        ".wav",
        ".ogg",
    ]
    .into_iter()
    .find(|suffix| old_lower.ends_with(suffix))
        && !base.to_ascii_lowercase().ends_with(suffix)
    {
        base.push_str(&old_norm[old_norm.len() - suffix.len()..]);
    }
    Ok(if let Some((dir, _)) = old_norm.rsplit_once('/') {
        format!("{dir}/{base}")
    } else {
        base
    })
}

/// Where moving `old_rel` into `target_dir` puts it, keeping its name.
pub fn move_target(old_rel: &str, target_dir: &str) -> Result<String, SceneSdkError> {
    let old_norm = old_rel.trim().replace('\\', "/");
    let dir = target_dir
        .trim()
        .trim_matches(['\\', '/'])
        .replace('\\', "/");
    if dir.is_empty() {
        return Err(SceneSdkError::Io(
            "Destination folder cannot be empty.".to_owned(),
        ));
    }
    let base = old_norm.rsplit('/').next().unwrap_or(&old_norm);
    Ok(format!("{dir}/{base}"))
}

/// Check that a script can be created at `norm` (from [`new_script_path`]) without creating
/// it.
pub fn check_create_script<H: ProjectFileHost + ?Sized>(
    host: &mut H,
    norm: &str,
) -> Result<(), SceneSdkError> {
    check_rel(host, norm)?;
    if host.files().entries.contains_key(norm) {
        return Err(refuse(
            host,
            format!("A project file already exists at `{norm}`."),
        ));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(root) = host.files().project_root.clone() {
        let full = crate::project_path::confined_join(&root, norm)
            .map_err(|reason| path_error(host, reason))?;
        if full.exists() {
            return Err(refuse(
                host,
                format!("File `{}` already exists on disk.", full.display()),
            ));
        }
    }
    Ok(())
}

/// Create a script at `rel_path` (see [`new_script_path`]) holding `source`, on disk when the
/// project is on disk, and record it for Undo File Action. Returns its path.
pub fn create_script<H: ProjectFileHost + ?Sized>(
    host: &mut H,
    rel_path: &str,
    source: &str,
) -> Result<String, SceneSdkError> {
    let norm = new_script_path(rel_path)?;
    check_create_script(host, &norm)?;
    #[cfg(target_arch = "wasm32")]
    let wrote_disk = false;
    #[cfg(not(target_arch = "wasm32"))]
    let wrote_disk = if let Some(root) = host.files().project_root.clone() {
        let full = crate::project_path::confined_join(&root, &norm)
            .map_err(|reason| path_error(host, reason))?;
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|e| SceneSdkError::Io(e.to_string()))?;
        }
        std::fs::write(&full, source).map_err(|e| SceneSdkError::Io(e.to_string()))?;
        true
    } else {
        false
    };
    host.files_mut().register_script_entry(&norm, false);
    host.created_script(&norm, source, wrote_disk);
    let files = host.files_mut();
    files.selected_row_key = Some(format!("file:{norm}"));
    files.file_undo_stack.push(FileUndoRecord::Created {
        rel_path: norm.clone(),
        wrote_disk,
        source: source.to_owned(),
    });
    Ok(norm)
}

/// Check that `old_rel` can become `new_rel` without changing anything. Returns its entry.
pub fn check_relocate<H: ProjectFileHost + ?Sized>(
    host: &mut H,
    old_norm: &str,
    new_norm: &str,
) -> Result<ProjectFileEntry, SceneSdkError> {
    check_rel(host, old_norm)?;
    check_rel(host, new_norm)?;
    let Some(old_entry) = host.files().entries.get(old_norm).cloned() else {
        return Err(refuse(
            host,
            format!("Project file `{old_norm}` not found."),
        ));
    };
    if old_entry.kind == ProjectItemKind::InstalledLibrary {
        return Err(refuse(
            host,
            "Installed libraries are pinned and read-only.".to_owned(),
        ));
    }
    let case_only = old_norm.eq_ignore_ascii_case(new_norm);
    if !case_only && host.files().entries.contains_key(new_norm) {
        return Err(refuse(
            host,
            format!("Cannot move/rename to `{new_norm}`: destination already exists."),
        ));
    }
    Ok(old_entry)
}

/// Rename or move `old_rel` to `new_rel` with its companions, point the open map's scripts at
/// it, and record it for Undo File Action. Returns the new path.
pub fn rename_or_move<H: ProjectFileHost + ?Sized>(
    host: &mut H,
    old_rel: &str,
    new_rel: &str,
) -> Result<String, SceneSdkError> {
    let old_norm = old_rel.trim().replace('\\', "/");
    let new_norm = new_rel.trim().replace('\\', "/");
    if old_norm == new_norm {
        return Ok(new_norm);
    }
    let old_entry = check_relocate(host, &old_norm, &new_norm)?;
    let (moved_disk, updated_entities) =
        relocate_entry(host, &old_norm, &new_norm, &old_entry, None)?;
    host.files_mut()
        .file_undo_stack
        .push(FileUndoRecord::RenamedOrMoved {
            old_rel: old_norm,
            new_rel: new_norm.clone(),
            updated_entities,
            moved_disk,
        });
    Ok(new_norm)
}

fn relocate_entry<H: ProjectFileHost + ?Sized>(
    host: &mut H,
    old_norm: &str,
    new_norm: &str,
    old_entry: &ProjectFileEntry,
    restrict: Option<&[u64]>,
) -> Result<(bool, Vec<u64>), SceneSdkError> {
    #[cfg(target_arch = "wasm32")]
    let moved_disk = false;
    #[cfg(not(target_arch = "wasm32"))]
    let moved_disk = if let Some(root) = host.files().project_root.clone() {
        crate::file_relocation::relocate(&root, old_norm, new_norm, old_entry.kind)
            .inspect_err(|error| host.refused(error.to_string()))?
    } else {
        false
    };
    let files = host.files_mut();
    files.entries.remove(old_norm);
    if old_entry.kind == ProjectItemKind::Script {
        files.register_script_entry(new_norm, old_entry.is_missing);
    } else if old_entry.kind == ProjectItemKind::MapScene {
        files.register_map_entry(new_norm);
    } else {
        let base = new_norm.rsplit('/').next().unwrap_or(new_norm).to_owned();
        let mut updated = old_entry.clone();
        new_norm.clone_into(&mut updated.rel_path);
        updated.display_name = base;
        files.entries.insert(new_norm.to_owned(), updated);
    }
    files.rename_open_tabs(old_norm, new_norm);
    if files.selected_row_key.as_deref() == Some(&format!("file:{old_norm}")) {
        files.selected_row_key = Some(format!("file:{new_norm}"));
    }
    let updated = host.relocated(old_norm, new_norm, old_entry.kind, restrict);
    Ok((moved_disk, updated))
}

/// Check that `rel` can go to Trash without changing anything. Returns its entry.
pub fn check_trash<H: ProjectFileHost + ?Sized>(
    host: &mut H,
    norm: &str,
) -> Result<ProjectFileEntry, SceneSdkError> {
    check_rel(host, norm)?;
    let Some(entry) = host.files().entries.get(norm).cloned() else {
        return Err(refuse(host, format!("Project file `{norm}` not found.")));
    };
    if entry.kind == ProjectItemKind::InstalledLibrary {
        return Err(refuse(
            host,
            "Installed libraries are pinned and read-only.".to_owned(),
        ));
    }
    if entry.kind == ProjectItemKind::MapScene && norm == host.active_map() {
        return Err(refuse(
            host,
            "Cannot delete the currently active map scene.".to_owned(),
        ));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(root) = host.files().project_root.clone() {
        crate::project_path::confined_join(&root, norm)
            .map_err(|reason| path_error(host, reason))?;
    }
    Ok(entry)
}

/// Move `rel` and its companions to the project's Trash folder (nothing is deleted), and
/// record it for Undo File Action. A file the open map still uses stays listed as missing.
pub fn trash<H: ProjectFileHost + ?Sized>(host: &mut H, rel: &str) -> Result<(), SceneSdkError> {
    let norm = rel.trim().replace('\\', "/");
    let entry = check_trash(host, &norm)?;
    #[cfg(target_arch = "wasm32")]
    let trashed: Vec<(String, std::path::PathBuf)> = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let trashed = if let Some(root) = host.files().project_root.clone() {
        crate::file_relocation::move_to_trash(&root, &norm, entry.kind)
            .inspect_err(|error| host.refused(error.to_string()))?
    } else {
        Vec::new()
    };
    let script_source = host.script_source(&norm);
    host.removed(&norm);
    let kept_as_missing = host.has_dependents(&norm);
    let files = host.files_mut();
    if kept_as_missing {
        if let Some(ent) = files.entries.get_mut(&norm) {
            ent.is_missing = true;
        }
    } else {
        files.entries.remove(&norm);
    }
    if files.selected_row_key.as_deref() == Some(&format!("file:{norm}")) && !kept_as_missing {
        files.selected_row_key = files.entries.keys().next().map(|k| format!("file:{k}"));
    }
    files.file_undo_stack.push(FileUndoRecord::Trashed {
        entry,
        script_source,
        trashed,
        kept_as_missing,
    });
    Ok(())
}

/// What Undo File Action would undo next, for a dry run.
pub fn describe_undo(files: &ProjectExplorerState) -> Option<String> {
    files.file_undo_stack.last().map(|record| match record {
        FileUndoRecord::Created { rel_path, .. } => format!("Undo create `{rel_path}`"),
        FileUndoRecord::RenamedOrMoved {
            old_rel, new_rel, ..
        } => format!("Undo move/rename `{new_rel}` -> `{old_rel}`"),
        FileUndoRecord::Trashed { entry, .. } => {
            format!("Restored `{}` from Trash", entry.rel_path)
        }
    })
}

/// Undo the most recent file operation. A refused undo keeps its record, so it can be tried
/// again once the conflict is resolved. Returns a summary, or `None` with nothing to undo.
pub fn undo<H: ProjectFileHost + ?Sized>(host: &mut H) -> Result<Option<String>, SceneSdkError> {
    let Some(record) = host.files_mut().file_undo_stack.pop() else {
        return Ok(None);
    };
    match record {
        FileUndoRecord::Created {
            rel_path,
            wrote_disk,
            source,
        } => {
            // Undo removes only the untouched template: a script edited since (in Studio or on
            // disk) is the user's work, and stays.
            let edited = host
                .script_source(&rel_path)
                .is_some_and(|open| open != source);
            #[cfg(not(target_arch = "wasm32"))]
            let removed = if edited {
                Err(SceneSdkError::Io(format!(
                    "Not undoing the creation of `{rel_path}`: it has been edited. Move it to Trash instead."
                )))
            } else if wrote_disk && let Some(root) = host.files().project_root.clone() {
                crate::project_path::confined_join(&root, &rel_path)
                    .map_err(SceneSdkError::Io)
                    .and_then(|full| match std::fs::read(&full) {
                        Ok(bytes) if bytes != source.as_bytes() => Err(SceneSdkError::Io(format!(
                            "Not undoing the creation of `{rel_path}`: the file changed on disk. Move it to Trash instead."
                        ))),
                        Ok(_) => {
                            std::fs::remove_file(&full).map_err(|e| SceneSdkError::Io(e.to_string()))
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(e) => Err(SceneSdkError::Io(e.to_string())),
                    })
            } else {
                Ok(())
            };
            #[cfg(target_arch = "wasm32")]
            let removed: Result<(), SceneSdkError> = if edited {
                Err(SceneSdkError::Io(format!(
                    "Not undoing the creation of `{rel_path}`: it has been edited."
                )))
            } else {
                Ok(())
            };
            if let Err(error) = removed {
                host.refused(error.to_string());
                host.files_mut()
                    .file_undo_stack
                    .push(FileUndoRecord::Created {
                        rel_path,
                        wrote_disk,
                        source,
                    });
                return Err(error);
            }
            host.removed(&rel_path);
            host.files_mut().entries.remove(&rel_path);
            Ok(Some(format!("Undo create `{rel_path}`")))
        }
        FileUndoRecord::RenamedOrMoved {
            old_rel,
            new_rel,
            updated_entities,
            moved_disk,
        } => {
            let result = host
                .files()
                .entries
                .get(&new_rel)
                .cloned()
                .ok_or_else(|| {
                    SceneSdkError::Io(format!(
                        "Cannot undo rename: `{new_rel}` is no longer in project."
                    ))
                })
                .and_then(|entry| {
                    relocate_entry(host, &new_rel, &old_rel, &entry, Some(&updated_entities))
                });
            if let Err(error) = result {
                host.files_mut()
                    .file_undo_stack
                    .push(FileUndoRecord::RenamedOrMoved {
                        old_rel,
                        new_rel,
                        updated_entities,
                        moved_disk,
                    });
                return Err(error);
            }
            Ok(Some(format!("Undo move/rename `{new_rel}` -> `{old_rel}`")))
        }
        FileUndoRecord::Trashed {
            mut entry,
            script_source,
            trashed,
            kept_as_missing,
        } => {
            let rel = entry.rel_path.clone();
            // Something new at the path is never overwritten: the record stays for later.
            let occupied = host
                .files()
                .entries
                .get(&rel)
                .is_some_and(|e| !e.is_missing);
            #[cfg(not(target_arch = "wasm32"))]
            let restored = if occupied {
                Err(SceneSdkError::Io(format!(
                    "Cannot restore `{rel}` from Trash: the project has a file there again. Rename or move it, then Undo again."
                )))
            } else if let Some(root) = host.files().project_root.clone() {
                crate::file_relocation::restore_from_trash(&root, &trashed)
            } else {
                Ok(())
            };
            #[cfg(target_arch = "wasm32")]
            let restored: Result<(), SceneSdkError> = if occupied {
                Err(SceneSdkError::Io(format!(
                    "Cannot restore `{rel}`: the project has a file there again."
                )))
            } else {
                Ok(())
            };
            if let Err(error) = restored {
                host.refused(error.to_string());
                host.files_mut()
                    .file_undo_stack
                    .push(FileUndoRecord::Trashed {
                        entry,
                        script_source,
                        trashed,
                        kept_as_missing,
                    });
                return Err(error);
            }
            entry.is_missing = false;
            let files = host.files_mut();
            files.entries.insert(rel.clone(), entry);
            files.selected_row_key = Some(format!("file:{rel}"));
            host.restored(&rel, script_source);
            Ok(Some(format!("Restored `{rel}` from Trash")))
        }
    }
}

/// Entities in `doc` whose resolved `patina.behavior` script is `rel`, as
/// `"Name (#id in Scene)"`.
pub fn script_dependents(
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    rel: &str,
) -> Vec<String> {
    let norm = rel.replace('\\', "/");
    let mut deps = Vec::new();
    for (&eid, rec) in &doc.entities {
        if let Ok(resolved) = rec.resolve_components(registry, prefabs)
            && resolved
                .get("patina.behavior")
                .and_then(|v| v.get("asset"))
                .and_then(Value::as_str)
                .is_some_and(|s| s.replace('\\', "/") == norm)
        {
            let label = resolved
                .get("engine.name")
                .and_then(|v| v.get("value"))
                .and_then(Value::as_str)
                .unwrap_or("Entity");
            deps.push(format!("{} (#{} in {})", label, eid.0, doc.name));
        }
    }
    deps
}

/// Entities in `doc` whose own `patina.behavior.asset` is `old`: what a rename re-points.
pub fn script_reference_targets(doc: &SceneDocument, old: &str) -> Vec<u64> {
    doc.entities
        .iter()
        .filter(|(_, rec)| {
            rec.components
                .get("patina.behavior")
                .and_then(|v| v.get("asset"))
                .and_then(Value::as_str)
                .is_some_and(|s| s.replace('\\', "/") == old)
        })
        .map(|(eid, _)| eid.0)
        .collect()
}

/// Point every `patina.behavior.asset` in `doc` that is `old` (only `restrict`'s entities, when
/// given) at `new`, as scene edits on `undo` sharing `gesture`, so they undo as one step and
/// leave the map unsaved. Returns the entities re-pointed and those whose edit was refused.
#[allow(
    clippy::too_many_arguments,
    reason = "the scene, its undo stack and the rename"
)]
pub fn point_script_references(
    doc: &mut SceneDocument,
    undo: &mut UndoStack,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    old: &str,
    new: &str,
    restrict: Option<&[u64]>,
    gesture: u64,
) -> (Vec<u64>, Vec<(u64, SceneSdkError)>) {
    let targets: Vec<u64> = script_reference_targets(doc, old)
        .into_iter()
        .filter(|id| restrict.is_none_or(|allowed| allowed.contains(id)))
        .collect();
    let mut updated = Vec::new();
    let mut failed = Vec::new();
    for id in targets {
        let eid = SceneEntityId(id);
        let edit = SceneEdit::Set {
            entity: eid,
            component: "patina.behavior".to_owned(),
            field: "asset".to_owned(),
            value: Value::String(new.to_owned()),
        };
        match edit.execute(undo, doc, registry, prefabs, Some(gesture)) {
            Ok(()) => updated.push(eid.0),
            Err(error) => failed.push((eid.0, error)),
        }
    }
    (updated, failed)
}
