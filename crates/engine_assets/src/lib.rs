#![forbid(unsafe_code)]
//! Asset server, ref-counted typed `Handle<T>`s, PNG/palette/LDtk/BMFont/audio asset payloads,
//! `AssetManifest` with cache-busting filenames, per-area streaming bundles, and desktop hot-reload
//! (`engine-seams-v1` seam `(e)`).

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::SystemTime;

use engine_core::{App, Plugin, Resources, Stage};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Marker trait implemented by all typed engine and game assets.
pub trait Asset: Send + Sync + 'static {}

/// Strongly-typed numeric asset identifier.
pub struct AssetId<T: Asset> {
    raw: u64,
    _marker: PhantomData<fn() -> T>,
}

impl<T: Asset> Copy for AssetId<T> {}
impl<T: Asset> Clone for AssetId<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Asset> PartialEq for AssetId<T> {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}
impl<T: Asset> Eq for AssetId<T> {}
impl<T: Asset> Hash for AssetId<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.raw.hash(state);
    }
}
impl<T: Asset> std::fmt::Debug for AssetId<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AssetId<{}>({})", std::any::type_name::<T>(), self.raw)
    }
}

impl<T: Asset> AssetId<T> {
    /// Raw numeric identifier.
    #[inline]
    pub const fn raw(self) -> u64 {
        self.raw
    }
}

/// Reference-counted typed handle to an asset managed by `AssetServer`.
pub struct Handle<T: Asset> {
    id: AssetId<T>,
    ref_guard: Arc<()>,
}

impl<T: Asset> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            ref_guard: Arc::clone(&self.ref_guard),
        }
    }
}
impl<T: Asset> PartialEq for Handle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl<T: Asset> Eq for Handle<T> {}
impl<T: Asset> Hash for Handle<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}
impl<T: Asset> std::fmt::Debug for Handle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Handle<{}>({})", std::any::type_name::<T>(), self.id.raw)
    }
}

impl<T: Asset> Handle<T> {
    fn new(raw: u64) -> Self {
        Self {
            id: AssetId {
                raw,
                _marker: PhantomData,
            },
            ref_guard: Arc::new(()),
        }
    }

    /// Underlying `AssetId<T>`.
    #[inline]
    pub const fn id(&self) -> AssetId<T> {
        self.id
    }

    /// Active strong handle count (including `AssetServer`'s internal tracking entry if retained).
    #[inline]
    pub fn strong_count(&self) -> usize {
        Arc::strong_count(&self.ref_guard)
    }
}

/// Lifecycle state of a requested asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetLoadState {
    /// Async fetch / disk decode is in progress.
    Loading,
    /// Decoded and ready in `AssetServer::get`.
    Loaded,
    /// Failed to load or decode.
    Failed(String),
    /// Unknown or evicted handle.
    NotFound,
}

/// Lifecycle event emitted into `Events<AssetEvent<T>>` so `engine_render` and `engine_audio`
/// can upload GPU textures / audio buffers and hot-reload modified files automatically.
#[derive(Debug, Clone)]
pub enum AssetEvent<T: Asset> {
    /// Asset finished initial loading or was inserted procedurally.
    Loaded(Handle<T>),
    /// Asset was hot-reloaded on desktop after file modification on disk.
    Modified(Handle<T>),
    /// Asset was explicitly unloaded / evicted.
    Unloaded(AssetId<T>),
    /// Asset failed to load or parse.
    Failed {
        /// Handle of the failed asset.
        handle: Handle<T>,
        /// Human-readable error message.
        error: String,
    },
}

/// Errors produced when decoding built-in asset formats.
#[derive(Debug, Error)]
pub enum AssetDecodeError {
    /// Invalid PNG data.
    #[error("PNG decode error: {0}")]
    Png(String),
    /// Invalid UTF-8 text payload.
    #[error("UTF-8 decode error: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
    /// I/O or HTTP fetch error.
    #[error("Asset I/O error: {0}")]
    Io(String),
}

// ---------------- Standard Engine Seam Asset Types (Seam `e`) ----------------

/// Straight-alpha `RGBA8` image decoded from PNG (non-sRGB raw bytes so pixel-art hex colours
/// and palette-remap indices survive bit-exact).
#[derive(Debug, Clone)]
pub struct ImageAsset {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Tightly-packed `width * height * 4` straight-alpha RGBA8 bytes.
    pub rgba8: Vec<u8>,
}
impl Asset for ImageAsset {}

impl ImageAsset {
    /// Creates a solid-colour `width × height` RGBA8 image (ideal for procedural placeholder art).
    pub fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut rgba8 = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            rgba8.extend_from_slice(&rgba);
        }
        Self {
            width,
            height,
            rgba8,
        }
    }

    /// Decodes a PNG byte slice into straight-alpha `RGBA8` (ignoring `iCCP`/text bombs).
    pub fn from_png_bytes(bytes: &[u8]) -> Result<Self, AssetDecodeError> {
        let mut decoder = new_bounded_png_decoder(bytes, 4)?;
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder
            .read_info()
            .map_err(|e| AssetDecodeError::Png(e.to_string()))?;
        let buf_len = reader
            .output_buffer_size()
            .ok_or_else(|| AssetDecodeError::Png("PNG output buffer size overflow".into()))?;
        let mut buf = vec![0u8; buf_len];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| AssetDecodeError::Png(e.to_string()))?;
        let slice = &buf[..info.buffer_size()];

        let rgba8 = match info.color_type {
            png::ColorType::Rgba => slice.to_vec(),
            png::ColorType::Rgb => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in slice.as_chunks::<3>().0 {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
                out
            }
            png::ColorType::Grayscale => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for &g in slice {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
                out
            }
            png::ColorType::GrayscaleAlpha => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in slice.as_chunks::<2>().0 {
                    out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
                out
            }
            png::ColorType::Indexed => {
                return Err(AssetDecodeError::Png(
                    "Indexed PNG was not expanded by Transformations::EXPAND".into(),
                ));
            }
        };

        Ok(Self {
            width: info.width,
            height: info.height,
            rgba8,
        })
    }
}

/// Raw `R8` palette-indexed image asset (`ENGINE_REQUESTS.md` `#11` & `#22`, `@claude` `#209`),
/// preserving 1-byte-per-texel PNG-8 colour indices (`0..=255`) without expanding to RGBA8!
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedImageAsset {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Tightly-packed `width * height` `R8` palette index bytes (`0..=255`).
    pub indices_r8: Vec<u8>,
    /// Embedded `PLTE` + `tRNS` RGBA8 palette entries (`<= 256`), when present in the PNG.
    pub embedded_palette: Vec<[u8; 4]>,
}
impl Asset for IndexedImageAsset {}

impl IndexedImageAsset {
    /// Decodes an indexed (`ColorType::Indexed`, 1/2/4/8-bit) or grayscale PNG into `1 byte/px` `R8` indices.
    pub fn from_png_bytes(bytes: &[u8]) -> Result<Self, AssetDecodeError> {
        let mut decoder = new_bounded_png_decoder(bytes, 1)?;
        // Keep `Transformations::IDENTITY` so `png` does NOT expand indexed palettes into RGB!
        decoder.set_transformations(png::Transformations::IDENTITY);
        let mut reader = decoder
            .read_info()
            .map_err(|e| AssetDecodeError::Png(e.to_string()))?;

        let embedded_palette = {
            let info = reader.info();
            match info.palette.as_deref() {
                Some(plte) => {
                    let trns = info.trns.as_deref().unwrap_or(&[]);
                    plte.as_chunks::<3>()
                        .0
                        .iter()
                        .enumerate()
                        .map(|(idx, rgb)| {
                            let a = trns.get(idx).copied().unwrap_or(255);
                            [rgb[0], rgb[1], rgb[2], a]
                        })
                        .collect()
                }
                None => Vec::new(),
            }
        };

        let buf_len = reader
            .output_buffer_size()
            .ok_or_else(|| AssetDecodeError::Png("PNG output buffer size overflow".into()))?;
        let mut buf = vec![0u8; buf_len];
        let out_info = reader
            .next_frame(&mut buf)
            .map_err(|e| AssetDecodeError::Png(e.to_string()))?;
        let raw = &buf[..out_info.buffer_size()];

        if !matches!(
            out_info.color_type,
            png::ColorType::Indexed | png::ColorType::Grayscale
        ) {
            return Err(AssetDecodeError::Png(format!(
                "Expected Indexed or Grayscale PNG for IndexedImageAsset, found {:?}",
                out_info.color_type
            )));
        }

        let w = out_info.width as usize;
        let h = out_info.height as usize;
        let indices_r8 = match out_info.bit_depth {
            png::BitDepth::Eight => raw.to_vec(),
            png::BitDepth::Four => unpack_subbyte_rows(raw, w, h, 4),
            png::BitDepth::Two => unpack_subbyte_rows(raw, w, h, 2),
            png::BitDepth::One => unpack_subbyte_rows(raw, w, h, 1),
            other => {
                return Err(AssetDecodeError::Png(format!(
                    "Unsupported bit depth {other:?} for IndexedImageAsset"
                )));
            }
        };

        Ok(Self {
            width: out_info.width,
            height: out_info.height,
            indices_r8,
            embedded_palette,
        })
    }
}

fn unpack_subbyte_rows(raw: &[u8], width: usize, height: usize, bits: usize) -> Vec<u8> {
    let row_bytes = (width * bits).div_ceil(8);
    let mask = ((1u16 << bits) - 1) as u8;
    let pixels_per_byte = 8 / bits;
    let mut out = Vec::with_capacity(width * height);
    for y in 0..height {
        let row = &raw[y * row_bytes..(y + 1) * row_bytes];
        for x in 0..width {
            let byte = row[x / pixels_per_byte];
            let shift = 8 - bits * ((x % pixels_per_byte) + 1);
            out.push((byte >> shift) & mask);
        }
    }
    out
}

/// Palette-strip texture asset (`colors_per_row` columns wide × `row_count` palette rows tall).
/// Row `0` is the base/reference palette; rows `1..row_count` are alternate palettes.
#[derive(Debug, Clone)]
pub struct PaletteAsset {
    /// Number of colour swatches per palette row.
    pub colors_per_row: u32,
    /// Number of palette rows in the strip.
    pub row_count: u32,
    /// Raw `RGBA8` strip texels (`colors_per_row * row_count * 4` bytes).
    pub rgba8: Vec<u8>,
}
impl Asset for PaletteAsset {}

impl PaletteAsset {
    /// Decodes a palette strip from PNG bytes.
    pub fn from_png_bytes(bytes: &[u8]) -> Result<Self, AssetDecodeError> {
        let img = ImageAsset::from_png_bytes(bytes)?;
        Ok(Self {
            colors_per_row: img.width,
            row_count: img.height,
            rgba8: img.rgba8,
        })
    }
}

/// Texture atlas metadata container (JSON or custom atlas descriptor).
#[derive(Debug, Clone)]
pub struct AtlasAsset {
    /// Logical asset path.
    pub path: String,
    /// Raw atlas descriptor bytes (e.g. JSON).
    pub bytes: Vec<u8>,
}
impl Asset for AtlasAsset {}

/// Aseprite JSON animation sheet container (`frames` + `meta.frameTags`).
#[derive(Debug, Clone)]
pub struct AnimationSetAsset {
    /// Logical asset path.
    pub path: String,
    /// Raw UTF-8 Aseprite JSON string.
    pub json: String,
}
impl Asset for AnimationSetAsset {}

/// LDtk tilemap project container.
#[derive(Debug, Clone)]
pub struct TilemapAsset {
    /// Logical asset path.
    pub path: String,
    /// Parent directory for resolving relative PNG tilesets.
    pub base_dir: String,
    /// Raw UTF-8 `.ldtk` JSON string.
    pub ldtk_json: String,
}
impl Asset for TilemapAsset {}

/// AngelCode BMFont `.fnt` descriptor container.
#[derive(Debug, Clone)]
pub struct FontAsset {
    /// Logical asset path.
    pub path: String,
    /// Parent directory for resolving font page PNGs.
    pub base_dir: String,
    /// Raw `.fnt` content.
    pub fnt_text: String,
}
impl Asset for FontAsset {}

/// Supported streaming/SFX audio container formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioFormat {
    /// OGG Vorbis (`.ogg`).
    OggVorbis,
    /// Uncompressed PCM WAV (`.wav`).
    Wav,
}

/// Optional sidecar `<track>.meta.json` loop-point metadata next to an audio file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioLoopMeta {
    /// Optional loop start point in seconds.
    pub loop_start_secs: Option<f64>,
    /// Optional loop end point in seconds.
    pub loop_end_secs: Option<f64>,
    /// Optional exact sample-index loop start.
    pub loop_start_samples: Option<u64>,
    /// Optional exact sample-index loop end.
    pub loop_end_samples: Option<u64>,
    /// Optional default gain adjustment in decibels.
    pub volume_db: Option<f32>,
}

/// Raw encoded audio asset plus optional sidecar loop metadata.
#[derive(Debug, Clone)]
pub struct AudioAsset {
    /// Logical asset path.
    pub path: String,
    /// Detected codec (`OggVorbis` or `Wav`).
    pub format: AudioFormat,
    /// Raw file bytes.
    pub bytes: Vec<u8>,
    /// Optional loop-point metadata loaded from `<path>.meta.json`.
    pub loop_meta: Option<AudioLoopMeta>,
}
impl Asset for AudioAsset {}

/// Convenience handle aliases matching `engine-seams-v1` seam `(e)`.
pub type ImageHandle = Handle<ImageAsset>;
/// Handle to a `1 byte/px` `R8` `IndexedImageAsset` (`ENGINE_REQUESTS.md` `#11` & `#22`).
pub type IndexedImageHandle = Handle<IndexedImageAsset>;
/// Handle to a `PaletteAsset`.
pub type PaletteHandle = Handle<PaletteAsset>;
/// Handle to an `AtlasAsset`.
pub type AtlasHandle = Handle<AtlasAsset>;
/// Handle to an `AnimationSetAsset`.
pub type AnimationSetHandle = Handle<AnimationSetAsset>;
/// Handle to a `TilemapAsset`.
pub type TilemapHandle = Handle<TilemapAsset>;
/// Handle to a `FontAsset`.
pub type FontHandle = Handle<FontAsset>;
/// Handle to an `AudioAsset`.
pub type AudioHandle = Handle<AudioAsset>;

// ---------------- Manifest & Per-Area Bundles ----------------

/// Maps logical asset paths and per-area bundle names to cache-busted URLs (`zone.a1b2c3d4.png`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssetManifest {
    /// Logical path -> cache-busted relative URL or filename.
    pub files: HashMap<String, String>,
    /// Area/zone bundle ID -> list of logical asset paths preloaded together.
    pub bundles: HashMap<String, Vec<String>>,
}

impl AssetManifest {
    /// Resolves `logical_path` to its cache-busted path if mapped, otherwise returns `logical_path`.
    pub fn resolve<'a>(&'a self, logical_path: &'a str) -> &'a str {
        self.files
            .get(logical_path)
            .map(String::as_str)
            .unwrap_or(logical_path)
    }

    /// Returns the list of logical asset paths belonging to `bundle_name`.
    pub fn bundle_paths(&self, bundle_name: &str) -> Option<&[String]> {
        self.bundles.get(bundle_name).map(Vec::as_slice)
    }
}

// ---------------- AssetServer Storage & Async Queue ----------------

struct TypedStorage<T: Asset> {
    items: HashMap<u64, T>,
    handles: HashMap<u64, Handle<T>>,
    states: HashMap<u64, AssetLoadState>,
    by_path: HashMap<String, Handle<T>>,
    pending_events: Vec<AssetEvent<T>>,
}

impl<T: Asset> Default for TypedStorage<T> {
    fn default() -> Self {
        Self {
            items: HashMap::new(),
            handles: HashMap::new(),
            states: HashMap::new(),
            by_path: HashMap::new(),
            pending_events: Vec::new(),
        }
    }
}

trait ErasedStorage: Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn flush_events(&mut self, resources: &mut Resources);
}

impl<T: Asset> ErasedStorage for TypedStorage<T> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn flush_events(&mut self, resources: &mut Resources) {
        for ev in self.pending_events.drain(..) {
            resources.send_event(ev);
        }
    }
}

type DecodeAndApplyFn =
    Box<dyn FnOnce(&mut AssetServer, Result<(Vec<u8>, Option<Vec<u8>>), String>) + Send>;

struct CompletedFetch {
    apply: DecodeAndApplyFn,
    result: Result<(Vec<u8>, Option<Vec<u8>>), String>,
}

#[cfg(not(target_arch = "wasm32"))]
type ReloadFn = Box<dyn FnMut(&Path) -> Option<CompletedFetch> + Send + Sync>;

#[cfg(not(target_arch = "wasm32"))]
struct WatchedFile {
    disk_path: PathBuf,
    last_modified: Option<SystemTime>,
    reload: ReloadFn,
}

/// Cross-platform asset manager supporting procedural insertion, async web `fetch` / native disk loading,
/// per-area `AssetManifest` resolution, reference-counted handles, and desktop hot-reload.
pub struct AssetServer {
    base_dir: String,
    manifest: AssetManifest,
    next_id: AtomicU64,
    storages: HashMap<TypeId, Box<dyn ErasedStorage>>,
    completed_queue: Arc<Mutex<Vec<CompletedFetch>>>,
    #[cfg(not(target_arch = "wasm32"))]
    watched_files: Vec<WatchedFile>,
}

impl Default for AssetServer {
    fn default() -> Self {
        Self::new("assets")
    }
}

impl std::fmt::Debug for AssetServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct("AssetServer");
        s.field("base_dir", &self.base_dir)
            .field("next_id", &self.next_id.load(Ordering::Relaxed))
            .field("asset_types_count", &self.storages.len());
        #[cfg(not(target_arch = "wasm32"))]
        s.field("watched_files_count", &self.watched_files.len());
        s.finish()
    }
}

impl AssetServer {
    /// Creates an `AssetServer` rooted at `base_dir` (filesystem directory on desktop, URL prefix on web).
    pub fn new(base_dir: impl Into<String>) -> Self {
        Self {
            base_dir: base_dir.into(),
            manifest: AssetManifest::default(),
            next_id: AtomicU64::new(1),
            storages: HashMap::new(),
            completed_queue: Arc::new(Mutex::new(Vec::new())),
            #[cfg(not(target_arch = "wasm32"))]
            watched_files: Vec::new(),
        }
    }

    /// Replaces the active `AssetManifest` (used for cache-busting and per-area bundle preloading).
    pub fn set_manifest(&mut self, manifest: AssetManifest) {
        self.manifest = manifest;
    }

    /// Active `AssetManifest`.
    pub fn manifest(&self) -> &AssetManifest {
        &self.manifest
    }

    /// Inserts an already-constructed `Asset` (procedural placeholder art, unit-test fixtures)
    /// and immediately queues `AssetEvent::Loaded`.
    pub fn insert<T: Asset>(&mut self, asset: T) -> Handle<T> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let handle = Handle::new(id);
        let store = self.storage_mut::<T>();
        store.items.insert(id, asset);
        store.handles.insert(id, handle.clone());
        store.states.insert(id, AssetLoadState::Loaded);
        store
            .pending_events
            .push(AssetEvent::Loaded(handle.clone()));
        handle
    }

    /// Borrows a loaded asset `T` by handle.
    pub fn get<T: Asset>(&self, handle: &Handle<T>) -> Option<&T> {
        self.storage::<T>()?.items.get(&handle.id.raw)
    }

    /// Borrows a loaded asset `T` mutably and emits `AssetEvent::Modified`.
    pub fn get_mut<T: Asset>(&mut self, handle: &Handle<T>) -> Option<&mut T> {
        let store = self.storage_mut::<T>();
        if store.items.contains_key(&handle.id.raw) {
            store
                .pending_events
                .push(AssetEvent::Modified(handle.clone()));
        }
        store.items.get_mut(&handle.id.raw)
    }

    /// Queries the current `AssetLoadState` for `handle`.
    pub fn state<T: Asset>(&self, handle: &Handle<T>) -> AssetLoadState {
        self.storage::<T>()
            .and_then(|s| s.states.get(&handle.id.raw).cloned())
            .unwrap_or(AssetLoadState::NotFound)
    }

    /// Unloads an asset explicitly and queues `AssetEvent::Unloaded`.
    pub fn unload<T: Asset>(&mut self, id: AssetId<T>) -> bool {
        let store = self.storage_mut::<T>();
        store.handles.remove(&id.raw);
        store.states.remove(&id.raw);
        if store.items.remove(&id.raw).is_some() {
            store.pending_events.push(AssetEvent::Unloaded(id));
            true
        } else {
            false
        }
    }

    /// Loads a PNG `ImageAsset` asynchronously (web `fetch` or desktop disk + hot-reload).
    pub fn load_image(&mut self, logical_path: &str) -> ImageHandle {
        self.load_with_decoder(logical_path, None, |bytes, _meta, _path| {
            ImageAsset::from_png_bytes(&bytes).map_err(|e| e.to_string())
        })
    }

    /// Loads a PNG-8 `IndexedImageAsset` (`R8` raw palette indices without RGBA expansion).
    pub fn load_indexed_image(&mut self, logical_path: &str) -> IndexedImageHandle {
        self.load_with_decoder(logical_path, None, |bytes, _meta, _path| {
            IndexedImageAsset::from_png_bytes(&bytes).map_err(|e| e.to_string())
        })
    }

    /// Loads a PNG `PaletteAsset` strip asynchronously.
    pub fn load_palette(&mut self, logical_path: &str) -> PaletteHandle {
        self.load_with_decoder(logical_path, None, |bytes, _meta, _path| {
            PaletteAsset::from_png_bytes(&bytes).map_err(|e| e.to_string())
        })
    }

    /// Loads an Aseprite JSON `AnimationSetAsset`.
    pub fn load_animation_set(&mut self, logical_path: &str) -> AnimationSetHandle {
        self.load_with_decoder(logical_path, None, |bytes, _meta, path| {
            let json = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            Ok(AnimationSetAsset {
                path: path.to_owned(),
                json,
            })
        })
    }

    /// Loads an LDtk `.ldtk` `TilemapAsset`.
    pub fn load_tilemap(&mut self, logical_path: &str) -> TilemapHandle {
        self.load_with_decoder(logical_path, None, |bytes, _meta, path| {
            let ldtk_json = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            let base_dir = parent_dir_str(path);
            Ok(TilemapAsset {
                path: path.to_owned(),
                base_dir,
                ldtk_json,
            })
        })
    }

    /// Loads an AngelCode BMFont `.fnt` `FontAsset`.
    pub fn load_font(&mut self, logical_path: &str) -> FontHandle {
        self.load_with_decoder(logical_path, None, |bytes, _meta, path| {
            let fnt_text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            let base_dir = parent_dir_str(path);
            Ok(FontAsset {
                path: path.to_owned(),
                base_dir,
                fnt_text,
            })
        })
    }

    /// Loads an OGG Vorbis or WAV `AudioAsset`, automatically checking `<logical_path>.meta.json` for loop points.
    pub fn load_audio(&mut self, logical_path: &str) -> AudioHandle {
        let sidecar = format!("{logical_path}.meta.json");
        self.load_with_decoder(logical_path, Some(&sidecar), |bytes, meta_bytes, path| {
            let format = if path.to_ascii_lowercase().ends_with(".wav") {
                AudioFormat::Wav
            } else {
                AudioFormat::OggVorbis
            };
            let loop_meta =
                meta_bytes.and_then(|b| serde_json::from_slice::<AudioLoopMeta>(&b).ok());
            Ok(AudioAsset {
                path: path.to_owned(),
                format,
                bytes,
                loop_meta,
            })
        })
    }

    /// Generic custom loader hook so downstream crates (`engine_render`, `engine_ui`, etc.) can load custom `Asset` types.
    pub fn load_with_decoder<T, F>(
        &mut self,
        logical_path: &str,
        optional_sidecar: Option<&str>,
        decoder: F,
    ) -> Handle<T>
    where
        T: Asset,
        F: Fn(Vec<u8>, Option<Vec<u8>>, &str) -> Result<T, String> + Send + Sync + 'static,
    {
        if let Some(existing) = self
            .storage::<T>()
            .and_then(|s| s.by_path.get(logical_path).cloned())
        {
            return existing;
        }

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let handle = Handle::new(id);
        let resolved_rel = self.manifest.resolve(logical_path).to_owned();
        let full_url_or_path = join_base(&self.base_dir, &resolved_rel);
        let sidecar_full =
            optional_sidecar.map(|s| join_base(&self.base_dir, self.manifest.resolve(s)));

        {
            let store = self.storage_mut::<T>();
            store.handles.insert(id, handle.clone());
            store.states.insert(id, AssetLoadState::Loading);
            store
                .by_path
                .insert(logical_path.to_owned(), handle.clone());
        }

        let decoder = Arc::new(decoder);
        let logical_owned = logical_path.to_owned();

        #[cfg(not(target_arch = "wasm32"))]
        {
            let disk_path = PathBuf::from(&full_url_or_path);
            let sidecar_path = sidecar_full.as_ref().map(PathBuf::from);
            let initial_res = std::fs::read(&disk_path)
                .map(|bytes| {
                    let meta = sidecar_path.as_ref().and_then(|sp| std::fs::read(sp).ok());
                    (bytes, meta)
                })
                .map_err(|e| format!("{}: {e}", disk_path.display()));

            let handle_init = handle.clone();
            let decoder_init = Arc::clone(&decoder);
            let path_init = logical_owned.clone();
            let apply_init: DecodeAndApplyFn = Box::new(move |server, res| {
                server.finish_decoded(
                    &handle_init,
                    false,
                    res.and_then(|(b, m)| decoder_init(b, m, &path_init)),
                );
            });
            self.completed_queue.lock().unwrap().push(CompletedFetch {
                apply: apply_init,
                result: initial_res,
            });

            // Register desktop hot-reload file watcher entry!
            let mtime = std::fs::metadata(&disk_path)
                .and_then(|m| m.modified())
                .ok();
            let handle_watch = handle.clone();
            let decoder_watch = Arc::clone(&decoder);
            let path_watch = logical_owned;
            self.watched_files.push(WatchedFile {
                disk_path,
                last_modified: mtime,
                reload: Box::new(move |p: &Path| {
                    let bytes = std::fs::read(p).ok()?;
                    let meta = sidecar_path.as_ref().and_then(|sp| std::fs::read(sp).ok());
                    let h = handle_watch.clone();
                    let dec = Arc::clone(&decoder_watch);
                    let pw = path_watch.clone();
                    Some(CompletedFetch {
                        apply: Box::new(move |server, res| {
                            server.finish_decoded(&h, true, res.and_then(|(b, m)| dec(b, m, &pw)));
                        }),
                        result: Ok((bytes, meta)),
                    })
                }),
            });
        }

        #[cfg(target_arch = "wasm32")]
        {
            let queue = Arc::clone(&self.completed_queue);
            let handle_web = handle.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let res = fetch_bytes_web(&full_url_or_path).await;
                let full_res = match res {
                    Ok(bytes) => {
                        let meta = if let Some(sc) = sidecar_full {
                            fetch_bytes_web(&sc).await.ok()
                        } else {
                            None
                        };
                        Ok((bytes, meta))
                    }
                    Err(e) => Err(e),
                };
                let apply: DecodeAndApplyFn = Box::new(move |server, r| {
                    server.finish_decoded(
                        &handle_web,
                        false,
                        r.and_then(|(b, m)| decoder(b, m, &logical_owned)),
                    );
                });
                queue.lock().unwrap().push(CompletedFetch {
                    apply,
                    result: full_res,
                });
            });
        }

        handle
    }

    fn finish_decoded<T: Asset>(
        &mut self,
        handle: &Handle<T>,
        is_reload: bool,
        decoded: Result<T, String>,
    ) {
        let store = self.storage_mut::<T>();
        match decoded {
            Ok(asset) => {
                store.items.insert(handle.id.raw, asset);
                store.states.insert(handle.id.raw, AssetLoadState::Loaded);
                let ev = if is_reload {
                    AssetEvent::Modified(handle.clone())
                } else {
                    AssetEvent::Loaded(handle.clone())
                };
                store.pending_events.push(ev);
            }
            Err(error) => {
                log::warn!("Asset load failed for {:?}: {}", handle, error);
                store
                    .states
                    .insert(handle.id.raw, AssetLoadState::Failed(error.clone()));
                store.pending_events.push(AssetEvent::Failed {
                    handle: handle.clone(),
                    error,
                });
            }
        }
    }

    /// Processes completed async fetches, desktop hot-reload file changes, and flushes `AssetEvent<T>`s.
    pub fn pump(&mut self, resources: &mut Resources) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut reloads = Vec::new();
            for wf in &mut self.watched_files {
                if let Ok(meta) = std::fs::metadata(&wf.disk_path)
                    && let Ok(mtime) = meta.modified()
                {
                    if wf.last_modified.is_some_and(|prev| mtime > prev) {
                        wf.last_modified = Some(mtime);
                        if let Some(done) = (wf.reload)(&wf.disk_path) {
                            reloads.push(done);
                        }
                    } else if wf.last_modified.is_none() {
                        wf.last_modified = Some(mtime);
                    }
                }
            }
            if !reloads.is_empty() {
                self.completed_queue.lock().unwrap().extend(reloads);
            }
        }

        let completed: Vec<CompletedFetch> =
            self.completed_queue.lock().unwrap().drain(..).collect();
        for job in completed {
            (job.apply)(self, job.result);
        }

        for storage in self.storages.values_mut() {
            storage.flush_events(resources);
        }
    }

    fn storage<T: Asset>(&self) -> Option<&TypedStorage<T>> {
        self.storages
            .get(&TypeId::of::<T>())
            .and_then(|b| b.as_any().downcast_ref::<TypedStorage<T>>())
    }

    fn storage_mut<T: Asset>(&mut self) -> &mut TypedStorage<T> {
        self.storages
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(TypedStorage::<T>::default()))
            .as_any_mut()
            .downcast_mut::<TypedStorage<T>>()
            .expect("TypedStorage downcast mismatch")
    }
}

fn parent_dir_str(path: &str) -> String {
    match path.rfind(['/', '\\']) {
        Some(idx) => path[..idx].to_owned(),
        None => String::new(),
    }
}

fn join_base(base: &str, rel: &str) -> String {
    let b = base.trim_end_matches(['/', '\\']);
    let r = rel.trim_start_matches(['/', '\\']);
    if b.is_empty() {
        r.to_owned()
    } else {
        format!("{b}/{r}")
    }
}

#[cfg(target_arch = "wasm32")]
async fn fetch_bytes_web(url: &str) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| "no window".to_owned())?;
    let resp_val = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| format!("{e:?}"))?;
    let resp: web_sys::Response = resp_val.dyn_into().map_err(|e| format!("{e:?}"))?;
    if !resp.ok() {
        return Err(format!("HTTP {} for {}", resp.status(), url));
    }
    let buf_promise = resp.array_buffer().map_err(|e| format!("{e:?}"))?;
    let buf_val = JsFuture::from(buf_promise)
        .await
        .map_err(|e| format!("{e:?}"))?;
    let u8_arr = js_sys::Uint8Array::new(&buf_val);
    Ok(u8_arr.to_vec())
}

/// Plugin registering `AssetServer` and pumping async completions + hot-reload every `PreUpdate`.
#[derive(Debug, Clone)]
pub struct AssetPlugin {
    /// Root asset directory / URL prefix.
    pub base_dir: String,
}

impl Default for AssetPlugin {
    fn default() -> Self {
        Self {
            base_dir: "assets".to_owned(),
        }
    }
}

impl Plugin for AssetPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(AssetServer::new(self.base_dir.clone()));
        app.add_event::<AssetEvent<ImageAsset>>();
        app.add_event::<AssetEvent<IndexedImageAsset>>();
        app.add_event::<AssetEvent<PaletteAsset>>();
        app.add_event::<AssetEvent<AtlasAsset>>();
        app.add_event::<AssetEvent<AnimationSetAsset>>();
        app.add_event::<AssetEvent<TilemapAsset>>();
        app.add_event::<AssetEvent<FontAsset>>();
        app.add_event::<AssetEvent<AudioAsset>>();

        app.add_system(Stage::PreUpdate, |_world, resources| {
            if let Some(mut server) = resources.remove::<AssetServer>() {
                server.pump(resources);
                resources.insert(server);
            }
        });
    }
}

/// Inspects the 8-byte PNG signature and 13-byte `IHDR` header to bound `png::Decoder` auxiliary
/// memory to `width * height * bytes_per_pixel + 64 KiB` and ignore `iCCP` and text metadata bombs.
fn new_bounded_png_decoder(
    bytes: &[u8],
    bytes_per_pixel: u64,
) -> Result<png::Decoder<std::io::Cursor<&[u8]>>, AssetDecodeError> {
    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 33 || bytes[0..8] != PNG_SIG {
        return Err(AssetDecodeError::Png(
            "invalid or truncated PNG signature".into(),
        ));
    }
    let ihdr_len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if &bytes[12..16] != b"IHDR" || ihdr_len != 13 {
        return Err(AssetDecodeError::Png(
            "missing or invalid 13-byte PNG IHDR chunk".into(),
        ));
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 {
        return Err(AssetDecodeError::Png(format!(
            "zero-dimension PNG ({width}x{height})"
        )));
    }
    let expected_bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|px| px.checked_mul(bytes_per_pixel))
        .and_then(|b| usize::try_from(b).ok())
        .ok_or_else(|| AssetDecodeError::Png("PNG output buffer size overflow".into()))?;
    let limits = png::Limits {
        bytes: expected_bytes.saturating_add(64 * 1024),
    };
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), limits);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_ignore_text_chunk(true);
    Ok(decoder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_image_insert_emits_loaded_event() {
        let mut res = Resources::new();
        let mut server = AssetServer::new("assets");
        let handle = server.insert(ImageAsset::solid(16, 16, [255, 64, 32, 255]));
        server.pump(&mut res);

        assert_eq!(server.state(&handle), AssetLoadState::Loaded);
        let img = server.get(&handle).unwrap();
        assert_eq!((img.width, img.height), (16, 16));
        assert_eq!(res.events::<AssetEvent<ImageAsset>>().unwrap().len(), 1);
        assert!(format!("{server:?}").contains("AssetServer"));
    }

    #[test]
    fn indexed_png8_preserves_raw_r8_palette_indices_without_rgba_expansion() {
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 4, 1);
            enc.set_color(png::ColorType::Indexed);
            enc.set_depth(png::BitDepth::Eight);
            // Palette with duplicate RGB entries at indices 1 and 3 — raw indices must still survive!
            enc.set_palette(&[0, 0, 0, 20, 40, 60, 200, 100, 50, 20, 40, 60]);
            enc.set_trns(&[0, 255, 255, 128]);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[0, 1, 2, 3]).unwrap();
        }

        let indexed = IndexedImageAsset::from_png_bytes(&png_bytes).unwrap();
        assert_eq!((indexed.width, indexed.height), (4, 1));
        assert_eq!(indexed.indices_r8, vec![0, 1, 2, 3]);
        assert_eq!(indexed.embedded_palette.len(), 4);
        assert_eq!(indexed.embedded_palette[0], [0, 0, 0, 0]);
        assert_eq!(indexed.embedded_palette[3], [20, 40, 60, 128]);
    }
}
