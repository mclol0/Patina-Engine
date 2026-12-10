//! Relocate a native project file together with the companion opened by its editor tab.
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use engine_scene::{SceneSdkError, document::write_replacement};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::ProjectItemKind;

#[derive(Deserialize)]
struct Sheet<'a> {
    #[serde(borrow)]
    meta: Option<Meta<'a>>,
}

#[derive(Deserialize)]
struct Meta<'a> {
    #[serde(borrow)]
    image: Option<&'a RawValue>,
}

/// Replace just the image string. Re-encoding the full object could change Aseprite hash
/// frame order, which determines both clip indices and event timing.
fn renamed_atlas(
    mut text: String,
    old: &Path,
    new: &Path,
) -> Result<Option<String>, SceneSdkError> {
    if old.file_name() == new.file_name() {
        return Ok(None);
    }
    let sheet: Sheet<'_> = serde_json::from_str(&text)?;
    let Some(token) = sheet.meta.and_then(|m| m.image).map(RawValue::get) else {
        return Ok(None);
    };
    let old_name: String = serde_json::from_str(token)?;
    if Some(old_name.as_ref()) != old.file_name() {
        return Ok(None);
    }
    let new_name = new
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| SceneSdkError::Io("Invalid atlas basename".into()))?;
    let offset = token.as_ptr() as usize - text.as_ptr() as usize;
    text.replace_range(
        offset..offset + token.len(),
        &serde_json::to_string(new_name)?,
    );
    Ok(Some(text))
}

fn io_error(e: io::Error) -> SceneSdkError {
    SceneSdkError::Io(e.to_string())
}

fn check_destination(dst: &Path, case_only: bool) -> Result<(), SceneSdkError> {
    if !case_only && dst.try_exists().map_err(io_error)? {
        return Err(SceneSdkError::Io(format!(
            "Destination already exists: {}",
            dst.display()
        )));
    }
    Ok(())
}

pub(crate) fn relocate(
    root: &Path,
    old: &str,
    new: &str,
    kind: ProjectItemKind,
) -> Result<bool, SceneSdkError> {
    let src = root.join(old);
    let dst = root.join(new);
    let case_only = cfg!(windows) && old.eq_ignore_ascii_case(new);
    check_destination(&dst, case_only)?;
    if !src.try_exists().map_err(io_error)? {
        return Ok(false);
    }
    let companions = match kind {
        ProjectItemKind::Sound => Some((
            src.with_added_extension("meta.json"),
            dst.with_added_extension("meta.json"),
        )),
        ProjectItemKind::Sprite
            if src
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png")) =>
        {
            Some((src.with_extension("json"), dst.with_extension("json")))
        }
        _ => None,
    };
    let mut companion = None;
    if let Some((from, to)) = companions
        && from != to
    {
        check_destination(&to, case_only)?;
        if from.try_exists().map_err(io_error)? {
            let replacement = if kind == ProjectItemKind::Sprite {
                renamed_atlas(fs::read_to_string(&from).map_err(io_error)?, &src, &dst)?
            } else {
                None
            };
            companion = Some((from, to, replacement));
        }
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    fs::rename(&src, &dst).map_err(io_error)?;
    if let Some((from, to, replacement)) = companion {
        let metadata_result = fs::rename(&from, &to).map_err(io_error).and_then(|()| {
            if let Some(contents) = replacement
                && let Err(e) = write_replacement(&to, |w| w.write_all(contents.as_bytes()))
            {
                return Err(restore(io_error(e), &to, &from));
            }
            Ok(())
        });
        if let Err(e) = metadata_result {
            return Err(restore(e, &dst, &src));
        }
    }
    Ok(true)
}

fn restore(error: SceneSdkError, from: &Path, to: &Path) -> SceneSdkError {
    match fs::rename(from, to) {
        Ok(()) => error,
        Err(rollback) => SceneSdkError::Io(format!(
            "{error}. Restoring {} failed: {rollback}",
            to.display()
        )),
    }
}
