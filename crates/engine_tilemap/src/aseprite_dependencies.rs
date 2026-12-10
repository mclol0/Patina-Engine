//! Rebuild a linked map only after each enrolled source has a complete, bounded revision.
use crate::aseprite::{ImportedTilemap, import};
use engine_aseprite::{
    SpriteFile, decode,
    import::{external_tileset_paths, resolve_external_tilesets},
};
use engine_assets::{
    Asset, AssetLoadState, AssetServer, EnrolledBytes, Handle, relative_asset_path,
};
use engine_scene::sprite_source::tile_asset_path;
use std::{collections::BTreeMap, sync::Arc};
pub(super) struct Document(pub Arc<Content>);
impl Asset for Document {}
pub(super) enum Content {
    Embedded(Box<SpriteFile>),
    Linked { bytes: Vec<u8>, paths: Vec<String> },
}
impl Document {
    pub fn decode(bytes: Vec<u8>) -> Result<Self, String> {
        let doc = decode(&bytes).map_err(|e| e.to_string())?;
        let paths: Vec<_> = external_tileset_paths(&doc)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(str::to_owned)
            .collect();
        if paths.iter().any(|p| !tile_asset_path(p)) {
            return Err(
                "external tile dependency must be a project-relative native Aseprite document"
                    .into(),
            );
        }
        let content = if paths.is_empty() {
            Content::Embedded(Box::new(doc))
        } else {
            Content::Linked { bytes, paths }
        };
        Ok(Self(Arc::new(content)))
    }
}
#[derive(Default)]
pub(super) struct Dependencies(BTreeMap<String, Handle<EnrolledBytes>>);
impl Dependencies {
    /// Request successful and pending files one at a time, so each read has the remaining
    /// shared byte limit. The same AssetServer handle is reused by overlapping scenes.
    pub fn revisions(
        &mut self,
        assets: &mut AssetServer,
        source: &str,
        doc: &Content,
    ) -> Result<Option<Vec<u64>>, String> {
        let Content::Linked { paths, .. } = doc else {
            self.0.clear();
            return Ok(Some(vec![]));
        };
        self.0.retain(|k, _| paths.binary_search(k).is_ok());
        let dir = source.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut revisions = Vec::with_capacity(paths.len());
        let mut remaining = 64 << 20;
        for path in paths {
            let handle = match self.0.entry(path.clone()) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => {
                    let logical = relative_asset_path(dir, path);
                    let handle = assets.load_enrolled_bytes(&logical, remaining)?;
                    assets.release_when_unused(&handle);
                    e.insert(handle)
                }
            };
            if let AssetLoadState::Failed(e) = assets.state(handle) {
                return Err(e);
            }
            let Some(bytes) = assets.get(handle) else {
                return Ok(None);
            };
            remaining = remaining
                .checked_sub(bytes.0.len())
                .ok_or("external source files exceed 64 MiB")?;
            revisions.push(
                assets
                    .revision(handle)
                    .ok_or("external tile dependency has no revision")?,
            );
        }
        Ok(Some(revisions))
    }
    pub fn import(
        &self,
        assets: &AssetServer,
        doc: &Content,
        frame: u32,
        hidden: bool,
        edge: u32,
    ) -> Result<ImportedTilemap, String> {
        match doc {
            Content::Embedded(file) => import(file, frame as usize, hidden, edge),
            Content::Linked { bytes, .. } => {
                let mut file = decode(bytes).map_err(|e| e.to_string())?;
                let mut allowed = BTreeMap::new();
                for (path, h) in &self.0 {
                    let bytes = assets
                        .get(h)
                        .ok_or("external tile dependency no longer available")?;
                    allowed.insert(path.clone(), bytes.0.as_slice());
                }
                resolve_external_tilesets(&mut file, &allowed).map_err(|e| e.to_string())?;
                import(&file, frame as usize, hidden, edge)
            }
        }
    }
}
