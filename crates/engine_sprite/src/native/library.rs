use engine_aseprite::PaletteEntry;
use engine_assets::{Asset, AssetLoadState, AssetServer, Handle, ImageAsset};
use engine_core::{App, Plugin, Stage};
use std::{collections::BTreeMap, sync::Arc};

use super::{CookedSheet, ImportSettings, SpriteFile, cook_with_palette, decode};
use crate::{AnimationSet, AsepriteImportOptions};

/// The original cels, palettes, slice centers, layer UUIDs and user metadata remain queryable.
#[derive(Debug)]
pub struct NativeSource {
    pub file: Arc<SpriteFile>,
    pub settings: ImportSettings,
}
impl Asset for NativeSource {}
impl NativeSource {
    pub fn from_bytes(bytes: &[u8], settings: ImportSettings) -> Result<Self, String> {
        settings.validate().map_err(|e| e.to_string())?;
        Ok(Self {
            file: Arc::new(decode(bytes).map_err(|e| e.to_string())?),
            settings,
        })
    }
    /// Source-relative slice bounds and nine-patch center at the requested frame.
    pub fn slice(&self, name: &str, frame: u32) -> Option<&engine_aseprite::SliceKey> {
        self.file
            .slices
            .iter()
            .find(|s| s.name == name)?
            .keys
            .iter()
            .rev()
            .find(|k| k.frame <= frame)
    }
}

struct Published {
    animation: Handle<AnimationSet>,
    pages: Vec<Handle<ImageAsset>>,
}
struct Entry {
    source: Handle<NativeSource>,
    scene_only: bool,
    revision: Option<u64>,
    error: Option<String>,
    sheets: BTreeMap<String, Published>,
    palette: Option<Vec<PaletteEntry>>,
    bytes: usize,
}
/// One library per game. Imported sheets retain their animation and image handles across reloads.
pub struct NativeSpriteLibrary {
    entries: BTreeMap<u64, Entry>,
    page_limit: u32,
    byte_limit: usize,
    used: usize,
}
impl Default for NativeSpriteLibrary {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            page_limit: 4096,
            byte_limit: 128 * 1024 * 1024,
            used: 0,
        }
    }
}
impl NativeSpriteLibrary {
    pub fn new(page_limit: u32, page_bytes: usize) -> Result<Self, String> {
        if !(1..=16384).contains(&page_limit) || page_bytes == 0 {
            return Err("invalid native sprite page or memory limit".into());
        }
        Ok(Self {
            page_limit,
            byte_limit: page_bytes,
            ..Self::default()
        })
    }
    pub fn page_bytes(&self) -> usize {
        self.used
    }
    /// Load through the asset manifest or desktop watcher, including changes to the sidecar.
    pub fn load(&mut self, server: &mut AssetServer, path: &str) -> Handle<NativeSource> {
        let h = self.load_source(server, path);
        self.track(h)
    }
    #[cfg(feature = "scene")]
    pub(super) fn scene_source(
        &mut self,
        server: &mut AssetServer,
        path: &str,
    ) -> Handle<NativeSource> {
        let h = self.load_source(server, path);
        self.track_with_policy(h, true)
    }
    fn load_source(&self, server: &mut AssetServer, path: &str) -> Handle<NativeSource> {
        let key = ImportSettings::sidecar_path(path);
        server.load_with_bounded_decoder(
            path,
            Some(&key),
            [64 * 1024 * 1024, 64 * 1024],
            |bytes, meta, path| {
                let settings = meta
                    .as_deref()
                    .map(serde_json::from_slice)
                    .transpose()
                    .map_err(|e| format!("{path}.import.json: {e}"))?
                    .unwrap_or_default();
                NativeSource::from_bytes(&bytes, settings).map_err(|e| format!("{path}: {e}"))
            },
        )
    }
    /// Track an embedded or memory-backed source using the same cooker and update path.
    pub fn track(&mut self, handle: Handle<NativeSource>) -> Handle<NativeSource> {
        self.track_with_policy(handle, false)
    }
    fn track_with_policy(
        &mut self,
        handle: Handle<NativeSource>,
        scene_only: bool,
    ) -> Handle<NativeSource> {
        self.entries
            .entry(handle.id().raw())
            .and_modify(|e| e.scene_only &= scene_only)
            .or_insert_with(|| Entry {
                scene_only,
                source: handle.clone(),
                revision: None,
                error: None,
                sheets: BTreeMap::new(),
                palette: None,
                bytes: 0,
            });
        handle
    }
    pub fn ready(&self, source: &Handle<NativeSource>) -> bool {
        self.entries
            .get(&source.id().raw())
            .is_some_and(|e| e.error.is_none() && !e.sheets.is_empty())
    }
    pub fn animation(
        &self,
        source: &Handle<NativeSource>,
        sheet: &str,
    ) -> Option<&Handle<AnimationSet>> {
        Some(
            &self
                .entries
                .get(&source.id().raw())?
                .sheets
                .get(sheet)?
                .animation,
        )
    }
    pub fn error(&self, source: &Handle<NativeSource>) -> Option<&str> {
        self.entries.get(&source.id().raw())?.error.as_deref()
    }
    pub fn sheet_keys<'a>(
        &'a self,
        source: &Handle<NativeSource>,
    ) -> impl Iterator<Item = &'a str> {
        self.entries
            .get(&source.id().raw())
            .into_iter()
            .flat_map(|e| e.sheets.keys().map(String::as_str))
    }
    pub fn set_palette(
        &mut self,
        source: &Handle<NativeSource>,
        palette: Option<Vec<PaletteEntry>>,
    ) -> Result<(), String> {
        let entry = self
            .entries
            .get_mut(&source.id().raw())
            .ok_or("untracked sprite source")?;
        if palette
            .as_ref()
            .is_some_and(|p| p.is_empty() || p.len() > 256)
        {
            return Err("indexed palette must contain 1 to 256 entries".into());
        }
        entry.palette = palette;
        entry.revision = None;
        Ok(())
    }
    /// Drop the library's ownership. Existing live actors retain their last published sprite.
    pub fn release(&mut self, server: &mut AssetServer, source: &Handle<NativeSource>) {
        if let Some(entry) = self.entries.remove(&source.id().raw()) {
            self.used -= entry.bytes;
            server.release_when_unused(source);
        }
    }
    pub fn sync(&mut self, server: &mut AssetServer) {
        self.entries.retain(|_, entry| {
            if entry.scene_only && entry.source.strong_count() <= 2 {
                server.release_when_unused(&entry.source);
                self.used -= entry.bytes;
                false
            } else {
                true
            }
        });
        for entry in self.entries.values_mut() {
            if let AssetLoadState::Failed(error) = server.state(&entry.source) {
                entry.error = Some(error);
                continue;
            }
            let Some(version) = server.revision(&entry.source) else {
                continue;
            };
            if entry.revision == Some(version) {
                continue;
            }
            let Some(source) = server.get(&entry.source) else {
                continue;
            };
            entry.revision = Some(version);
            let cooked = cook_with_palette(
                &source.file,
                &source.settings,
                self.page_limit,
                entry.palette.as_deref(),
            );
            let sheets = match cooked {
                Ok(s) => s,
                Err(e) => {
                    entry.error = Some(e);
                    continue;
                }
            };
            let bytes: usize = sheets
                .iter()
                .flat_map(|s| &s.pages)
                .map(|p| p.rgba8.len())
                .sum();
            let others = self.used - entry.bytes;
            if bytes > self.byte_limit - others {
                entry.error = Some(format!(
                    "native sprite pages exceed the {} byte game budget",
                    self.byte_limit
                ));
                continue;
            }
            // Cooking, validation and budget checks complete before any visible handle is changed.
            let mut prior = std::mem::take(&mut entry.sheets);
            for sheet in sheets {
                let key = sheet.key.clone();
                let published = publish(server, sheet, prior.remove(&key));
                entry.sheets.insert(key, published);
            }
            self.used = others + bytes;
            entry.bytes = bytes;
            entry.error = None;
        }
    }
}
fn publish(server: &mut AssetServer, cooked: CookedSheet, prior: Option<Published>) -> Published {
    let mut pages = Vec::new();
    for (index, image) in cooked.pages.into_iter().enumerate() {
        let handle = if let Some(old) = prior.as_ref().and_then(|p| p.pages.get(index))
            && let Some(asset) = server.get_mut(old)
        {
            *asset = image;
            old.clone()
        } else {
            let handle = server.insert(image);
            server.release_when_unused(&handle);
            handle
        };
        pages.push(handle);
    }
    let tracks = crate::hitboxes::Tracks::prepare(
        &cooked.hitboxes,
        (0..cooked.sheet.frames.len()).map(|i| i.to_string()),
        cooked
            .sheet
            .tags
            .iter()
            .map(|t| (t.name.as_str(), t.name.as_str())),
    );
    let mut set = AnimationSet::from_sheet(
        cooked.sheet,
        pages[0].clone(),
        &AsepriteImportOptions::default(),
    );
    set.hitboxes = tracks;
    set.native_pages(
        cooked
            .frame_pages
            .iter()
            .map(|&page| pages[page].clone())
            .collect(),
        cooked.pivots,
        cooked.pixels_per_unit,
    );
    let animation = if let Some(old) = prior
        && let Some(asset) = server.get_mut(&old.animation)
    {
        set.fallbacks = asset.fallbacks.clone();
        *asset = set;
        old.animation
    } else {
        let handle = server.insert(set);
        server.release_when_unused(&handle);
        handle
    };
    Published { animation, pages }
}
/// Install after AssetPlugin. SpriteAnimationPlugin consumes the published AnimationSet handles.
#[derive(Debug, Default)]
pub struct NativeSpritePlugin;
impl Plugin for NativeSpritePlugin {
    fn build(&self, app: &mut App) {
        app.add_event::<engine_assets::AssetEvent<NativeSource>>();
        if !app.resources.contains::<NativeSpriteLibrary>() {
            app.insert_resource(NativeSpriteLibrary::default());
        }
        app.add_system(Stage::PreUpdate, |world, res| {
            let Some(mut library) = res.remove::<NativeSpriteLibrary>() else {
                return;
            };
            if let Some(server) = res.get_mut::<AssetServer>() {
                library.sync(server);
                #[cfg(feature = "scene")]
                super::scene::bind(world, server, &mut library);
            }
            let _ = world;
            res.insert(library);
        });
    }
}
