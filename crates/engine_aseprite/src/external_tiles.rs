//! Resolve external tilesets supplied explicitly by the game or an editor project.
use crate::{Error, Result, SpriteFile, decode};
use std::collections::BTreeMap;

const BYTE_LIMIT: usize = 64 << 20;
const FILE_LIMIT: usize = 64;
type Targets<'a> = BTreeMap<&'a str, Vec<(usize, u32)>>;

/// Resolve one level of declared external Aseprite tilesets. Keys are normalized relative
/// paths from the referring document's directory. The caller chooses the files exposed to
/// this import. Resolution performs no I/O and only commits pixels after all references pass.
/// Embedded pixels take precedence. The original external identities are preserved.
pub fn resolve_external_tilesets(
    file: &mut SpriteFile,
    allowed: &BTreeMap<String, &[u8]>,
) -> Result<()> {
    let by_path = targets(file)?;
    let mut input_budget = BYTE_LIMIT;
    let mut pixel_budget = BYTE_LIMIT;
    let mut replacements = Vec::new();
    for (path, targets) in by_path {
        let bytes = allowed.get(path).ok_or_else(|| {
            Error::new(format!(
                "external tileset {path:?} is missing from the project inputs"
            ))
        })?;
        input_budget = input_budget
            .checked_sub(bytes.len())
            .ok_or_else(|| Error::new("external source files exceed the 64 MiB import budget"))?;
        let source = decode(bytes)?;
        if source.format != file.format {
            return Err(Error::new(
                "external tileset pixel format differs from the importing document",
            ));
        }
        let source_sets: BTreeMap<_, _> = source.tilesets.iter().map(|set| (set.id, set)).collect();
        for (idx, id) in targets {
            let target = &file.tilesets[idx];
            let found = source_sets
                .get(&id)
                .ok_or_else(|| Error::new(format!("tileset {id} is missing from {path:?}")))?;
            if (found.count, found.width, found.height)
                != (target.count, target.width, target.height)
            {
                return Err(Error::new(
                    "external tileset dimensions or tile count differ from the declaration",
                ));
            }
            let pixels = found
                .pixels
                .as_deref()
                .ok_or_else(|| Error::new("external tileset source must embed its pixels"))?;
            pixel_budget = pixel_budget
                .checked_sub(pixels.len())
                .ok_or_else(|| Error::new("resolved tilesets exceed the 64 MiB pixel budget"))?;
            replacements.push((idx, pixels.to_owned()));
        }
    }
    for (idx, pixels) in replacements {
        file.tilesets[idx].pixels = Some(pixels);
    }
    Ok(())
}

fn targets(file: &SpriteFile) -> Result<Targets<'_>> {
    let mut by_path: BTreeMap<&str, Vec<(usize, u32)>> = BTreeMap::new();
    for (i, set) in file.tilesets.iter().enumerate() {
        if set.pixels.is_some() {
            continue;
        }
        let [external, id] = set.external.ok_or_else(|| {
            Error::new("tileset has neither embedded pixels nor an external reference")
        })?;
        let link = file
            .externals
            .get(&external)
            .filter(|link| link.kind == 1)
            .ok_or_else(|| Error::new("missing external tileset reference"))?;
        if link.path.split('/').any(|p| matches!(p, "" | "." | ".."))
            || link.path.contains(['\\', ':', '?', '#', '%'])
            || link.path.chars().any(char::is_control)
        {
            return Err(Error::new(
                "external tileset requires a project-relative path",
            ));
        }
        by_path.entry(&link.path).or_default().push((i, id));
    }
    if by_path.len() > FILE_LIMIT {
        return Err(Error::new(
            "external tilesets exceed the 64-file import limit",
        ));
    }
    Ok(by_path)
}
/// Distinct paths needed by externally backed sets. Fully embedded documents have none.
pub fn external_tileset_paths(file: &SpriteFile) -> Result<Vec<&str>> {
    Ok(targets(file)?.into_keys().collect())
}
