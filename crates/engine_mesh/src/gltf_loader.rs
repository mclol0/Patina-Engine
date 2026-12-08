//! Pure-Rust `#![forbid(unsafe_code)]` binary glTF 2.0 (`.glb`) loader & `.glb` fixture builder
//! (`ADR-0010` §3.2 Milestones `M1` & `M3` untrusted-input cumulative pre-read caps).
//!
//! Targets self-contained `.glb` assets with embedded `image/png` bufferViews (plus in-crate
//! RFC 4648 Base64 `data:image/png;base64,` / `data:application/octet-stream;base64,` URIs).
//! Non-PNG image encodings (e.g. JPEG/WebP/KTX2) return [`GltfError::UnsupportedImageMime`], and
//! external file URIs return [`GltfError::ExternalUriUnsupported`]. Missing vertex tangents are
//! synthesized using **MikkTSpace-convention** triangle accumulation
//! ([`compute_mikktspace_tangents`]).

use engine_assets::{Asset, AssetServer, Handle, ImageAsset};
use engine_core::{Color, Transform};
use glam::{Mat4, Quat, Vec3};
use serde_json::Value;
use thiserror::Error;

use super::material::{AlphaMode3d, StandardMaterial3d, srgb_channel_to_linear};
use super::vertex::{
    Aabb3d, MeshAsset, SubMesh3d, Vertex3d, compute_mikktspace_tangents, compute_smooth_normals,
    is_mirrored_winding,
};

const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF"
const GLB_CHUNK_JSON: u32 = 0x4E4F_534A; // "JSON"
const GLB_CHUNK_BIN: u32 = 0x004E_4942; // "BIN\0"

const COMP_U8: u64 = 5121;
const COMP_U16: u64 = 5123;
const COMP_U32: u64 = 5125;
const COMP_F32: u64 = 5126;
const MODE_TRIANGLES: u64 = 4;

/// Maximum `.glb` JSON chunk size (`16 MiB`).
pub const MAX_GLTF_JSON_BYTES: usize = 16 * 1024 * 1024;
/// Maximum cumulative buffer payload across a `.glb` (`128 MiB`).
pub const MAX_GLTF_BUFFER_BYTES: usize = 128 * 1024 * 1024;
/// Maximum scene-graph node count (`4,096`).
pub const MAX_GLTF_NODES: usize = 4_096;
/// Maximum scene-graph parent-to-leaf nesting depth (`256`, evaluated iteratively on the heap).
pub const MAX_GLTF_HIERARCHY_DEPTH: usize = 256;
/// Maximum image definitions per `.glb` (`1,024`).
pub const MAX_GLTF_IMAGES: usize = 1_024;
/// Maximum material definitions per `.glb` (`2,048`).
pub const MAX_GLTF_MATERIALS: usize = 2_048;
/// Maximum mesh definitions per `.glb` (`1,024`).
pub const MAX_GLTF_MESHES: usize = 1_024;
/// Maximum primitives per mesh (`256`).
pub const MAX_GLTF_PRIMITIVES_PER_MESH: usize = 256;
/// Maximum cumulative primitives across all meshes in one `.glb` (`2,048`), checked pre-read (`M3`).
pub const MAX_GLTF_TOTAL_PRIMITIVES: usize = 2_048;
/// Maximum vertices in a single glTF primitive (`1,000,000`).
pub const MAX_GLTF_VERTICES_PER_PRIMITIVE: usize = 1_000_000;
/// Maximum cumulative decoded vertices across all primitives in one `.glb` (`2,000,000`),
/// checked before reading or allocating any accessor buffer (`M3` reused-accessor defense).
pub const MAX_GLTF_TOTAL_VERTICES: usize = 2_000_000;
/// Maximum triangle indices in a single glTF primitive (`3,000,000`).
pub const MAX_GLTF_INDICES_PER_PRIMITIVE: usize = 3_000_000;
/// Maximum cumulative decoded triangle indices across all primitives in one `.glb` (`6,000,000`),
/// checked before reading or allocating any accessor buffer (`M3` reused-accessor defense).
pub const MAX_GLTF_TOTAL_INDICES: usize = 6_000_000;
/// Maximum cumulative submesh draw instances across all scene-graph nodes (`16,384`, `M3`).
pub const MAX_GLTF_SCENE_SUBMESH_INSTANCES: usize = 16_384;
/// Maximum PNG width or height in texels (`4,096`), checked via `IHDR` before decoding.
pub const MAX_GLTF_IMAGE_DIMENSION: u32 = 4_096;
/// Maximum decoded RGBA8 byte footprint for a single image (`64 MiB`).
pub const MAX_GLTF_IMAGE_RGBA_BYTES: usize = 64 * 1024 * 1024;
/// Maximum cumulative decoded RGBA8 byte footprint across all images in one `.glb` (`128 MiB`),
/// checked via PNG `IHDR` headers across all images before decoding any pixel buffer.
pub const MAX_GLTF_TOTAL_IMAGE_BYTES: usize = 128 * 1024 * 1024;

/// Typed errors raised while decoding a `.glb` asset (`ADR-0010` §3.2).
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum GltfError {
    /// Truncated or invalid `.glb` binary container header or chunk.
    #[error("invalid GLB binary container: {0}")]
    InvalidGlbHeader(String),
    /// Malformed JSON chunk.
    #[error("glTF JSON syntax error: {0}")]
    JsonSyntax(String),
    /// Unsupported or missing glTF `asset.version` (expected `"2.0"` / `2.x`).
    #[error("unsupported glTF asset version: {0}")]
    UnsupportedVersion(String),
    /// Non-PNG image MIME type encountered (Slice 1 supports `image/png` only).
    #[error("unsupported glTF image MIME type `{0}` (Slice 1 supports embedded image/png only)")]
    UnsupportedImageMime(String),
    /// External `.bin` or image file URI encountered (`AssetServer::load_with_decoder` is single-file).
    #[error("external glTF URI `{0}` is unsupported (pack a self-contained .glb with PNGs)")]
    ExternalUriUnsupported(String),
    /// Missing or out-of-range buffer / bufferView / accessor / mesh / node reference.
    #[error("invalid glTF index or byte range: {0}")]
    InvalidReference(String),
    /// Unsupported primitive topology mode (Slice 1 supports `TRIANGLES`, mode `4`).
    #[error("unsupported glTF primitive mode {0} (expected TRIANGLES = 4)")]
    UnsupportedPrimitiveMode(u64),
    /// Unsupported accessor componentType or element type.
    #[error("unsupported glTF accessor format: {0}")]
    UnsupportedAccessorFormat(String),
    /// Invalid RFC 4648 Base64 `data:` URI.
    #[error("glTF data URI base64 decode failed: {0}")]
    Base64Decode(String),
    /// Embedded PNG failed to decode.
    #[error("glTF PNG image decode failed: {0}")]
    ImageDecode(String),
    /// Node hierarchy contains a cycle or multiple parents.
    #[error("glTF node hierarchy contains a cycle involving node {0}")]
    NodeCycle(usize),
    /// Asset exceeds a safety / memory / hierarchy-depth cap (`MAX_GLTF_*`).
    #[error("glTF resource limit exceeded: {0}")]
    LimitExceeded(String),
}

/// Backwards-compatible alias for [`GltfError`].
pub type GltfLoadError = GltfError;

/// Decoded material parameters and image-table indices prior to [`AssetServer`] registration.
#[derive(Debug, Clone)]
pub struct DecodedGltfMaterial {
    /// Material scalar parameters.
    pub material: StandardMaterial3d,
    /// Optional index into [`DecodedGltfDocument::images`] for `base_color_texture`.
    pub base_color_image: Option<usize>,
    /// Optional index into [`DecodedGltfDocument::images`] for `metallic_roughness_texture`.
    pub metallic_roughness_image: Option<usize>,
    /// Optional index into [`DecodedGltfDocument::images`] for `normal_texture`.
    pub normal_image: Option<usize>,
    /// Optional index into [`DecodedGltfDocument::images`] for `occlusion_texture`.
    pub occlusion_image: Option<usize>,
    /// Optional index into [`DecodedGltfDocument::images`] for `emissive_texture`.
    pub emissive_image: Option<usize>,
}

/// One node in a glTF 2.0 scene graph with local TRS [`Transform`], exact `local_matrix`,
/// propagated `world_matrix`, and precomputed [`Self::mirrored_winding`] flag (`ADR-0010` §3.2).
#[derive(Debug, Clone)]
pub struct GltfNode {
    /// Optional authored node name.
    pub name: Option<String>,
    /// Best-fit local TRS transform relative to `parent`.
    pub local_transform: Transform,
    /// Exact local 4×4 matrix from authored `"matrix"` or TRS.
    pub local_matrix: Mat4,
    /// Propagated world 4×4 matrix from scene root (`parent_world * local_matrix`).
    pub world_matrix: Mat4,
    /// `true` when `is_mirrored_winding(world_matrix)` (`det(M_3x3) < 0.0`, requiring `FrontFace::Cw`).
    pub mirrored_winding: bool,
    /// Parent node index (`None` for root nodes).
    pub parent: Option<usize>,
    /// Child node indices.
    pub children: Vec<usize>,
    /// Optional index into [`DecodedGltfDocument::meshes`].
    pub mesh_index: Option<usize>,
}

/// GPU-free decoded `.glb` payload (usable on worker threads or inside `AssetServer::load_with_decoder`).
#[derive(Debug, Clone)]
pub struct DecodedGltfDocument {
    /// Decoded `RGBA8` PNG images.
    pub images: Vec<ImageAsset>,
    /// Decoded materials + image index links.
    pub materials: Vec<DecodedGltfMaterial>,
    /// Decoded multi-submesh [`MeshAsset`]s.
    pub meshes: Vec<MeshAsset>,
    /// For each mesh `m`, maps `SubMesh3d::material_slot` -> index into `self.materials`.
    pub mesh_material_indices: Vec<Vec<usize>>,
    /// Scene graph nodes with propagated `world_matrix` and `mirrored_winding`.
    pub nodes: Vec<GltfNode>,
    /// Root node indices of the active scene.
    pub scene_roots: Vec<usize>,
}

impl Asset for DecodedGltfDocument {}

/// Registered glTF 2.0 scene asset holding live [`Handle`]s in [`AssetServer`].
#[derive(Debug, Clone)]
pub struct GltfSceneAsset {
    /// Registered image handles.
    pub images: Vec<Handle<ImageAsset>>,
    /// Registered material handles.
    pub materials: Vec<Handle<StandardMaterial3d>>,
    /// Registered mesh handles.
    pub meshes: Vec<Handle<MeshAsset>>,
    /// Per-mesh material handle list indexed by `SubMesh3d::material_slot`.
    pub mesh_materials: Vec<Vec<Handle<StandardMaterial3d>>>,
    /// Scene graph nodes with propagated `world_matrix` and `mirrored_winding`.
    pub nodes: Vec<GltfNode>,
    /// Root node indices of the active scene.
    pub scene_roots: Vec<usize>,
}

impl Asset for GltfSceneAsset {}

impl DecodedGltfDocument {
    /// Registers all decoded images, materials, and meshes into `assets`.
    pub fn register(self, assets: &mut AssetServer) -> GltfSceneAsset {
        let images: Vec<Handle<ImageAsset>> = self
            .images
            .into_iter()
            .map(|img| assets.insert(img))
            .collect();
        let materials: Vec<Handle<StandardMaterial3d>> = self
            .materials
            .into_iter()
            .map(|mut dm| {
                dm.material.base_color_texture =
                    dm.base_color_image.and_then(|i| images.get(i).cloned());
                dm.material.metallic_roughness_texture = dm
                    .metallic_roughness_image
                    .and_then(|i| images.get(i).cloned());
                dm.material.normal_texture = dm.normal_image.and_then(|i| images.get(i).cloned());
                dm.material.occlusion_texture =
                    dm.occlusion_image.and_then(|i| images.get(i).cloned());
                dm.material.emissive_texture =
                    dm.emissive_image.and_then(|i| images.get(i).cloned());
                assets.insert(dm.material)
            })
            .collect();
        let meshes: Vec<Handle<MeshAsset>> =
            self.meshes.into_iter().map(|m| assets.insert(m)).collect();
        let mesh_materials: Vec<Vec<Handle<StandardMaterial3d>>> = self
            .mesh_material_indices
            .into_iter()
            .map(|slots| {
                slots
                    .into_iter()
                    .filter_map(|mi| materials.get(mi).cloned())
                    .collect()
            })
            .collect();
        GltfSceneAsset {
            images,
            materials,
            meshes,
            mesh_materials,
            nodes: self.nodes,
            scene_roots: self.scene_roots,
        }
    }
}

/// Decodes a binary glTF 2.0 (`.glb`) byte slice without touching the GPU or filesystem.
pub fn decode_glb_bytes(bytes: &[u8]) -> Result<DecodedGltfDocument, GltfError> {
    if bytes.len() < 20 {
        return Err(GltfError::InvalidGlbHeader(format!(
            "file too short ({} bytes, minimum 20)",
            bytes.len()
        )));
    }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if magic != GLB_MAGIC {
        return Err(GltfError::InvalidGlbHeader(format!(
            "bad magic 0x{magic:08x} (expected 0x{GLB_MAGIC:08x})"
        )));
    }
    let container_version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if container_version != 2 {
        return Err(GltfError::InvalidGlbHeader(format!(
            "unsupported GLB container version {container_version} (expected 2)"
        )));
    }
    let declared_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if declared_len > bytes.len() || declared_len < 20 {
        return Err(GltfError::InvalidGlbHeader(format!(
            "declared length {declared_len} invalid for {} available bytes",
            bytes.len()
        )));
    }

    let mut cursor = 12usize;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin_chunk: Option<&[u8]> = None;

    while cursor + 8 <= declared_len {
        let chunk_len = u32::from_le_bytes([
            bytes[cursor],
            bytes[cursor + 1],
            bytes[cursor + 2],
            bytes[cursor + 3],
        ]) as usize;
        let chunk_type = u32::from_le_bytes([
            bytes[cursor + 4],
            bytes[cursor + 5],
            bytes[cursor + 6],
            bytes[cursor + 7],
        ]);
        cursor += 8;
        let end = cursor
            .checked_add(chunk_len)
            .ok_or_else(|| GltfError::InvalidGlbHeader("chunk length integer overflow".into()))?;
        if end > declared_len {
            return Err(GltfError::InvalidGlbHeader(format!(
                "chunk end {end} exceeds GLB declared length {declared_len}"
            )));
        }
        match chunk_type {
            GLB_CHUNK_JSON if json_chunk.is_none() => json_chunk = Some(&bytes[cursor..end]),
            GLB_CHUNK_BIN if bin_chunk.is_none() => bin_chunk = Some(&bytes[cursor..end]),
            _ => {}
        }
        cursor = end;
    }

    let json_bytes = json_chunk
        .ok_or_else(|| GltfError::InvalidGlbHeader("missing required JSON chunk".into()))?;
    if json_bytes.len() > MAX_GLTF_JSON_BYTES {
        return Err(GltfError::LimitExceeded(format!(
            "JSON chunk size {} exceeds maximum {MAX_GLTF_JSON_BYTES}",
            json_bytes.len()
        )));
    }
    let root: Value =
        serde_json::from_slice(json_bytes).map_err(|e| GltfError::JsonSyntax(e.to_string()))?;
    parse_gltf_document(&root, bin_chunk)
}

/// Decodes a `.glb` byte slice and registers all images, materials, and meshes in `assets`.
pub fn load_glb_from_bytes(
    bytes: &[u8],
    assets: &mut AssetServer,
) -> Result<GltfSceneAsset, GltfError> {
    Ok(decode_glb_bytes(bytes)?.register(assets))
}

#[derive(Clone, Copy)]
struct BufferViewDesc {
    buffer: usize,
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

#[derive(Clone, Copy)]
struct AccessorDesc<'a> {
    buffer_view: Option<usize>,
    byte_offset: usize,
    component_type: u64,
    count: usize,
    kind: &'a str,
    normalized: bool,
}

fn parse_gltf_document(
    root: &Value,
    glb_bin: Option<&[u8]>,
) -> Result<DecodedGltfDocument, GltfError> {
    let version = root
        .get("asset")
        .and_then(|a| a.get("version"))
        .and_then(Value::as_str)
        .ok_or_else(|| GltfError::UnsupportedVersion("missing asset.version".into()))?;
    if !version.starts_with("2.") {
        return Err(GltfError::UnsupportedVersion(version.to_string()));
    }

    // 1. Buffers (GLB BIN chunk or embedded RFC 4648 data: URI; external URIs rejected explicitly).
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    let mut total_buffer_bytes: usize = 0;
    if let Some(arr) = root.get("buffers").and_then(Value::as_array) {
        for (bi, b) in arr.iter().enumerate() {
            let declared_len_u64 = b
                .get("byteLength")
                .and_then(Value::as_u64)
                .ok_or_else(|| GltfError::InvalidReference(format!("buffers[{bi}].byteLength")))?;
            if declared_len_u64 > MAX_GLTF_BUFFER_BYTES as u64 {
                return Err(GltfError::LimitExceeded(format!(
                    "buffers[{bi}].byteLength {declared_len_u64} exceeds maximum {MAX_GLTF_BUFFER_BYTES}"
                )));
            }
            let declared_len = declared_len_u64 as usize;
            let data = if let Some(uri) = b.get("uri").and_then(Value::as_str) {
                let (_mime, raw) = decode_data_uri_or_reject_external(uri)?;
                raw
            } else if bi == 0 {
                glb_bin
                    .ok_or_else(|| {
                        GltfError::InvalidGlbHeader(
                            "buffers[0] has no uri and GLB has no BIN chunk".into(),
                        )
                    })?
                    .to_vec()
            } else {
                return Err(GltfError::InvalidReference(format!(
                    "buffers[{bi}] omits uri outside buffer 0"
                )));
            };
            if data.len() < declared_len {
                return Err(GltfError::InvalidReference(format!(
                    "buffers[{bi}] has {} bytes < byteLength {declared_len}",
                    data.len()
                )));
            }
            total_buffer_bytes = total_buffer_bytes.saturating_add(data.len());
            if total_buffer_bytes > MAX_GLTF_BUFFER_BYTES {
                return Err(GltfError::LimitExceeded(format!(
                    "cumulative buffer bytes {total_buffer_bytes} exceed maximum {MAX_GLTF_BUFFER_BYTES}"
                )));
            }
            buffers.push(data);
        }
    }

    // 2. BufferViews.
    let mut views: Vec<BufferViewDesc> = Vec::new();
    if let Some(arr) = root.get("bufferViews").and_then(Value::as_array) {
        for (vi, v) in arr.iter().enumerate() {
            let buffer =
                v.get("buffer").and_then(Value::as_u64).ok_or_else(|| {
                    GltfError::InvalidReference(format!("bufferViews[{vi}].buffer"))
                })? as usize;
            let byte_offset = v.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let byte_length = v.get("byteLength").and_then(Value::as_u64).ok_or_else(|| {
                GltfError::InvalidReference(format!("bufferViews[{vi}].byteLength"))
            })? as usize;
            let byte_stride = v
                .get("byteStride")
                .and_then(Value::as_u64)
                .map(|s| s as usize);
            let buf = buffers.get(buffer).ok_or_else(|| {
                GltfError::InvalidReference(format!("bufferViews[{vi}] -> buffer {buffer}"))
            })?;
            if byte_offset.saturating_add(byte_length) > buf.len() {
                return Err(GltfError::InvalidReference(format!(
                    "bufferViews[{vi}] range {byte_offset}..{} exceeds buffer length {}",
                    byte_offset.saturating_add(byte_length),
                    buf.len()
                )));
            }
            views.push(BufferViewDesc {
                buffer,
                byte_offset,
                byte_length,
                byte_stride,
            });
        }
    }

    // 3. Accessors.
    let mut accessors: Vec<AccessorDesc<'_>> = Vec::new();
    if let Some(arr) = root.get("accessors").and_then(Value::as_array) {
        for (ai, a) in arr.iter().enumerate() {
            let buffer_view = a
                .get("bufferView")
                .and_then(Value::as_u64)
                .map(|v| v as usize);
            let byte_offset = a.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let component_type =
                a.get("componentType")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| {
                        GltfError::InvalidReference(format!("accessors[{ai}].componentType"))
                    })?;
            let count = a
                .get("count")
                .and_then(Value::as_u64)
                .ok_or_else(|| GltfError::InvalidReference(format!("accessors[{ai}].count")))?
                as usize;
            let kind = a
                .get("type")
                .and_then(Value::as_str)
                .ok_or_else(|| GltfError::InvalidReference(format!("accessors[{ai}].type")))?;
            let normalized = a
                .get("normalized")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            accessors.push(AccessorDesc {
                buffer_view,
                byte_offset,
                component_type,
                count,
                kind,
                normalized,
            });
        }
    }

    // 4. Images (PNG only; pre-decode IHDR cumulative budget pass across ALL images before any
    //    `png::Decoder` pixel allocation so reused-bufferView image bombs fail with 0 pixel allocs).
    let mut images: Vec<ImageAsset> = Vec::new();
    if let Some(arr) = root.get("images").and_then(Value::as_array) {
        if arr.len() > MAX_GLTF_IMAGES {
            return Err(GltfError::LimitExceeded(format!(
                "images.len() {} exceeds maximum {MAX_GLTF_IMAGES}",
                arr.len()
            )));
        }
        enum ImageSource<'a> {
            Slice(&'a [u8]),
            Owned(Vec<u8>),
        }
        impl ImageSource<'_> {
            fn as_bytes(&self) -> &[u8] {
                match self {
                    Self::Slice(s) => s,
                    Self::Owned(v) => v.as_slice(),
                }
            }
        }
        let mut pending_pngs: Vec<ImageSource<'_>> = Vec::with_capacity(arr.len());
        let mut total_decoded_image_bytes: usize = 0;

        for (ii, img) in arr.iter().enumerate() {
            let declared_mime = img.get("mimeType").and_then(Value::as_str);
            if let Some(mime) = declared_mime
                && !mime.eq_ignore_ascii_case("image/png")
            {
                return Err(GltfError::UnsupportedImageMime(mime.to_string()));
            }
            let src = if let Some(uri) = img.get("uri").and_then(Value::as_str) {
                let (uri_mime, raw) = decode_data_uri_or_reject_external(uri)?;
                if let Some(m) = uri_mime
                    && !m.is_empty()
                    && !m.eq_ignore_ascii_case("image/png")
                {
                    return Err(GltfError::UnsupportedImageMime(m));
                }
                ImageSource::Owned(raw)
            } else if let Some(bvi) = img.get("bufferView").and_then(Value::as_u64) {
                let bv = views.get(bvi as usize).ok_or_else(|| {
                    GltfError::InvalidReference(format!("images[{ii}] -> bufferView {bvi}"))
                })?;
                ImageSource::Slice(
                    &buffers[bv.buffer][bv.byte_offset..(bv.byte_offset + bv.byte_length)],
                )
            } else {
                return Err(GltfError::InvalidReference(format!(
                    "images[{ii}] specifies neither bufferView nor data URI"
                )));
            };

            let png_bytes = src.as_bytes();
            // Sniff magic bytes when mimeType was omitted so raw JPEG/WebP/KTX2 bufferViews report
            // UnsupportedImageMime cleanly instead of a generic PNG decode failure.
            if png_bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                return Err(GltfError::UnsupportedImageMime("image/jpeg".into()));
            }
            if png_bytes.len() >= 12 && &png_bytes[0..4] == b"RIFF" && &png_bytes[8..12] == b"WEBP"
            {
                return Err(GltfError::UnsupportedImageMime("image/webp".into()));
            }
            if png_bytes.starts_with(&[0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30]) {
                return Err(GltfError::UnsupportedImageMime("image/ktx2".into()));
            }

            let rgba_estimate = validate_png_ihdr_limits(ii, png_bytes)?;
            total_decoded_image_bytes = total_decoded_image_bytes
                .checked_add(rgba_estimate)
                .ok_or_else(|| {
                    GltfError::LimitExceeded("cumulative PNG image size overflow".into())
                })?;
            if total_decoded_image_bytes > MAX_GLTF_TOTAL_IMAGE_BYTES {
                return Err(GltfError::LimitExceeded(format!(
                    "images[{ii}] brings cumulative decoded RGBA size to {total_decoded_image_bytes} bytes (max {MAX_GLTF_TOTAL_IMAGE_BYTES})"
                )));
            }
            pending_pngs.push(src);
        }

        images.reserve(pending_pngs.len());
        for (ii, src) in pending_pngs.iter().enumerate() {
            let decoded = ImageAsset::from_png_bytes(src.as_bytes())
                .map_err(|e| GltfError::ImageDecode(format!("images[{ii}]: {e}")))?;
            images.push(decoded);
        }
    }

    // 5. Textures -> image index lookup.
    let mut texture_sources: Vec<Option<usize>> = Vec::new();
    if let Some(arr) = root.get("textures").and_then(Value::as_array) {
        for t in arr {
            let src = t.get("source").and_then(Value::as_u64).map(|s| s as usize);
            if let Some(si) = src
                && si >= images.len()
            {
                return Err(GltfError::InvalidReference(format!(
                    "texture.source {si} >= images.len() {}",
                    images.len()
                )));
            }
            texture_sources.push(src);
        }
    }
    let resolve_tex = |info: Option<&Value>| -> Result<Option<usize>, GltfError> {
        let Some(obj) = info else {
            return Ok(None);
        };
        let Some(ti) = obj.get("index").and_then(Value::as_u64) else {
            return Ok(None);
        };
        let img_idx = texture_sources
            .get(ti as usize)
            .copied()
            .ok_or_else(|| GltfError::InvalidReference(format!("texture index {ti}")))?;
        Ok(img_idx)
    };

    // 6. Materials.
    let mut materials: Vec<DecodedGltfMaterial> = Vec::new();
    if let Some(arr) = root.get("materials").and_then(Value::as_array) {
        if arr.len() > MAX_GLTF_MATERIALS {
            return Err(GltfError::LimitExceeded(format!(
                "materials.len() {} exceeds maximum {MAX_GLTF_MATERIALS}",
                arr.len()
            )));
        }
        for m in arr {
            let alpha_cutoff = m.get("alphaCutoff").and_then(Value::as_f64).unwrap_or(0.5) as f32;
            let alpha_mode = match m
                .get("alphaMode")
                .and_then(Value::as_str)
                .unwrap_or("OPAQUE")
            {
                "MASK" => AlphaMode3d::Mask(alpha_cutoff),
                "BLEND" => AlphaMode3d::Blend,
                _ => AlphaMode3d::Opaque,
            };
            let mut mat = StandardMaterial3d {
                label: m.get("name").and_then(Value::as_str).map(str::to_owned),
                double_sided: m
                    .get("doubleSided")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                alpha_mode,
                ..StandardMaterial3d::default()
            };

            let mut base_color_image = None;
            let mut metallic_roughness_image = None;
            if let Some(pbr) = m.get("pbrMetallicRoughness") {
                if let Some(bcf) = pbr.get("baseColorFactor").and_then(Value::as_array)
                    && bcf.len() == 4
                {
                    // glTF baseColorFactor is linear RGB! Convert linear -> sRGB Color so
                    // StandardMaterial3d::to_uniform() recovers exact authored linear values.
                    let lr = bcf[0].as_f64().unwrap_or(1.0) as f32;
                    let lg = bcf[1].as_f64().unwrap_or(1.0) as f32;
                    let lb = bcf[2].as_f64().unwrap_or(1.0) as f32;
                    let la = bcf[3].as_f64().unwrap_or(1.0) as f32;
                    mat.base_color = Color::rgba(
                        super::material::linear_channel_to_srgb(lr),
                        super::material::linear_channel_to_srgb(lg),
                        super::material::linear_channel_to_srgb(lb),
                        la,
                    );
                }
                mat.metallic = pbr
                    .get("metallicFactor")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32;
                mat.roughness = pbr
                    .get("roughnessFactor")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32;
                base_color_image = resolve_tex(pbr.get("baseColorTexture"))?;
                metallic_roughness_image = resolve_tex(pbr.get("metallicRoughnessTexture"))?;
            } else {
                // glTF 2.0 default when pbrMetallicRoughness is omitted: metallic = 1, roughness = 1.
                mat.metallic = 1.0;
                mat.roughness = 1.0;
            }

            let normal_info = m.get("normalTexture");
            let normal_image = resolve_tex(normal_info)?;
            if let Some(ni) = normal_info {
                mat.normal_scale = ni.get("scale").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            }

            let occ_info = m.get("occlusionTexture");
            let occlusion_image = resolve_tex(occ_info)?;
            if let Some(oi) = occ_info {
                mat.occlusion_strength =
                    oi.get("strength").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            }

            let emissive_image = resolve_tex(m.get("emissiveTexture"))?;
            if let Some(ef) = m.get("emissiveFactor").and_then(Value::as_array)
                && ef.len() == 3
            {
                let er = ef[0].as_f64().unwrap_or(0.0) as f32;
                let eg = ef[1].as_f64().unwrap_or(0.0) as f32;
                let eb = ef[2].as_f64().unwrap_or(0.0) as f32;
                mat.emissive = Color::rgba(
                    super::material::linear_channel_to_srgb(er),
                    super::material::linear_channel_to_srgb(eg),
                    super::material::linear_channel_to_srgb(eb),
                    1.0,
                );
            }
            if m.get("extensions")
                .and_then(|e| e.get("KHR_materials_unlit"))
                .is_some()
            {
                mat.unlit = true;
            }

            materials.push(DecodedGltfMaterial {
                material: mat,
                base_color_image,
                metallic_roughness_image,
                normal_image,
                occlusion_image,
                emissive_image,
            });
        }
    }

    // 7. Meshes (multi-primitive -> SubMesh3d with MikkTSpace tangent synthesis when omitted).
    let mut meshes: Vec<MeshAsset> = Vec::new();
    let mut mesh_material_indices: Vec<Vec<usize>> = Vec::new();
    let mut fallback_mat_idx: Option<usize> = None;

    if let Some(arr) = root.get("meshes").and_then(Value::as_array) {
        if arr.len() > MAX_GLTF_MESHES {
            return Err(GltfError::LimitExceeded(format!(
                "meshes.len() {} exceeds maximum {MAX_GLTF_MESHES}",
                arr.len()
            )));
        }
        // M3 pre-read document-wide cumulative budget pass (`ADR-0010` §3.2): validate cumulative
        // primitive, vertex, and index counts across ALL meshes/primitives BEFORE reading or
        // allocating a single accessor buffer, defeating reused-accessor amplification bombs.
        validate_mesh_cumulative_budgets_pre_read(arr, &accessors)?;

        for (mi, mesh_val) in arr.iter().enumerate() {
            let label = mesh_val
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let prims = mesh_val
                .get("primitives")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    GltfError::InvalidReference(format!("meshes[{mi}].primitives missing"))
                })?;
            if prims.is_empty() {
                return Err(GltfError::InvalidReference(format!(
                    "meshes[{mi}].primitives is empty"
                )));
            }
            if prims.len() > MAX_GLTF_PRIMITIVES_PER_MESH {
                return Err(GltfError::LimitExceeded(format!(
                    "meshes[{mi}].primitives.len() {} exceeds maximum {MAX_GLTF_PRIMITIVES_PER_MESH}",
                    prims.len()
                )));
            }

            let mut merged_vertices: Vec<Vertex3d> = Vec::new();
            let mut merged_indices: Vec<u32> = Vec::new();
            let mut submeshes: Vec<SubMesh3d> = Vec::new();
            let mut mat_slots: Vec<usize> = Vec::new();

            for (pi, prim) in prims.iter().enumerate() {
                let mode = prim
                    .get("mode")
                    .and_then(Value::as_u64)
                    .unwrap_or(MODE_TRIANGLES);
                if mode != MODE_TRIANGLES {
                    return Err(GltfError::UnsupportedPrimitiveMode(mode));
                }
                let attrs = prim.get("attributes").ok_or_else(|| {
                    GltfError::InvalidReference(format!(
                        "meshes[{mi}].primitives[{pi}].attributes missing"
                    ))
                })?;
                let pos_acc = attrs
                    .get("POSITION")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| {
                        GltfError::InvalidReference(format!(
                            "meshes[{mi}].primitives[{pi}] missing POSITION"
                        ))
                    })? as usize;

                if let Some(acc) = accessors.get(pos_acc)
                    && acc.count > MAX_GLTF_VERTICES_PER_PRIMITIVE
                {
                    return Err(GltfError::LimitExceeded(format!(
                        "meshes[{mi}].primitives[{pi}] vertex count {} exceeds maximum {MAX_GLTF_VERTICES_PER_PRIMITIVE}",
                        acc.count
                    )));
                }
                let positions = read_vec3_f32(pos_acc, &accessors, &views, &buffers)?;
                let vert_count = positions.len();
                if vert_count < 3 {
                    return Err(GltfError::InvalidReference(format!(
                        "meshes[{mi}].primitives[{pi}] has < 3 vertices"
                    )));
                }

                let normals_opt = match attrs.get("NORMAL").and_then(Value::as_u64) {
                    Some(na) => Some(read_vec3_f32(na as usize, &accessors, &views, &buffers)?),
                    None => None,
                };
                let uvs_opt = match attrs.get("TEXCOORD_0").and_then(Value::as_u64) {
                    Some(ua) => Some(read_uv2(ua as usize, &accessors, &views, &buffers)?),
                    None => None,
                };
                let tangents_opt = match attrs.get("TANGENT").and_then(Value::as_u64) {
                    Some(ta) => Some(read_vec4_f32(ta as usize, &accessors, &views, &buffers)?),
                    None => None,
                };
                let colors_opt = match attrs.get("COLOR_0").and_then(Value::as_u64) {
                    Some(ca) => Some(read_color4(ca as usize, &accessors, &views, &buffers)?),
                    None => None,
                };

                let local_indices: Vec<u32> = match prim.get("indices").and_then(Value::as_u64) {
                    Some(ia) => read_indices_u32(ia as usize, &accessors, &views, &buffers)?,
                    None => (0..(vert_count as u32)).collect(),
                };
                if local_indices.len() < 3 || !local_indices.len().is_multiple_of(3) {
                    return Err(GltfError::InvalidReference(format!(
                        "meshes[{mi}].primitives[{pi}] index count {} invalid for TRIANGLES",
                        local_indices.len()
                    )));
                }
                for &idx in &local_indices {
                    if (idx as usize) >= vert_count {
                        return Err(GltfError::InvalidReference(format!(
                            "meshes[{mi}].primitives[{pi}] index {idx} >= vertex count {vert_count}"
                        )));
                    }
                }

                let mut local_verts = Vec::with_capacity(vert_count);
                for (i, &p) in positions.iter().enumerate() {
                    let n = normals_opt
                        .as_ref()
                        .and_then(|v| v.get(i).copied())
                        .unwrap_or([0.0, 1.0, 0.0]);
                    let uv = uvs_opt
                        .as_ref()
                        .and_then(|v| v.get(i).copied())
                        .unwrap_or([0.0, 0.0]);
                    let t = tangents_opt
                        .as_ref()
                        .and_then(|v| v.get(i).copied())
                        .unwrap_or([1.0, 0.0, 0.0, 1.0]);
                    let c = colors_opt
                        .as_ref()
                        .and_then(|v| v.get(i).copied())
                        .unwrap_or([1.0, 1.0, 1.0, 1.0]);
                    local_verts.push(Vertex3d {
                        position: p,
                        normal: n,
                        uv0: uv,
                        tangent: t,
                        color0: c,
                    });
                }

                if normals_opt.is_none() {
                    compute_smooth_normals(&mut local_verts, &local_indices);
                }
                if tangents_opt.is_none() {
                    compute_mikktspace_tangents(&mut local_verts, &local_indices);
                }

                let doc_mat_idx = match prim.get("material").and_then(Value::as_u64) {
                    Some(m_idx) => {
                        let mi_usize = m_idx as usize;
                        if mi_usize >= materials.len() {
                            return Err(GltfError::InvalidReference(format!(
                                "primitive material {mi_usize} >= materials.len() {}",
                                materials.len()
                            )));
                        }
                        mi_usize
                    }
                    None => *fallback_mat_idx.get_or_insert_with(|| {
                        let idx = materials.len();
                        materials.push(DecodedGltfMaterial {
                            material: StandardMaterial3d::default(),
                            base_color_image: None,
                            metallic_roughness_image: None,
                            normal_image: None,
                            occlusion_image: None,
                            emissive_image: None,
                        });
                        idx
                    }),
                };

                let material_slot = mat_slots
                    .iter()
                    .position(|&existing| existing == doc_mat_idx)
                    .unwrap_or_else(|| {
                        let slot = mat_slots.len();
                        mat_slots.push(doc_mat_idx);
                        slot
                    });

                let sub_aabb = Aabb3d::from_points(
                    local_indices
                        .iter()
                        .map(|&i| Vec3::from_array(local_verts[i as usize].position)),
                );
                let base_v = merged_vertices.len() as u32;
                let first_index = merged_indices.len() as u32;
                let index_count = local_indices.len() as u32;
                merged_vertices.extend_from_slice(&local_verts);
                merged_indices.extend(local_indices.into_iter().map(|i| base_v + i));
                submeshes.push(SubMesh3d {
                    first_index,
                    index_count,
                    base_vertex: 0,
                    material_slot,
                    aabb: sub_aabb,
                });
            }

            meshes.push(MeshAsset::from_submeshes(
                merged_vertices,
                merged_indices,
                submeshes,
                label,
            ));
            mesh_material_indices.push(mat_slots);
        }
    }

    // 8. Nodes & iterative cycle- and depth-checked hierarchy propagation + `mirrored_winding`.
    let mut nodes: Vec<GltfNode> = Vec::new();
    let mut total_scene_submesh_instances: usize = 0;
    if let Some(arr) = root.get("nodes").and_then(Value::as_array) {
        if arr.len() > MAX_GLTF_NODES {
            return Err(GltfError::LimitExceeded(format!(
                "nodes.len() {} exceeds maximum {MAX_GLTF_NODES}",
                arr.len()
            )));
        }
        for (ni, n) in arr.iter().enumerate() {
            let name = n.get("name").and_then(Value::as_str).map(str::to_owned);
            let mesh_index = n.get("mesh").and_then(Value::as_u64).map(|m| m as usize);
            if let Some(mi) = mesh_index {
                let Some(mesh_asset) = meshes.get(mi) else {
                    return Err(GltfError::InvalidReference(format!(
                        "nodes[{ni}].mesh {mi} >= meshes.len() {}",
                        meshes.len()
                    )));
                };
                total_scene_submesh_instances = total_scene_submesh_instances
                    .checked_add(mesh_asset.submeshes.len())
                    .ok_or_else(|| {
                        GltfError::LimitExceeded(
                            "cumulative scene submesh instance count overflow".into(),
                        )
                    })?;
                if total_scene_submesh_instances > MAX_GLTF_SCENE_SUBMESH_INSTANCES {
                    return Err(GltfError::LimitExceeded(format!(
                        "nodes[{ni}] brings cumulative scene submesh instances to {total_scene_submesh_instances} (max {MAX_GLTF_SCENE_SUBMESH_INSTANCES})"
                    )));
                }
            }
            let children: Vec<usize> = n
                .get("children")
                .and_then(Value::as_array)
                .map(|c| {
                    c.iter()
                        .filter_map(Value::as_u64)
                        .map(|i| i as usize)
                        .collect()
                })
                .unwrap_or_default();
            let (local_transform, local_matrix) = parse_node_transform(n);
            nodes.push(GltfNode {
                name,
                local_transform,
                local_matrix,
                world_matrix: local_matrix,
                mirrored_winding: is_mirrored_winding(local_matrix),
                parent: None,
                children,
                mesh_index,
            });
        }
    }

    let node_count = nodes.len();
    for parent_idx in 0..node_count {
        let children = nodes[parent_idx].children.clone();
        for child_idx in children {
            if child_idx >= node_count {
                return Err(GltfError::InvalidReference(format!(
                    "node {parent_idx} child {child_idx} >= nodes.len() {node_count}"
                )));
            }
            if nodes[child_idx].parent.is_some() || child_idx == parent_idx {
                return Err(GltfError::NodeCycle(child_idx));
            }
            nodes[child_idx].parent = Some(parent_idx);
        }
    }

    // Propagate world matrices iteratively on an explicit heap stack (zero call-stack recursion!).
    let mut state = vec![0u8; node_count]; // 0=unvisited, 1=visiting, 2=done
    for start in 0..node_count {
        if nodes[start].parent.is_none() {
            propagate_nodes_iterative(start, &mut nodes, &mut state)?;
        }
    }
    if let Some(unreached) = state.iter().position(|&s| s != 2) {
        return Err(GltfError::NodeCycle(unreached));
    }

    let scene_roots: Vec<usize> = if let Some(scenes) = root.get("scenes").and_then(Value::as_array)
    {
        let active = root.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
        scenes
            .get(active)
            .and_then(|s| s.get("nodes"))
            .and_then(Value::as_array)
            .map(|ns| {
                ns.iter()
                    .filter_map(Value::as_u64)
                    .map(|i| i as usize)
                    .filter(|&i| i < node_count)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        (0..node_count)
            .filter(|&i| nodes[i].parent.is_none())
            .collect()
    };

    Ok(DecodedGltfDocument {
        images,
        materials,
        meshes,
        mesh_material_indices,
        nodes,
        scene_roots,
    })
}

/// Validates per-primitive AND document-wide cumulative primitive, vertex, and index budgets across
/// all `meshes[*].primitives[*]` **before** any accessor slice is read or decoded into `Vec`s.
fn validate_mesh_cumulative_budgets_pre_read(
    meshes_arr: &[Value],
    accessors: &[AccessorDesc<'_>],
) -> Result<(), GltfError> {
    let mut total_primitives: usize = 0;
    let mut total_vertices: usize = 0;
    let mut total_indices: usize = 0;

    for (mi, mesh_val) in meshes_arr.iter().enumerate() {
        let prims = mesh_val
            .get("primitives")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                GltfError::InvalidReference(format!("meshes[{mi}].primitives missing"))
            })?;
        if prims.is_empty() {
            return Err(GltfError::InvalidReference(format!(
                "meshes[{mi}].primitives is empty"
            )));
        }
        if prims.len() > MAX_GLTF_PRIMITIVES_PER_MESH {
            return Err(GltfError::LimitExceeded(format!(
                "meshes[{mi}].primitives.len() {} exceeds maximum {MAX_GLTF_PRIMITIVES_PER_MESH}",
                prims.len()
            )));
        }
        total_primitives = total_primitives.checked_add(prims.len()).ok_or_else(|| {
            GltfError::LimitExceeded("cumulative primitive count overflow".into())
        })?;
        if total_primitives > MAX_GLTF_TOTAL_PRIMITIVES {
            return Err(GltfError::LimitExceeded(format!(
                "meshes[{mi}] brings cumulative primitive count to {total_primitives} (max {MAX_GLTF_TOTAL_PRIMITIVES})"
            )));
        }

        for (pi, prim) in prims.iter().enumerate() {
            let mode = prim
                .get("mode")
                .and_then(Value::as_u64)
                .unwrap_or(MODE_TRIANGLES);
            if mode != MODE_TRIANGLES {
                return Err(GltfError::UnsupportedPrimitiveMode(mode));
            }
            let attrs = prim.get("attributes").ok_or_else(|| {
                GltfError::InvalidReference(format!(
                    "meshes[{mi}].primitives[{pi}].attributes missing"
                ))
            })?;
            let pos_acc_idx = attrs
                .get("POSITION")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    GltfError::InvalidReference(format!(
                        "meshes[{mi}].primitives[{pi}] missing POSITION"
                    ))
                })? as usize;
            let pos_acc = accessors
                .get(pos_acc_idx)
                .ok_or_else(|| GltfError::InvalidReference(format!("accessor {pos_acc_idx}")))?;
            if pos_acc.count > MAX_GLTF_VERTICES_PER_PRIMITIVE {
                return Err(GltfError::LimitExceeded(format!(
                    "meshes[{mi}].primitives[{pi}] vertex count {} exceeds maximum {MAX_GLTF_VERTICES_PER_PRIMITIVE}",
                    pos_acc.count
                )));
            }
            total_vertices = total_vertices.checked_add(pos_acc.count).ok_or_else(|| {
                GltfError::LimitExceeded("cumulative vertex count overflow".into())
            })?;
            if total_vertices > MAX_GLTF_TOTAL_VERTICES {
                return Err(GltfError::LimitExceeded(format!(
                    "meshes[{mi}].primitives[{pi}] brings cumulative vertex count to {total_vertices} (max {MAX_GLTF_TOTAL_VERTICES})"
                )));
            }

            // Ensure secondary vertex-attribute accessors match `POSITION` count pre-read so a
            // mismatched secondary attribute cannot over-allocate before primitive assembly.
            for attr_key in ["NORMAL", "TEXCOORD_0", "TANGENT", "COLOR_0"] {
                if let Some(attr_idx) = attrs.get(attr_key).and_then(Value::as_u64) {
                    let attr_acc = accessors.get(attr_idx as usize).ok_or_else(|| {
                        GltfError::InvalidReference(format!("accessor {attr_idx}"))
                    })?;
                    if attr_acc.count != pos_acc.count {
                        return Err(GltfError::InvalidReference(format!(
                            "meshes[{mi}].primitives[{pi}] attribute {attr_key} count {} != POSITION count {}",
                            attr_acc.count, pos_acc.count
                        )));
                    }
                }
            }

            let prim_indices = match prim.get("indices").and_then(Value::as_u64) {
                Some(ia) => {
                    let idx_acc = accessors
                        .get(ia as usize)
                        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {ia}")))?;
                    if idx_acc.count > MAX_GLTF_INDICES_PER_PRIMITIVE {
                        return Err(GltfError::LimitExceeded(format!(
                            "meshes[{mi}].primitives[{pi}] index count {} exceeds maximum {MAX_GLTF_INDICES_PER_PRIMITIVE}",
                            idx_acc.count
                        )));
                    }
                    idx_acc.count
                }
                None => pos_acc.count,
            };
            total_indices = total_indices.checked_add(prim_indices).ok_or_else(|| {
                GltfError::LimitExceeded("cumulative index count overflow".into())
            })?;
            if total_indices > MAX_GLTF_TOTAL_INDICES {
                return Err(GltfError::LimitExceeded(format!(
                    "meshes[{mi}].primitives[{pi}] brings cumulative index count to {total_indices} (max {MAX_GLTF_TOTAL_INDICES})"
                )));
            }
        }
    }
    Ok(())
}

/// Inspects the 8-byte PNG signature and 13-byte `IHDR` header before invoking `png::Decoder`,
/// rejecting oversized images (`> 4096×4096` or `> 64 MiB` RGBA) before any pixel buffer allocates.
fn validate_png_ihdr_limits(image_index: usize, png_bytes: &[u8]) -> Result<usize, GltfError> {
    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if png_bytes.len() < 33 || png_bytes[0..8] != PNG_SIG {
        return Err(GltfError::ImageDecode(format!(
            "images[{image_index}]: invalid or truncated PNG signature"
        )));
    }
    let ihdr_len = u32::from_be_bytes([png_bytes[8], png_bytes[9], png_bytes[10], png_bytes[11]]);
    if &png_bytes[12..16] != b"IHDR" || ihdr_len != 13 {
        return Err(GltfError::ImageDecode(format!(
            "images[{image_index}]: missing or invalid 13-byte PNG IHDR chunk"
        )));
    }
    let width = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let height = u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    if width == 0 || height == 0 {
        return Err(GltfError::ImageDecode(format!(
            "images[{image_index}]: zero-dimension PNG ({width}x{height})"
        )));
    }
    if width > MAX_GLTF_IMAGE_DIMENSION || height > MAX_GLTF_IMAGE_DIMENSION {
        return Err(GltfError::LimitExceeded(format!(
            "images[{image_index}] PNG dimensions {width}x{height} exceed maximum {MAX_GLTF_IMAGE_DIMENSION}x{MAX_GLTF_IMAGE_DIMENSION}"
        )));
    }
    let rgba_bytes = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    if rgba_bytes > MAX_GLTF_IMAGE_RGBA_BYTES as u64 {
        return Err(GltfError::LimitExceeded(format!(
            "images[{image_index}] decoded RGBA size {rgba_bytes} exceeds maximum {MAX_GLTF_IMAGE_RGBA_BYTES}"
        )));
    }
    Ok(rgba_bytes as usize)
}

enum NodeVisitOp {
    Enter {
        idx: usize,
        parent_world: Mat4,
        depth: usize,
    },
    Exit {
        idx: usize,
    },
}

/// Iterative heap-allocated 3-colour DFS world-matrix propagation with hard `MAX_GLTF_HIERARCHY_DEPTH`
/// cap (`O(1)` OS thread call-stack usage regardless of node count or nesting depth).
fn propagate_nodes_iterative(
    root_idx: usize,
    nodes: &mut [GltfNode],
    state: &mut [u8],
) -> Result<(), GltfError> {
    let mut stack = Vec::with_capacity(64);
    stack.push(NodeVisitOp::Enter {
        idx: root_idx,
        parent_world: Mat4::IDENTITY,
        depth: 1,
    });

    while let Some(op) = stack.pop() {
        match op {
            NodeVisitOp::Enter {
                idx,
                parent_world,
                depth,
            } => {
                if state[idx] == 1 {
                    return Err(GltfError::NodeCycle(idx));
                }
                if state[idx] == 2 {
                    continue;
                }
                if depth > MAX_GLTF_HIERARCHY_DEPTH {
                    return Err(GltfError::LimitExceeded(format!(
                        "node hierarchy depth {depth} at node {idx} exceeds maximum {MAX_GLTF_HIERARCHY_DEPTH}"
                    )));
                }
                state[idx] = 1;
                let world = parent_world * nodes[idx].local_matrix;
                nodes[idx].world_matrix = world;
                nodes[idx].mirrored_winding = is_mirrored_winding(world);
                stack.push(NodeVisitOp::Exit { idx });
                for &child in nodes[idx].children.iter().rev() {
                    stack.push(NodeVisitOp::Enter {
                        idx: child,
                        parent_world: world,
                        depth: depth + 1,
                    });
                }
            }
            NodeVisitOp::Exit { idx } => {
                state[idx] = 2;
            }
        }
    }
    Ok(())
}

fn parse_node_transform(n: &Value) -> (Transform, Mat4) {
    if let Some(m_arr) = n.get("matrix").and_then(Value::as_array)
        && m_arr.len() == 16
    {
        let mut cols = [0.0f32; 16];
        for (i, v) in m_arr.iter().enumerate() {
            cols[i] = v.as_f64().unwrap_or(0.0) as f32;
        }
        let mat = Mat4::from_cols_array(&cols);
        let (scale, rotation, position) = mat.to_scale_rotation_translation();
        return (
            Transform {
                position,
                rotation,
                scale,
            },
            mat,
        );
    }
    let position = n
        .get("translation")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 3)
        .map(|a| {
            Vec3::new(
                a[0].as_f64().unwrap_or(0.0) as f32,
                a[1].as_f64().unwrap_or(0.0) as f32,
                a[2].as_f64().unwrap_or(0.0) as f32,
            )
        })
        .unwrap_or(Vec3::ZERO);
    let rotation = n
        .get("rotation")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 4)
        .map(|a| {
            Quat::from_xyzw(
                a[0].as_f64().unwrap_or(0.0) as f32,
                a[1].as_f64().unwrap_or(0.0) as f32,
                a[2].as_f64().unwrap_or(0.0) as f32,
                a[3].as_f64().unwrap_or(1.0) as f32,
            )
            .normalize()
        })
        .unwrap_or(Quat::IDENTITY);
    let scale = n
        .get("scale")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 3)
        .map(|a| {
            Vec3::new(
                a[0].as_f64().unwrap_or(1.0) as f32,
                a[1].as_f64().unwrap_or(1.0) as f32,
                a[2].as_f64().unwrap_or(1.0) as f32,
            )
        })
        .unwrap_or(Vec3::ONE);
    let tf = Transform {
        position,
        rotation,
        scale,
    };
    let mat = Mat4::from_scale_rotation_translation(scale, rotation, position);
    (tf, mat)
}

fn accessor_slice<'a>(
    acc_idx: usize,
    elem_bytes: usize,
    accessors: &[AccessorDesc<'_>],
    views: &[BufferViewDesc],
    buffers: &'a [Vec<u8>],
) -> Result<(&'a [u8], usize, usize), GltfError> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {acc_idx}")))?;
    if acc.count > MAX_GLTF_INDICES_PER_PRIMITIVE {
        return Err(GltfError::LimitExceeded(format!(
            "accessor {acc_idx} count {} exceeds maximum {MAX_GLTF_INDICES_PER_PRIMITIVE}",
            acc.count
        )));
    }
    let bv_idx = acc.buffer_view.ok_or_else(|| {
        GltfError::UnsupportedAccessorFormat(format!("sparse/zero accessor {acc_idx} unsupported"))
    })?;
    let bv = views
        .get(bv_idx)
        .ok_or_else(|| GltfError::InvalidReference(format!("bufferView {bv_idx}")))?;
    let stride = bv.byte_stride.unwrap_or(elem_bytes);
    if stride < elem_bytes {
        return Err(GltfError::InvalidReference(format!(
            "bufferView {bv_idx} stride {stride} < element size {elem_bytes}"
        )));
    }
    let start = bv.byte_offset.saturating_add(acc.byte_offset);
    let needed = if acc.count == 0 {
        0
    } else {
        (acc.count - 1)
            .saturating_mul(stride)
            .saturating_add(elem_bytes)
    };
    let view_end = bv.byte_offset.saturating_add(bv.byte_length);
    if start.saturating_add(needed) > view_end {
        return Err(GltfError::InvalidReference(format!(
            "accessor {acc_idx} exceeds bufferView {bv_idx}"
        )));
    }
    Ok((
        &buffers[bv.buffer][start..(start + needed)],
        stride,
        acc.count,
    ))
}

fn read_vec3_f32(
    acc_idx: usize,
    accessors: &[AccessorDesc<'_>],
    views: &[BufferViewDesc],
    buffers: &[Vec<u8>],
) -> Result<Vec<[f32; 3]>, GltfError> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {acc_idx}")))?;
    if acc.kind != "VEC3" || acc.component_type != COMP_F32 {
        return Err(GltfError::UnsupportedAccessorFormat(format!(
            "expected VEC3/FLOAT on accessor {acc_idx}, got {}/{}",
            acc.kind, acc.component_type
        )));
    }
    let (slice, stride, count) = accessor_slice(acc_idx, 12, accessors, views, buffers)?;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = i * stride;
        out.push([
            f32::from_le_bytes([slice[off], slice[off + 1], slice[off + 2], slice[off + 3]]),
            f32::from_le_bytes([
                slice[off + 4],
                slice[off + 5],
                slice[off + 6],
                slice[off + 7],
            ]),
            f32::from_le_bytes([
                slice[off + 8],
                slice[off + 9],
                slice[off + 10],
                slice[off + 11],
            ]),
        ]);
    }
    Ok(out)
}

fn read_vec4_f32(
    acc_idx: usize,
    accessors: &[AccessorDesc<'_>],
    views: &[BufferViewDesc],
    buffers: &[Vec<u8>],
) -> Result<Vec<[f32; 4]>, GltfError> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {acc_idx}")))?;
    if acc.kind != "VEC4" || acc.component_type != COMP_F32 {
        return Err(GltfError::UnsupportedAccessorFormat(format!(
            "expected VEC4/FLOAT on accessor {acc_idx}, got {}/{}",
            acc.kind, acc.component_type
        )));
    }
    let (slice, stride, count) = accessor_slice(acc_idx, 16, accessors, views, buffers)?;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = i * stride;
        out.push([
            f32::from_le_bytes([slice[off], slice[off + 1], slice[off + 2], slice[off + 3]]),
            f32::from_le_bytes([
                slice[off + 4],
                slice[off + 5],
                slice[off + 6],
                slice[off + 7],
            ]),
            f32::from_le_bytes([
                slice[off + 8],
                slice[off + 9],
                slice[off + 10],
                slice[off + 11],
            ]),
            f32::from_le_bytes([
                slice[off + 12],
                slice[off + 13],
                slice[off + 14],
                slice[off + 15],
            ]),
        ]);
    }
    Ok(out)
}

fn read_uv2(
    acc_idx: usize,
    accessors: &[AccessorDesc<'_>],
    views: &[BufferViewDesc],
    buffers: &[Vec<u8>],
) -> Result<Vec<[f32; 2]>, GltfError> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {acc_idx}")))?;
    if acc.kind != "VEC2" {
        return Err(GltfError::UnsupportedAccessorFormat(format!(
            "expected VEC2 UV on accessor {acc_idx}, got {}",
            acc.kind
        )));
    }
    match (acc.component_type, acc.normalized) {
        (COMP_F32, _) => {
            let (slice, stride, count) = accessor_slice(acc_idx, 8, accessors, views, buffers)?;
            let mut out = Vec::with_capacity(count);
            for i in 0..count {
                let off = i * stride;
                out.push([
                    f32::from_le_bytes([
                        slice[off],
                        slice[off + 1],
                        slice[off + 2],
                        slice[off + 3],
                    ]),
                    f32::from_le_bytes([
                        slice[off + 4],
                        slice[off + 5],
                        slice[off + 6],
                        slice[off + 7],
                    ]),
                ]);
            }
            Ok(out)
        }
        (COMP_U8, true) => {
            let (slice, stride, count) = accessor_slice(acc_idx, 2, accessors, views, buffers)?;
            Ok((0..count)
                .map(|i| {
                    let off = i * stride;
                    [
                        f32::from(slice[off]) / 255.0,
                        f32::from(slice[off + 1]) / 255.0,
                    ]
                })
                .collect())
        }
        (COMP_U16, true) => {
            let (slice, stride, count) = accessor_slice(acc_idx, 4, accessors, views, buffers)?;
            Ok((0..count)
                .map(|i| {
                    let off = i * stride;
                    let u = u16::from_le_bytes([slice[off], slice[off + 1]]);
                    let v = u16::from_le_bytes([slice[off + 2], slice[off + 3]]);
                    [f32::from(u) / 65535.0, f32::from(v) / 65535.0]
                })
                .collect())
        }
        _ => Err(GltfError::UnsupportedAccessorFormat(format!(
            "unsupported UV componentType {} (normalized={})",
            acc.component_type, acc.normalized
        ))),
    }
}

fn read_color4(
    acc_idx: usize,
    accessors: &[AccessorDesc<'_>],
    views: &[BufferViewDesc],
    buffers: &[Vec<u8>],
) -> Result<Vec<[f32; 4]>, GltfError> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {acc_idx}")))?;
    let comps = match acc.kind {
        "VEC3" => 3usize,
        "VEC4" => 4usize,
        _ => {
            return Err(GltfError::UnsupportedAccessorFormat(format!(
                "expected VEC3/VEC4 COLOR_0, got {}",
                acc.kind
            )));
        }
    };
    match (acc.component_type, acc.normalized) {
        (COMP_F32, _) => {
            let (slice, stride, count) =
                accessor_slice(acc_idx, comps * 4, accessors, views, buffers)?;
            Ok((0..count)
                .map(|i| {
                    let off = i * stride;
                    let r = f32::from_le_bytes([
                        slice[off],
                        slice[off + 1],
                        slice[off + 2],
                        slice[off + 3],
                    ]);
                    let g = f32::from_le_bytes([
                        slice[off + 4],
                        slice[off + 5],
                        slice[off + 6],
                        slice[off + 7],
                    ]);
                    let b = f32::from_le_bytes([
                        slice[off + 8],
                        slice[off + 9],
                        slice[off + 10],
                        slice[off + 11],
                    ]);
                    let a = if comps == 4 {
                        f32::from_le_bytes([
                            slice[off + 12],
                            slice[off + 13],
                            slice[off + 14],
                            slice[off + 15],
                        ])
                    } else {
                        1.0
                    };
                    [r, g, b, a]
                })
                .collect())
        }
        (COMP_U8, true) => {
            let (slice, stride, count) = accessor_slice(acc_idx, comps, accessors, views, buffers)?;
            Ok((0..count)
                .map(|i| {
                    let off = i * stride;
                    [
                        f32::from(slice[off]) / 255.0,
                        f32::from(slice[off + 1]) / 255.0,
                        f32::from(slice[off + 2]) / 255.0,
                        if comps == 4 {
                            f32::from(slice[off + 3]) / 255.0
                        } else {
                            1.0
                        },
                    ]
                })
                .collect())
        }
        (COMP_U16, true) => {
            let (slice, stride, count) =
                accessor_slice(acc_idx, comps * 2, accessors, views, buffers)?;
            Ok((0..count)
                .map(|i| {
                    let off = i * stride;
                    let r = u16::from_le_bytes([slice[off], slice[off + 1]]);
                    let g = u16::from_le_bytes([slice[off + 2], slice[off + 3]]);
                    let b = u16::from_le_bytes([slice[off + 4], slice[off + 5]]);
                    let a = if comps == 4 {
                        f32::from(u16::from_le_bytes([slice[off + 6], slice[off + 7]])) / 65535.0
                    } else {
                        1.0
                    };
                    [
                        f32::from(r) / 65535.0,
                        f32::from(g) / 65535.0,
                        f32::from(b) / 65535.0,
                        a,
                    ]
                })
                .collect())
        }
        _ => Err(GltfError::UnsupportedAccessorFormat(format!(
            "unsupported COLOR_0 componentType {}",
            acc.component_type
        ))),
    }
}

fn read_indices_u32(
    acc_idx: usize,
    accessors: &[AccessorDesc<'_>],
    views: &[BufferViewDesc],
    buffers: &[Vec<u8>],
) -> Result<Vec<u32>, GltfError> {
    let acc = accessors
        .get(acc_idx)
        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {acc_idx}")))?;
    if acc.kind != "SCALAR" {
        return Err(GltfError::UnsupportedAccessorFormat(format!(
            "index accessor {acc_idx} must be SCALAR, got {}",
            acc.kind
        )));
    }
    match acc.component_type {
        COMP_U8 => {
            let (slice, stride, count) = accessor_slice(acc_idx, 1, accessors, views, buffers)?;
            Ok((0..count).map(|i| u32::from(slice[i * stride])).collect())
        }
        COMP_U16 => {
            let (slice, stride, count) = accessor_slice(acc_idx, 2, accessors, views, buffers)?;
            Ok((0..count)
                .map(|i| {
                    let off = i * stride;
                    u32::from(u16::from_le_bytes([slice[off], slice[off + 1]]))
                })
                .collect())
        }
        COMP_U32 => {
            let (slice, stride, count) = accessor_slice(acc_idx, 4, accessors, views, buffers)?;
            Ok((0..count)
                .map(|i| {
                    let off = i * stride;
                    u32::from_le_bytes([slice[off], slice[off + 1], slice[off + 2], slice[off + 3]])
                })
                .collect())
        }
        other => Err(GltfError::UnsupportedAccessorFormat(format!(
            "unsupported index componentType {other}"
        ))),
    }
}

/// Decodes an embedded `data:[<mime>];base64,<payload>` URI or rejects external file/HTTP URIs
/// with [`GltfError::ExternalUriUnsupported`].
fn decode_data_uri_or_reject_external(uri: &str) -> Result<(Option<String>, Vec<u8>), GltfError> {
    let Some(rest) = uri.strip_prefix("data:") else {
        return Err(GltfError::ExternalUriUnsupported(uri.to_string()));
    };
    let Some((meta, payload)) = rest.split_once(',') else {
        return Err(GltfError::Base64Decode(
            "data URI missing comma separator".into(),
        ));
    };
    let mut parts = meta.split(';');
    let mime = parts.next().map(|s| s.trim().to_string());
    let is_b64 = meta
        .split(';')
        .any(|p| p.trim().eq_ignore_ascii_case("base64"));
    if !is_b64 {
        return Err(GltfError::Base64Decode(
            "data URI must specify ;base64 encoding".into(),
        ));
    }
    let decoded = decode_base64(payload)?;
    Ok((mime, decoded))
}

fn decode_base64(input: &str) -> Result<Vec<u8>, GltfError> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    let mut saw_pad = false;
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            saw_pad = true;
            continue;
        }
        if saw_pad {
            return Err(GltfError::Base64Decode(
                "unexpected character after '=' padding".into(),
            ));
        }
        let val = match b {
            b'A'..=b'Z' => u32::from(b - b'A'),
            b'a'..=b'z' => u32::from(b - b'a' + 26),
            b'0'..=b'9' => u32::from(b - b'0' + 52),
            b'+' => 62,
            b'/' => 63,
            _ => {
                return Err(GltfError::Base64Decode(format!(
                    "invalid base64 byte 0x{b:02x}"
                )));
            }
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// Encodes a single-mesh binary `.glb` container (with optional embedded `image/png` base-colour
/// texture and custom root node `Mat4`) for unit tests, examples, and deterministic fixtures.
pub fn encode_single_mesh_glb(
    mesh: &MeshAsset,
    base_color_srgb: Color,
    embedded_png: Option<&[u8]>,
) -> Vec<u8> {
    encode_mesh_glb_with_node_matrix(mesh, base_color_srgb, embedded_png, Mat4::IDENTITY)
}

/// Encodes a single-mesh binary `.glb` container with an explicit root node transform matrix.
pub fn encode_mesh_glb_with_node_matrix(
    mesh: &MeshAsset,
    base_color_srgb: Color,
    embedded_png: Option<&[u8]>,
    node_matrix: Mat4,
) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let pad4 = |b: &mut Vec<u8>| {
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
    };

    let v_count = mesh.vertices.len();
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);

    let pos_off = bin.len();
    for v in &mesh.vertices {
        let p = Vec3::from_array(v.position);
        min_p = min_p.min(p);
        max_p = max_p.max(p);
        for c in v.position {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    let pos_len = bin.len() - pos_off;

    let nrm_off = bin.len();
    for v in &mesh.vertices {
        for c in v.normal {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    let nrm_len = bin.len() - nrm_off;

    let uv_off = bin.len();
    for v in &mesh.vertices {
        for c in v.uv0 {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    let uv_len = bin.len() - uv_off;

    let tan_off = bin.len();
    for v in &mesh.vertices {
        for c in v.tangent {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    let tan_len = bin.len() - tan_off;

    let indices_u32 = mesh.indices.to_u32_vec();
    let idx_off = bin.len();
    for &idx in &indices_u32 {
        bin.extend_from_slice(&idx.to_le_bytes());
    }
    let idx_len = bin.len() - idx_off;

    let mut png_range: Option<(usize, usize)> = None;
    if let Some(png) = embedded_png {
        pad4(&mut bin);
        let start = bin.len();
        bin.extend_from_slice(png);
        png_range = Some((start, png.len()));
    }
    let total_bin_unpadded = bin.len();
    pad4(&mut bin);

    if !min_p.is_finite() {
        min_p = Vec3::ZERO;
        max_p = Vec3::ZERO;
    }

    let lin = [
        srgb_channel_to_linear(base_color_srgb.r),
        srgb_channel_to_linear(base_color_srgb.g),
        srgb_channel_to_linear(base_color_srgb.b),
        base_color_srgb.a.clamp(0.0, 1.0),
    ];

    let mut buffer_views = vec![
        serde_json::json!({ "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len }),
        serde_json::json!({ "buffer": 0, "byteOffset": nrm_off, "byteLength": nrm_len }),
        serde_json::json!({ "buffer": 0, "byteOffset": uv_off, "byteLength": uv_len }),
        serde_json::json!({ "buffer": 0, "byteOffset": tan_off, "byteLength": tan_len }),
        serde_json::json!({ "buffer": 0, "byteOffset": idx_off, "byteLength": idx_len }),
    ];
    let mut pbr = serde_json::json!({
        "baseColorFactor": [lin[0], lin[1], lin[2], lin[3]],
        "metallicFactor": 0.1,
        "roughnessFactor": 0.6
    });

    let mut doc = serde_json::json!({
        "asset": { "version": "2.0", "generator": "Patina engine_mesh M1" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{
            "name": mesh.label.clone().unwrap_or_else(|| "RootMesh".into()),
            "mesh": 0,
            "matrix": node_matrix.to_cols_array()
        }],
        "buffers": [{ "byteLength": total_bin_unpadded }],
        "accessors": [
            {
                "bufferView": 0,
                "componentType": COMP_F32,
                "count": v_count,
                "type": "VEC3",
                "min": [min_p.x, min_p.y, min_p.z],
                "max": [max_p.x, max_p.y, max_p.z]
            },
            { "bufferView": 1, "componentType": COMP_F32, "count": v_count, "type": "VEC3" },
            { "bufferView": 2, "componentType": COMP_F32, "count": v_count, "type": "VEC2" },
            { "bufferView": 3, "componentType": COMP_F32, "count": v_count, "type": "VEC4" },
            { "bufferView": 4, "componentType": COMP_U32, "count": indices_u32.len(), "type": "SCALAR" }
        ],
        "meshes": [{
            "name": mesh.label.clone().unwrap_or_else(|| "Mesh0".into()),
            "primitives": [{
                "attributes": { "POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2, "TANGENT": 3 },
                "indices": 4,
                "material": 0,
                "mode": MODE_TRIANGLES
            }]
        }]
    });

    if let Some((p_off, p_len)) = png_range {
        buffer_views.push(serde_json::json!({
            "buffer": 0,
            "byteOffset": p_off,
            "byteLength": p_len
        }));
        pbr["baseColorTexture"] = serde_json::json!({ "index": 0 });
        doc["images"] = serde_json::json!([{ "bufferView": 5, "mimeType": "image/png" }]);
        doc["textures"] = serde_json::json!([{ "source": 0 }]);
    }
    doc["bufferViews"] = Value::Array(buffer_views);
    doc["materials"] = serde_json::json!([{
        "name": "Mat0",
        "pbrMetallicRoughness": pbr
    }]);

    let mut json_bytes = serde_json::to_vec(&doc).expect("serialize glTF JSON");
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());

    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json_bytes);

    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

/// One mesh + PBR material entry for [`encode_multi_node_glb`] (`ADR-0010` `M3`).
#[derive(Debug, Clone, Copy)]
pub struct GlbMeshEntry<'a> {
    /// Source geometry asset.
    pub mesh: &'a MeshAsset,
    /// Material base colour in sRGB.
    pub base_color_srgb: Color,
    /// Optional embedded `image/png` base-colour texture bytes.
    pub embedded_png: Option<&'a [u8]>,
    /// Metallic factor in `[0, 1]`.
    pub metallic: f32,
    /// Roughness factor in `[0, 1]`.
    pub roughness: f32,
}

impl<'a> GlbMeshEntry<'a> {
    /// Creates a dielectric PBR entry with optional embedded PNG texture.
    pub fn pbr(
        mesh: &'a MeshAsset,
        base_color_srgb: Color,
        roughness: f32,
        embedded_png: Option<&'a [u8]>,
    ) -> Self {
        Self {
            mesh,
            base_color_srgb,
            embedded_png,
            metallic: 0.08,
            roughness,
        }
    }
}

/// One scene-graph node entry for [`encode_multi_node_glb`] (`ADR-0010` `M3`).
#[derive(Debug, Clone)]
pub struct GlbNodeEntry {
    /// Optional authored node name.
    pub name: Option<String>,
    /// Optional index into the `meshes` slice passed to [`encode_multi_node_glb`].
    pub mesh_index: Option<usize>,
    /// Local TRS transform (serialized as `"translation"`, `"rotation"`, `"scale"` unless
    /// [`Self::matrix_override`] is set).
    pub transform: Transform,
    /// Optional explicit 4×4 column-major `"matrix"` override.
    pub matrix_override: Option<Mat4>,
    /// Child node indices into the `nodes` slice passed to [`encode_multi_node_glb`].
    pub children: Vec<usize>,
}

impl GlbNodeEntry {
    /// Creates a TRS node with optional mesh attachment and child node indices.
    pub fn trs(
        name: impl Into<String>,
        mesh_index: Option<usize>,
        transform: Transform,
        children: Vec<usize>,
    ) -> Self {
        Self {
            name: Some(name.into()),
            mesh_index,
            transform,
            matrix_override: None,
            children,
        }
    }
}

/// Encodes a multi-mesh, multi-material, multi-node binary glTF 2.0 (`.glb`) container with
/// optional embedded `image/png` textures and parent-child node hierarchies (`ADR-0010` `M3`).
pub fn encode_multi_node_glb(
    meshes: &[GlbMeshEntry<'_>],
    nodes: &[GlbNodeEntry],
    scene_roots: &[usize],
) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let pad4 = |b: &mut Vec<u8>| {
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
    };

    let mut buffer_views: Vec<Value> = Vec::new();
    let mut accessors: Vec<Value> = Vec::new();
    let mut images_json: Vec<Value> = Vec::new();
    let mut textures_json: Vec<Value> = Vec::new();
    let mut materials_json: Vec<Value> = Vec::new();
    let mut meshes_json: Vec<Value> = Vec::new();

    for (mi, entry) in meshes.iter().enumerate() {
        let mesh = entry.mesh;
        let v_count = mesh.vertices.len();
        let mut min_p = Vec3::splat(f32::INFINITY);
        let mut max_p = Vec3::splat(f32::NEG_INFINITY);

        pad4(&mut bin);
        let pos_off = bin.len();
        for v in &mesh.vertices {
            let p = Vec3::from_array(v.position);
            min_p = min_p.min(p);
            max_p = max_p.max(p);
            for c in v.position {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let pos_len = bin.len() - pos_off;

        let nrm_off = bin.len();
        for v in &mesh.vertices {
            for c in v.normal {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let nrm_len = bin.len() - nrm_off;

        let uv_off = bin.len();
        for v in &mesh.vertices {
            for c in v.uv0 {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let uv_len = bin.len() - uv_off;

        let tan_off = bin.len();
        for v in &mesh.vertices {
            for c in v.tangent {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let tan_len = bin.len() - tan_off;

        let indices_u32 = mesh.indices.to_u32_vec();
        let idx_off = bin.len();
        for &idx in &indices_u32 {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
        let idx_len = bin.len() - idx_off;

        if !min_p.is_finite() {
            min_p = Vec3::ZERO;
            max_p = Vec3::ZERO;
        }

        let bv_base = buffer_views.len();
        buffer_views
            .push(serde_json::json!({ "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len }));
        buffer_views
            .push(serde_json::json!({ "buffer": 0, "byteOffset": nrm_off, "byteLength": nrm_len }));
        buffer_views
            .push(serde_json::json!({ "buffer": 0, "byteOffset": uv_off, "byteLength": uv_len }));
        buffer_views
            .push(serde_json::json!({ "buffer": 0, "byteOffset": tan_off, "byteLength": tan_len }));
        buffer_views
            .push(serde_json::json!({ "buffer": 0, "byteOffset": idx_off, "byteLength": idx_len }));

        let acc_base = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": bv_base,
            "componentType": COMP_F32,
            "count": v_count,
            "type": "VEC3",
            "min": [min_p.x, min_p.y, min_p.z],
            "max": [max_p.x, max_p.y, max_p.z]
        }));
        accessors.push(serde_json::json!({
            "bufferView": bv_base + 1,
            "componentType": COMP_F32,
            "count": v_count,
            "type": "VEC3"
        }));
        accessors.push(serde_json::json!({
            "bufferView": bv_base + 2,
            "componentType": COMP_F32,
            "count": v_count,
            "type": "VEC2"
        }));
        accessors.push(serde_json::json!({
            "bufferView": bv_base + 3,
            "componentType": COMP_F32,
            "count": v_count,
            "type": "VEC4"
        }));
        accessors.push(serde_json::json!({
            "bufferView": bv_base + 4,
            "componentType": COMP_U32,
            "count": indices_u32.len(),
            "type": "SCALAR"
        }));

        let lin = [
            srgb_channel_to_linear(entry.base_color_srgb.r),
            srgb_channel_to_linear(entry.base_color_srgb.g),
            srgb_channel_to_linear(entry.base_color_srgb.b),
            entry.base_color_srgb.a.clamp(0.0, 1.0),
        ];
        let mut pbr = serde_json::json!({
            "baseColorFactor": [lin[0], lin[1], lin[2], lin[3]],
            "metallicFactor": entry.metallic.clamp(0.0, 1.0),
            "roughnessFactor": entry.roughness.clamp(0.0, 1.0)
        });

        if let Some(png) = entry.embedded_png {
            pad4(&mut bin);
            let p_off = bin.len();
            bin.extend_from_slice(png);
            let p_bv = buffer_views.len();
            buffer_views.push(serde_json::json!({
                "buffer": 0,
                "byteOffset": p_off,
                "byteLength": png.len()
            }));
            let img_idx = images_json.len();
            images_json.push(serde_json::json!({
                "bufferView": p_bv,
                "mimeType": "image/png"
            }));
            let tex_idx = textures_json.len();
            textures_json.push(serde_json::json!({ "source": img_idx }));
            pbr["baseColorTexture"] = serde_json::json!({ "index": tex_idx });
        }

        let mat_idx = materials_json.len();
        materials_json.push(serde_json::json!({
            "name": format!("Mat{mi}"),
            "pbrMetallicRoughness": pbr
        }));

        meshes_json.push(serde_json::json!({
            "name": mesh.label.clone().unwrap_or_else(|| format!("Mesh{mi}")),
            "primitives": [{
                "attributes": {
                    "POSITION": acc_base,
                    "NORMAL": acc_base + 1,
                    "TEXCOORD_0": acc_base + 2,
                    "TANGENT": acc_base + 3
                },
                "indices": acc_base + 4,
                "material": mat_idx,
                "mode": MODE_TRIANGLES
            }]
        }));
    }

    let nodes_json: Vec<Value> = nodes
        .iter()
        .enumerate()
        .map(|(ni, node)| {
            let mut obj = serde_json::json!({
                "name": node.name.clone().unwrap_or_else(|| format!("Node{ni}"))
            });
            if let Some(mi) = node.mesh_index {
                obj["mesh"] = serde_json::json!(mi);
            }
            if !node.children.is_empty() {
                obj["children"] = serde_json::json!(node.children);
            }
            if let Some(mat) = node.matrix_override {
                obj["matrix"] = serde_json::json!(mat.to_cols_array());
            } else {
                let p = node.transform.position;
                let r = node.transform.rotation.normalize();
                let s = node.transform.scale;
                obj["translation"] = serde_json::json!([p.x, p.y, p.z]);
                obj["rotation"] = serde_json::json!([r.x, r.y, r.z, r.w]);
                obj["scale"] = serde_json::json!([s.x, s.y, s.z]);
            }
            obj
        })
        .collect();

    let total_bin_unpadded = bin.len();
    pad4(&mut bin);

    let mut doc = serde_json::json!({
        "asset": { "version": "2.0", "generator": "Patina engine_mesh M3" },
        "scene": 0,
        "scenes": [{ "nodes": scene_roots }],
        "nodes": nodes_json,
        "buffers": [{ "byteLength": total_bin_unpadded }],
        "bufferViews": buffer_views,
        "accessors": accessors,
        "materials": materials_json,
        "meshes": meshes_json
    });
    if !images_json.is_empty() {
        doc["images"] = Value::Array(images_json);
        doc["textures"] = Value::Array(textures_json);
    }

    let mut json_bytes = serde_json::to_vec(&doc).expect("serialize multi-node glTF JSON");
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::box_mesh;

    fn make_tiny_2x2_png() -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            let pixels: [u8; 16] = [
                255, 64, 32, 255, 32, 200, 255, 255, 32, 200, 255, 255, 255, 64, 32, 255,
            ];
            writer.write_image_data(&pixels).unwrap();
        }
        buf
    }

    fn pack_custom_json_glb(json_val: &Value, bin_payload: &[u8]) -> Vec<u8> {
        let mut jb = serde_json::to_vec(json_val).unwrap();
        while !jb.len().is_multiple_of(4) {
            jb.push(b' ');
        }
        let mut bb = bin_payload.to_vec();
        while !bb.len().is_multiple_of(4) {
            bb.push(0);
        }
        let total = 12 + 8 + jb.len() + 8 + bb.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(jb.len() as u32).to_le_bytes());
        out.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
        out.extend_from_slice(&jb);
        out.extend_from_slice(&(bb.len() as u32).to_le_bytes());
        out.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(&bb);
        out
    }

    #[test]
    fn glb_round_trips_mesh_material_embedded_png_and_registers_handles() {
        let src_mesh = box_mesh(Vec3::new(1.5, 2.0, 1.0));
        let png_bytes = make_tiny_2x2_png();
        let glb = encode_single_mesh_glb(
            &src_mesh,
            Color::rgba(0.8, 0.35, 0.2, 1.0),
            Some(&png_bytes),
        );

        let mut assets = AssetServer::default();
        let scene = load_glb_from_bytes(&glb, &mut assets).expect("decode .glb");
        assert_eq!(scene.images.len(), 1);
        assert_eq!(scene.materials.len(), 1);
        assert_eq!(scene.meshes.len(), 1);
        assert_eq!(scene.nodes.len(), 1);
        assert!(!scene.nodes[0].mirrored_winding);

        let loaded_mesh = assets.get(&scene.meshes[0]).unwrap();
        loaded_mesh.validate().unwrap();
        assert_eq!(loaded_mesh.vertices.len(), 24);
        assert_eq!(loaded_mesh.indices.triangle_count(), 12);
    }

    #[test]
    fn glb_rejects_jpeg_mime_and_external_uris_with_typed_errors() {
        let jpeg_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": 4 }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 4 }],
            "images": [{ "bufferView": 0, "mimeType": "image/jpeg" }]
        });
        let err = decode_glb_bytes(&pack_custom_json_glb(&jpeg_json, &[0xFF, 0xD8, 0xFF, 0xE0]))
            .expect_err("JPEG must be rejected");
        assert_eq!(err, GltfError::UnsupportedImageMime("image/jpeg".into()));

        // Also verify magic-byte JPEG sniffing when mimeType is omitted!
        let unlabeled_jpeg_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": 4 }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 4 }],
            "images": [{ "bufferView": 0 }]
        });
        let err2 = decode_glb_bytes(&pack_custom_json_glb(
            &unlabeled_jpeg_json,
            &[0xFF, 0xD8, 0xFF, 0xE0],
        ))
        .expect_err("unlabeled JPEG bufferView must be sniffed & rejected");
        assert_eq!(err2, GltfError::UnsupportedImageMime("image/jpeg".into()));

        // External URI rejection:
        let ext_uri_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": 16, "uri": "external_mesh.bin" }]
        });
        let err3 = decode_glb_bytes(&pack_custom_json_glb(&ext_uri_json, &[0; 4]))
            .expect_err("external URI must be rejected");
        assert_eq!(
            err3,
            GltfError::ExternalUriUnsupported("external_mesh.bin".into())
        );
    }

    #[test]
    fn glb_detects_mirrored_node_winding_and_synthesizes_mikktspace_tangents() {
        let src_mesh = box_mesh(Vec3::ONE);
        let mirror_mat = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let glb = encode_mesh_glb_with_node_matrix(&src_mesh, Color::WHITE, None, mirror_mat);
        let doc = decode_glb_bytes(&glb).expect("decode mirrored glb");
        assert!(doc.nodes[0].mirrored_winding);

        // Build a minimal triangle GLB WITHOUT NORMAL or TANGENT attributes -> loader must
        // synthesize smooth normals AND MikkTSpace tangents automatically!
        let mut bin = Vec::new();
        let tri_pos: [[f32; 3]; 3] = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0]];
        let tri_uv: [[f32; 2]; 3] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
        for p in tri_pos {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        for uv in tri_uv {
            for c in uv {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let no_tan_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 24 }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": COMP_F32, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": COMP_F32, "count": 3, "type": "VEC2" }
            ],
            "meshes": [{
                "primitives": [{
                    "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }
                }]
            }],
            "nodes": [{ "mesh": 0, "scale": [-1.0, -1.0, -1.0] }],
            "scenes": [{ "nodes": [0] }],
            "scene": 0
        });
        let synth_doc = decode_glb_bytes(&pack_custom_json_glb(&no_tan_json, &bin)).unwrap();
        assert!(synth_doc.nodes[0].mirrored_winding); // (-1)*(-1)*(-1) = -1
        for v in &synth_doc.meshes[0].vertices {
            assert!((Vec3::from_array(v.normal) - Vec3::Z).length() < 1e-5);
            assert!((Vec3::from_slice(&v.tangent[0..3]) - Vec3::X).length() < 1e-5);
            assert_eq!(v.tangent[3], 1.0);
        }
    }

    #[test]
    fn glb_rejects_oversized_png_ihdr_bomb_before_allocating() {
        // Craft a minimal 37-byte PNG header claiming 20_000 x 20_000 RGBA (1.6 GB decoded!).
        let mut fake_png = Vec::with_capacity(40);
        fake_png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        fake_png.extend_from_slice(&13u32.to_be_bytes());
        fake_png.extend_from_slice(b"IHDR");
        fake_png.extend_from_slice(&20_000u32.to_be_bytes());
        fake_png.extend_from_slice(&20_000u32.to_be_bytes());
        fake_png.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
        fake_png.extend_from_slice(&0u32.to_be_bytes()); // dummy CRC

        let bomb_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": fake_png.len() }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": fake_png.len() }],
            "images": [{ "bufferView": 0, "mimeType": "image/png" }]
        });
        let glb = pack_custom_json_glb(&bomb_json, &fake_png);
        assert!(
            glb.len() < 360,
            "test payload must stay tiny (~300 B), got {}",
            glb.len()
        );
        let err =
            decode_glb_bytes(&glb).expect_err("20000x20000 PNG IHDR must be rejected pre-decode");
        assert!(
            matches!(err, GltfError::LimitExceeded(_)),
            "expected LimitExceeded on oversized PNG IHDR, got {err:?}"
        );
    }

    #[test]
    fn glb_iterative_node_traversal_survives_1mib_stack_and_enforces_node_and_depth_caps() {
        let build_chain_glb = |len: usize| -> Vec<u8> {
            let mut nodes = Vec::with_capacity(len);
            for i in 0..len {
                if i + 1 < len {
                    nodes.push(serde_json::json!({
                        "translation": [1.0, 0.0, 0.0],
                        "children": [i + 1]
                    }));
                } else {
                    nodes.push(serde_json::json!({
                        "translation": [1.0, 0.0, 0.0]
                    }));
                }
            }
            let j = serde_json::json!({
                "asset": { "version": "2.0" },
                "nodes": nodes,
                "scenes": [{ "nodes": [0] }],
                "scene": 0
            });
            pack_custom_json_glb(&j, &[])
        };

        let check_all = move || {
            // 1. Exact max depth (256 nodes deep) succeeds and accumulates world translation = 256 m.
            let ok_glb = build_chain_glb(MAX_GLTF_HIERARCHY_DEPTH);
            let doc = decode_glb_bytes(&ok_glb).expect("256-deep chain must succeed");
            let leaf_x = doc.nodes[MAX_GLTF_HIERARCHY_DEPTH - 1]
                .world_matrix
                .w_axis
                .x;
            assert!((leaf_x - (MAX_GLTF_HIERARCHY_DEPTH as f32)).abs() < 1e-3);

            // 2. Depth 257 -> typed LimitExceeded (no recursion!).
            let deep_glb = build_chain_glb(MAX_GLTF_HIERARCHY_DEPTH + 1);
            let deep_err =
                decode_glb_bytes(&deep_glb).expect_err("257-deep chain must hit depth cap");
            assert!(
                matches!(deep_err, GltfError::LimitExceeded(_)),
                "got {deep_err:?}"
            );

            // 3. 5,000-node chain -> typed LimitExceeded (zero stack overflow!).
            let huge_glb = build_chain_glb(5_000);
            let huge_err =
                decode_glb_bytes(&huge_glb).expect_err("5,000-node chain must hit node cap");
            assert!(
                matches!(huge_err, GltfError::LimitExceeded(_)),
                "got {huge_err:?}"
            );

            // 4. 2-node cycle (0 -> 1 -> 0) -> typed NodeCycle.
            let cycle_json = serde_json::json!({
                "asset": { "version": "2.0" },
                "nodes": [
                    { "children": [1] },
                    { "children": [0] }
                ],
                "scenes": [{ "nodes": [0] }],
                "scene": 0
            });
            let cycle_err = decode_glb_bytes(&pack_custom_json_glb(&cycle_json, &[]))
                .expect_err("2-node cycle must be rejected");
            assert!(
                matches!(cycle_err, GltfError::NodeCycle(_)),
                "got {cycle_err:?}"
            );
        };

        #[cfg(not(target_arch = "wasm32"))]
        {
            std::thread::Builder::new()
                .name("gltf-1mib-stack-proof".into())
                .stack_size(1024 * 1024)
                .spawn(check_all)
                .expect("spawn 1 MiB stack thread")
                .join()
                .expect("1 MiB stack thread panicked or overflowed");
        }
        #[cfg(target_arch = "wasm32")]
        {
            check_all();
        }
    }

    #[test]
    fn glb_rejects_reused_accessor_and_bufferview_amplification_bombs_pre_read() {
        // 1. Reused POSITION vertex accessor amplification bomb:
        //    Single 2,000-vertex buffer (24 KiB BIN) referenced across 1,001 primitives in 10 meshes
        //    -> 2,002,000 cumulative vertices > MAX_GLTF_TOTAL_VERTICES (2,000,000).
        let vert_count = 2_000usize;
        let mut small_vert_bin = vec![0u8; vert_count * 12];
        // Write valid finite floats (all 0.0f32 is valid IEEE-754).
        small_vert_bin[0..4].copy_from_slice(&1.0f32.to_le_bytes());

        let mut vertex_bomb_meshes = Vec::new();
        let mut remaining_prims = 1_001usize;
        while remaining_prims > 0 {
            let chunk = remaining_prims.min(128);
            remaining_prims -= chunk;
            let prims: Vec<Value> = (0..chunk)
                .map(|_| serde_json::json!({ "attributes": { "POSITION": 0 } }))
                .collect();
            vertex_bomb_meshes.push(serde_json::json!({ "primitives": prims }));
        }
        let vertex_bomb_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": small_vert_bin.len() }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": small_vert_bin.len() }],
            "accessors": [{
                "bufferView": 0,
                "componentType": COMP_F32,
                "count": vert_count,
                "type": "VEC3"
            }],
            "meshes": vertex_bomb_meshes
        });
        let vertex_bomb_glb = pack_custom_json_glb(&vertex_bomb_json, &small_vert_bin);
        assert!(
            vertex_bomb_glb.len() < 96 * 1024,
            "reused-accessor vertex bomb fixture must stay tiny (< 96 KiB), got {} B",
            vertex_bomb_glb.len()
        );
        let err_v = decode_glb_bytes(&vertex_bomb_glb).expect_err(
            "reused POSITION accessor exceeding MAX_GLTF_TOTAL_VERTICES must fail pre-read",
        );
        match &err_v {
            GltfError::LimitExceeded(msg) => assert!(
                msg.contains("cumulative vertex count"),
                "expected cumulative vertex count LimitExceeded, got: {msg}"
            ),
            other => panic!("expected LimitExceeded, got {other:?}"),
        }

        // 2. Reused index accessor amplification bomb:
        //    3 vertices (36 B) + single 4,500-index U16 buffer (9,000 B) referenced across 1,334
        //    primitives -> 6,003,000 cumulative indices > MAX_GLTF_TOTAL_INDICES (6,000,000).
        let idx_count = 4_500usize;
        let mut small_idx_bin = vec![0u8; 36 + idx_count * 2];
        small_idx_bin[12..16].copy_from_slice(&1.0f32.to_le_bytes());
        small_idx_bin[28..32].copy_from_slice(&1.0f32.to_le_bytes());
        let mut idx_bomb_meshes = Vec::new();
        let mut rem_idx_prims = 1_334usize;
        while rem_idx_prims > 0 {
            let chunk = rem_idx_prims.min(128);
            rem_idx_prims -= chunk;
            let prims: Vec<Value> = (0..chunk)
                .map(|_| serde_json::json!({ "attributes": { "POSITION": 0 }, "indices": 1 }))
                .collect();
            idx_bomb_meshes.push(serde_json::json!({ "primitives": prims }));
        }
        let idx_bomb_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": small_idx_bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": idx_count * 2 }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": COMP_F32, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": COMP_U16, "count": idx_count, "type": "SCALAR" }
            ],
            "meshes": idx_bomb_meshes
        });
        let idx_bomb_glb = pack_custom_json_glb(&idx_bomb_json, &small_idx_bin);
        let err_i = decode_glb_bytes(&idx_bomb_glb).expect_err(
            "reused index accessor exceeding MAX_GLTF_TOTAL_INDICES must fail pre-read",
        );
        match &err_i {
            GltfError::LimitExceeded(msg) => assert!(
                msg.contains("cumulative index count"),
                "expected cumulative index count LimitExceeded, got: {msg}"
            ),
            other => panic!("expected LimitExceeded, got {other:?}"),
        }

        // 3. Cumulative primitive count cap (> MAX_GLTF_TOTAL_PRIMITIVES = 2,048):
        let mut prim_bomb_meshes = Vec::new();
        let mut rem_prims = MAX_GLTF_TOTAL_PRIMITIVES + 1;
        while rem_prims > 0 {
            let chunk = rem_prims.min(256);
            rem_prims -= chunk;
            let prims: Vec<Value> = (0..chunk)
                .map(|_| serde_json::json!({ "attributes": { "POSITION": 0 } }))
                .collect();
            prim_bomb_meshes.push(serde_json::json!({ "primitives": prims }));
        }
        let prim_bomb_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": 36 }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 36 }],
            "accessors": [{ "bufferView": 0, "componentType": COMP_F32, "count": 3, "type": "VEC3" }],
            "meshes": prim_bomb_meshes
        });
        let err_p = decode_glb_bytes(&pack_custom_json_glb(&prim_bomb_json, &[0u8; 36]))
            .expect_err("cumulative primitives > MAX_GLTF_TOTAL_PRIMITIVES must fail pre-read");
        match &err_p {
            GltfError::LimitExceeded(msg) => assert!(
                msg.contains("cumulative primitive count"),
                "expected cumulative primitive count LimitExceeded, got: {msg}"
            ),
            other => panic!("expected LimitExceeded, got {other:?}"),
        }

        // 4. Reused PNG bufferView image amplification bomb:
        //    37-byte truncated PNG header claiming 2048x2048 RGBA (16 MiB, valid per-image) reused
        //    across 9 `images` entries -> 144 MiB > MAX_GLTF_TOTAL_IMAGE_BYTES (128 MiB).
        //    Because the cumulative IHDR pre-pass runs BEFORE `png::Decoder`, it must return
        //    `LimitExceeded` (NOT `ImageDecode` on image 0's truncated body!).
        let mut fake_16mib_ihdr = Vec::with_capacity(40);
        fake_16mib_ihdr.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        fake_16mib_ihdr.extend_from_slice(&13u32.to_be_bytes());
        fake_16mib_ihdr.extend_from_slice(b"IHDR");
        fake_16mib_ihdr.extend_from_slice(&2_048u32.to_be_bytes());
        fake_16mib_ihdr.extend_from_slice(&2_048u32.to_be_bytes());
        fake_16mib_ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        fake_16mib_ihdr.extend_from_slice(&0u32.to_be_bytes());
        let imgs: Vec<Value> = (0..9)
            .map(|_| serde_json::json!({ "bufferView": 0, "mimeType": "image/png" }))
            .collect();
        let img_bomb_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": fake_16mib_ihdr.len() }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": fake_16mib_ihdr.len() }],
            "images": imgs
        });
        let err_img = decode_glb_bytes(&pack_custom_json_glb(&img_bomb_json, &fake_16mib_ihdr))
            .expect_err("9x reused 16 MiB PNG IHDR must hit MAX_GLTF_TOTAL_IMAGE_BYTES pre-decode");
        match &err_img {
            GltfError::LimitExceeded(msg) => assert!(
                msg.contains("cumulative decoded RGBA size"),
                "expected cumulative RGBA LimitExceeded before decoding image 0, got: {msg}"
            ),
            other => panic!("expected LimitExceeded pre-decode, got {other:?}"),
        }

        // 5. Scene-graph submesh-instance amplification bomb (> MAX_GLTF_SCENE_SUBMESH_INSTANCES = 16,384):
        let mut tri36 = [0u8; 36];
        tri36[12..16].copy_from_slice(&1.0f32.to_le_bytes());
        tri36[28..32].copy_from_slice(&1.0f32.to_le_bytes());
        let prims_64: Vec<Value> = (0..64)
            .map(|_| serde_json::json!({ "attributes": { "POSITION": 0 } }))
            .collect();
        let nodes_257: Vec<Value> = (0..257).map(|_| serde_json::json!({ "mesh": 0 })).collect();
        let inst_bomb_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": 36 }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 36 }],
            "accessors": [{ "bufferView": 0, "componentType": COMP_F32, "count": 3, "type": "VEC3" }],
            "meshes": [{ "primitives": prims_64 }],
            "nodes": nodes_257
        });
        let err_inst = decode_glb_bytes(&pack_custom_json_glb(&inst_bomb_json, &tri36)).expect_err(
            "257 nodes x 64 submeshes = 16,448 > MAX_GLTF_SCENE_SUBMESH_INSTANCES must fail",
        );
        assert!(
            matches!(err_inst, GltfError::LimitExceeded(_)),
            "expected LimitExceeded on scene submesh instances, got {err_inst:?}"
        );
    }

    #[test]
    fn glb_multi_node_hierarchy_propagates_trs_and_single_vs_double_mirror_winding() {
        let cube = box_mesh(Vec3::new(0.8, 1.0, 0.6));
        let png = make_tiny_2x2_png();
        let meshes = [
            GlbMeshEntry::pbr(&cube, Color::rgba(0.9, 0.4, 0.25, 1.0), 0.5, Some(&png)),
            GlbMeshEntry::pbr(&cube, Color::rgba(0.3, 0.75, 0.95, 1.0), 0.35, None),
        ];
        // Node 0: Root (+2, +1, -3), det = +1 -> Ccw (`mirrored_winding == false`)
        // Node 1: MirroredParent (child of 0, offset +1.5 X, scale.x = -1), det = -1 -> Cw (`true`)
        // Node 2: SingleMirroredLeaf (child of 1, offset +0.5 X, +2.0 Y, scale = +1), world X = 2 + 1.5 - 0.5 = 3.0, det = -1 -> Cw (`true`)
        // Node 3: DoubleMirroredLeaf (child of 1, offset +0.5 X, -1.0 Y, scale.x = -1), world X = 3.0, det = (-1)*(-1) = +1 -> Ccw (`false`)!
        let nodes = [
            GlbNodeEntry::trs(
                "Root",
                Some(0),
                Transform::from_xyz(2.0, 1.0, -3.0),
                vec![1],
            ),
            GlbNodeEntry::trs(
                "MirroredParent",
                Some(0),
                Transform {
                    position: Vec3::new(1.5, 0.0, 0.0),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::new(-1.0, 1.0, 1.0),
                },
                vec![2, 3],
            ),
            GlbNodeEntry::trs(
                "SingleMirroredLeaf",
                Some(1),
                Transform::from_xyz(0.5, 2.0, 0.0),
                vec![],
            ),
            GlbNodeEntry::trs(
                "DoubleMirroredLeaf",
                Some(1),
                Transform {
                    position: Vec3::new(0.5, -1.0, 0.0),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::new(-1.0, 1.0, 1.0),
                },
                vec![],
            ),
        ];
        let glb = encode_multi_node_glb(&meshes, &nodes, &[0]);
        let mut assets = AssetServer::default();
        let scene = load_glb_from_bytes(&glb, &mut assets).expect("decode multi-node .glb");

        assert_eq!(scene.images.len(), 1);
        assert_eq!(scene.materials.len(), 2);
        assert_eq!(scene.meshes.len(), 2);
        assert_eq!(scene.nodes.len(), 4);
        assert_eq!(scene.scene_roots, vec![0]);

        assert!(!scene.nodes[0].mirrored_winding, "root must stay Ccw");
        assert!(
            scene.nodes[1].mirrored_winding,
            "single-mirrored parent must use Cw"
        );
        assert!(
            scene.nodes[2].mirrored_winding,
            "unmirrored child under mirrored parent inherits odd reflection (Cw)"
        );
        assert!(
            !scene.nodes[3].mirrored_winding,
            "double-mirrored child (-1 * -1 = +1) must restore even parity (Ccw)"
        );

        let leaf2_pos = scene.nodes[2].world_matrix.w_axis.truncate();
        let leaf3_pos = scene.nodes[3].world_matrix.w_axis.truncate();
        assert!((leaf2_pos - Vec3::new(3.0, 3.0, -3.0)).length() < 1e-5);
        assert!((leaf3_pos - Vec3::new(3.0, 0.0, -3.0)).length() < 1e-5);
    }
}
