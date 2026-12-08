//! Pure-Rust `#![forbid(unsafe_code)]` binary glTF 2.0 (`.glb`) loader & `.glb` fixture builder
//! (`ADR-0010` §3.2 Milestones `M1` & `M3` untrusted-input defense).
//!
//! ### Untrusted-Input Architecture (`M3` R2)
//! 1. **Zero `serde_json::Value` DOM:** Deserializes directly into compact typed structs using
//!    `serde::de::IgnoredAny` for `extras`, `extensions`, and unknown keys plus bounded
//!    `SeqAccess` visitors (`MAX_GLTF_*`) that abort mid-stream before allocating excess items,
//!    preceded by a fast `O(N)` quote-aware JSON nesting-depth scan (`<= MAX_GLTF_JSON_DEPTH`).
//! 2. **Zero `u64 -> usize` Truncation on `wasm32`:** Every JSON index, count, byte offset, byte
//!    length, and byte stride converts via `usize::try_from(v: u64)` so `> u32::MAX` values fail
//!    identically on 32-bit `wasm32` and 64-bit native targets.
//! 3. **Zero-Copy BIN & Single Hoisted Count-Only Pre-Pass:** Borrows the `.glb` `BIN` chunk
//!    without copying, rejects `accessor.sparse`, and validates **all** container, bufferView,
//!    accessor, material, cumulative primitive/vertex/index/submesh-instance, scene/node tree,
//!    and PNG `IHDR` image budgets in one count-only pre-pass **before** decoding any PNG or
//!    allocating any vertex/index buffer.
//! 4. **PNG `iCCP`/Text Bomb Immunity & `bufferView` Deduplication:** Ignores ancillary `iCCP`
//!    and text chunks (`tEXt`/`zTXt`/`iTXt`), enforces tight `png::Limits`, and decodes each
//!    unique `bufferView` PNG source at most once.

use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;

use engine_assets::{Asset, AssetServer, Handle, ImageAsset};
use engine_core::{Color, Transform};
use glam::{Mat4, Quat, Vec3};
use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, SeqAccess, Visitor};
use thiserror::Error;

use super::material::{
    AlphaMode3d, StandardMaterial3d, linear_channel_to_srgb, srgb_channel_to_linear,
};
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

const LIMIT_ERR_TAG: &str = "__PATINA_GLTF_LIMIT__:";
const REF_ERR_TAG: &str = "__PATINA_GLTF_REF__:";

/// Maximum `.glb` JSON chunk size (`16 MiB`).
pub const MAX_GLTF_JSON_BYTES: usize = 16 * 1024 * 1024;
/// Maximum JSON bracket/brace nesting depth (`64`), checked in `O(N)` before `serde_json` runs.
pub const MAX_GLTF_JSON_DEPTH: usize = 64;
/// Maximum cumulative buffer payload across a `.glb` (`128 MiB`).
pub const MAX_GLTF_BUFFER_BYTES: usize = 128 * 1024 * 1024;
/// Maximum scene definitions per `.glb` (`64`).
pub const MAX_GLTF_SCENES: usize = 64;
/// Maximum buffer definitions per `.glb` (`16`).
pub const MAX_GLTF_BUFFERS: usize = 16;
/// Maximum bufferView definitions per `.glb` (`16,384`).
pub const MAX_GLTF_BUFFER_VIEWS: usize = 16_384;
/// Maximum accessor definitions per `.glb` (`16,384`).
pub const MAX_GLTF_ACCESSORS: usize = 16_384;
/// Maximum image definitions per `.glb` (`1,024`).
pub const MAX_GLTF_IMAGES: usize = 1_024;
/// Maximum texture definitions per `.glb` (`2,048`).
pub const MAX_GLTF_TEXTURES: usize = 2_048;
/// Maximum sampler definitions per `.glb` (`512`).
pub const MAX_GLTF_SAMPLERS: usize = 512;
/// Maximum material definitions per `.glb` (`2,048`).
pub const MAX_GLTF_MATERIALS: usize = 2_048;
/// Maximum scene-graph node count (`4,096`).
pub const MAX_GLTF_NODES: usize = 4_096;
/// Maximum scene-graph parent-to-leaf nesting depth (`256`, evaluated iteratively on the heap).
pub const MAX_GLTF_HIERARCHY_DEPTH: usize = 256;
/// Maximum mesh definitions per `.glb` (`1,024`).
pub const MAX_GLTF_MESHES: usize = 1_024;
/// Maximum primitives per mesh (`256`).
pub const MAX_GLTF_PRIMITIVES_PER_MESH: usize = 256;
/// Maximum cumulative primitives across all meshes in one `.glb` (`2,048`).
pub const MAX_GLTF_TOTAL_PRIMITIVES: usize = 2_048;
/// Maximum vertices in a single glTF primitive (`1,000,000`).
pub const MAX_GLTF_VERTICES_PER_PRIMITIVE: usize = 1_000_000;
/// Maximum cumulative decoded vertices across all primitives in one `.glb` (`2,000,000`).
pub const MAX_GLTF_TOTAL_VERTICES: usize = 2_000_000;
/// Maximum triangle indices in a single glTF primitive (`3,000,000`).
pub const MAX_GLTF_INDICES_PER_PRIMITIVE: usize = 3_000_000;
/// Maximum cumulative decoded triangle indices across all primitives in one `.glb` (`6,000,000`).
pub const MAX_GLTF_TOTAL_INDICES: usize = 6_000_000;
/// Maximum cumulative submesh draw instances across all scene-graph nodes (`16,384`).
pub const MAX_GLTF_SCENE_SUBMESH_INSTANCES: usize = 16_384;
/// Maximum PNG width or height in texels (`4,096`), checked via `IHDR` before decoding.
pub const MAX_GLTF_IMAGE_DIMENSION: u32 = 4_096;
/// Maximum decoded RGBA8 byte footprint for a single image (`64 MiB`).
pub const MAX_GLTF_IMAGE_RGBA_BYTES: usize = 64 * 1024 * 1024;
/// Maximum cumulative decoded RGBA8 byte footprint across all images in one `.glb` (`128 MiB`).
pub const MAX_GLTF_TOTAL_IMAGE_BYTES: usize = 128 * 1024 * 1024;
/// Maximum byte length of a single identifier/label string (`name`, `mimeType`, `version`).
const MAX_GLTF_SHORT_STRING_BYTES: usize = 4_096;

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
    /// Missing or out-of-range buffer / bufferView / accessor / mesh / node / scene reference.
    #[error("invalid glTF index or byte range: {0}")]
    InvalidReference(String),
    /// Unsupported primitive topology mode (Slice 1 supports `TRIANGLES`, mode `4`).
    #[error("unsupported glTF primitive mode {0} (expected TRIANGLES = 4)")]
    UnsupportedPrimitiveMode(u64),
    /// Unsupported accessor componentType, element type, or `sparse` accessor.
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

// ---------------------------------------------------------------------------
// Bounded Typed `serde::Deserialize` Schema (Zero `serde_json::Value`, Zero Truncating Casts)
// ---------------------------------------------------------------------------

struct UsizeFromJsonVisitor;

impl<'de> Visitor<'de> for UsizeFromJsonVisitor {
    type Value = usize;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("non-negative integer fitting in target usize")
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
        usize::try_from(v)
            .map_err(|_| E::custom(format!("{REF_ERR_TAG}integer {v} overflows target usize")))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
        let u = u64::try_from(v).map_err(|_| {
            E::custom(format!(
                "{REF_ERR_TAG}negative integer {v} invalid for glTF index/length"
            ))
        })?;
        self.visit_u64(u)
    }
}

fn de_usize<'de, D: Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    d.deserialize_u64(UsizeFromJsonVisitor)
}

fn de_opt_usize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    struct OptUsizeVisitor;
    impl<'de> Visitor<'de> for OptUsizeVisitor {
        type Value = Option<usize>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("optional non-negative integer fitting in target usize")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2: Deserializer<'de>>(self, d2: D2) -> Result<Self::Value, D2::Error> {
            de_usize(d2).map(Some)
        }
    }
    d.deserialize_option(OptUsizeVisitor)
}

#[derive(Clone, Copy)]
struct CheckedUsize(usize);

impl<'de> Deserialize<'de> for CheckedUsize {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        de_usize(d).map(Self)
    }
}

fn de_short_opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let opt = Option::<String>::deserialize(d)?;
    if let Some(ref s) = opt
        && s.len() > MAX_GLTF_SHORT_STRING_BYTES
    {
        return Err(de::Error::custom(format!(
            "{LIMIT_ERR_TAG}string length {} exceeds maximum {MAX_GLTF_SHORT_STRING_BYTES}",
            s.len()
        )));
    }
    Ok(opt)
}

struct BoundedSeqVisitor<T> {
    max: usize,
    label: &'static str,
    _marker: PhantomData<T>,
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for BoundedSeqVisitor<T> {
    type Value = Vec<T>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "JSON array `{}` with at most {} elements",
            self.label, self.max
        )
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        // Never pre-allocate untrusted `size_hint` directly!
        let init_cap = seq.size_hint().unwrap_or(0).min(self.max).min(64);
        let mut out = Vec::with_capacity(init_cap);
        while out.len() < self.max {
            match seq.next_element::<T>()? {
                Some(elem) => out.push(elem),
                None => return Ok(out),
            }
        }
        // If one more element exists beyond `self.max`, abort immediately mid-stream!
        if seq.next_element::<IgnoredAny>()?.is_some() {
            return Err(de::Error::custom(format!(
                "{LIMIT_ERR_TAG}{} exceeds maximum {}",
                self.label, self.max
            )));
        }
        Ok(out)
    }
}

fn de_bounded_vec<'de, D, T>(d: D, max: usize, label: &'static str) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    d.deserialize_seq(BoundedSeqVisitor {
        max,
        label,
        _marker: PhantomData,
    })
}

fn de_usize_bounded_vec<'de, D: Deserializer<'de>>(
    d: D,
    max: usize,
    label: &'static str,
) -> Result<Vec<usize>, D::Error> {
    let wrapped: Vec<CheckedUsize> = de_bounded_vec(d, max, label)?;
    Ok(wrapped.into_iter().map(|c| c.0).collect())
}

fn de_vec_scenes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawScene>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_SCENES, "scenes.len()")
}
fn de_vec_scene_nodes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<usize>, D::Error> {
    de_usize_bounded_vec(d, MAX_GLTF_NODES, "scene.nodes.len()")
}
fn de_vec_buffers<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawBuffer>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_BUFFERS, "buffers.len()")
}
fn de_vec_views<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawBufferView>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_BUFFER_VIEWS, "bufferViews.len()")
}
fn de_vec_accessors<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawAccessor>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_ACCESSORS, "accessors.len()")
}
fn de_vec_images<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawImage>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_IMAGES, "images.len()")
}
fn de_vec_textures<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawTexture>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_TEXTURES, "textures.len()")
}
fn de_vec_samplers<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<IgnoredAny>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_SAMPLERS, "samplers.len()")
}
fn de_vec_materials<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawMaterial>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_MATERIALS, "materials.len()")
}
fn de_vec_meshes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawMesh>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_MESHES, "meshes.len()")
}
fn de_vec_prims<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawPrimitive>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_PRIMITIVES_PER_MESH, "mesh.primitives.len()")
}
fn de_vec_nodes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<RawNode>, D::Error> {
    de_bounded_vec(d, MAX_GLTF_NODES, "nodes.len()")
}
fn de_vec_children<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<usize>, D::Error> {
    de_usize_bounded_vec(d, MAX_GLTF_NODES, "node.children.len()")
}

struct RawBoundedScenes(Vec<RawScene>);

impl<'de> Deserialize<'de> for RawBoundedScenes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        de_vec_scenes(d).map(Self)
    }
}

#[derive(Deserialize)]
struct RawGltfRoot {
    asset: Option<RawAssetHeader>,
    #[serde(default, deserialize_with = "de_opt_usize")]
    scene: Option<usize>,
    #[serde(default)]
    scenes: Option<RawBoundedScenes>,
    #[serde(default, deserialize_with = "de_vec_buffers")]
    buffers: Vec<RawBuffer>,
    #[serde(default, rename = "bufferViews", deserialize_with = "de_vec_views")]
    buffer_views: Vec<RawBufferView>,
    #[serde(default, deserialize_with = "de_vec_accessors")]
    accessors: Vec<RawAccessor>,
    #[serde(default, deserialize_with = "de_vec_images")]
    images: Vec<RawImage>,
    #[serde(default, deserialize_with = "de_vec_textures")]
    textures: Vec<RawTexture>,
    #[serde(default, deserialize_with = "de_vec_samplers")]
    #[allow(dead_code)]
    samplers: Vec<IgnoredAny>,
    #[serde(default, deserialize_with = "de_vec_materials")]
    materials: Vec<RawMaterial>,
    #[serde(default, deserialize_with = "de_vec_meshes")]
    meshes: Vec<RawMesh>,
    #[serde(default, deserialize_with = "de_vec_nodes")]
    nodes: Vec<RawNode>,
}

#[derive(Deserialize)]
struct RawAssetHeader {
    #[serde(default, deserialize_with = "de_short_opt_string")]
    version: Option<String>,
}

#[derive(Deserialize)]
struct RawScene {
    #[serde(default, deserialize_with = "de_vec_scene_nodes")]
    nodes: Vec<usize>,
}

#[derive(Deserialize)]
struct RawBuffer {
    #[serde(default, rename = "byteLength", deserialize_with = "de_opt_usize")]
    byte_length: Option<usize>,
    uri: Option<String>,
}

#[derive(Deserialize)]
struct RawBufferView {
    #[serde(default, deserialize_with = "de_opt_usize")]
    buffer: Option<usize>,
    #[serde(default, rename = "byteOffset", deserialize_with = "de_usize")]
    byte_offset: usize,
    #[serde(default, rename = "byteLength", deserialize_with = "de_opt_usize")]
    byte_length: Option<usize>,
    #[serde(default, rename = "byteStride", deserialize_with = "de_opt_usize")]
    byte_stride: Option<usize>,
}

#[derive(Deserialize)]
struct RawAccessor {
    #[serde(default, rename = "bufferView", deserialize_with = "de_opt_usize")]
    buffer_view: Option<usize>,
    #[serde(default, rename = "byteOffset", deserialize_with = "de_usize")]
    byte_offset: usize,
    #[serde(rename = "componentType")]
    component_type: Option<u64>,
    #[serde(default, deserialize_with = "de_opt_usize")]
    count: Option<usize>,
    #[serde(default, rename = "type", deserialize_with = "de_short_opt_string")]
    kind: Option<String>,
    #[serde(default)]
    normalized: bool,
    #[serde(default)]
    sparse: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct RawImage {
    #[serde(default, rename = "bufferView", deserialize_with = "de_opt_usize")]
    buffer_view: Option<usize>,
    #[serde(default, rename = "mimeType", deserialize_with = "de_short_opt_string")]
    mime_type: Option<String>,
    uri: Option<String>,
}

#[derive(Deserialize)]
struct RawTexture {
    #[serde(default, deserialize_with = "de_opt_usize")]
    source: Option<usize>,
}

#[derive(Deserialize)]
struct RawTextureInfo {
    #[serde(default, deserialize_with = "de_opt_usize")]
    index: Option<usize>,
}

#[derive(Deserialize)]
struct RawNormalTextureInfo {
    #[serde(default, deserialize_with = "de_opt_usize")]
    index: Option<usize>,
    scale: Option<f32>,
}

#[derive(Deserialize)]
struct RawOcclusionTextureInfo {
    #[serde(default, deserialize_with = "de_opt_usize")]
    index: Option<usize>,
    strength: Option<f32>,
}

#[derive(Deserialize)]
struct RawPbrMetallicRoughness {
    #[serde(rename = "baseColorFactor")]
    base_color_factor: Option<[f32; 4]>,
    #[serde(rename = "metallicFactor")]
    metallic_factor: Option<f32>,
    #[serde(rename = "roughnessFactor")]
    roughness_factor: Option<f32>,
    #[serde(rename = "baseColorTexture")]
    base_color_texture: Option<RawTextureInfo>,
    #[serde(rename = "metallicRoughnessTexture")]
    metallic_roughness_texture: Option<RawTextureInfo>,
}

#[derive(Deserialize)]
struct RawMaterialExtensions {
    #[serde(default, rename = "KHR_materials_unlit")]
    khr_materials_unlit: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct RawMaterial {
    #[serde(default, deserialize_with = "de_short_opt_string")]
    name: Option<String>,
    #[serde(
        default,
        rename = "alphaMode",
        deserialize_with = "de_short_opt_string"
    )]
    alpha_mode: Option<String>,
    #[serde(rename = "alphaCutoff")]
    alpha_cutoff: Option<f32>,
    #[serde(default, rename = "doubleSided")]
    double_sided: bool,
    #[serde(rename = "pbrMetallicRoughness")]
    pbr: Option<RawPbrMetallicRoughness>,
    #[serde(rename = "normalTexture")]
    normal_texture: Option<RawNormalTextureInfo>,
    #[serde(rename = "occlusionTexture")]
    occlusion_texture: Option<RawOcclusionTextureInfo>,
    #[serde(rename = "emissiveTexture")]
    emissive_texture: Option<RawTextureInfo>,
    #[serde(rename = "emissiveFactor")]
    emissive_factor: Option<[f32; 3]>,
    extensions: Option<RawMaterialExtensions>,
}

#[derive(Deserialize)]
struct RawMesh {
    #[serde(default, deserialize_with = "de_short_opt_string")]
    name: Option<String>,
    #[serde(default)]
    primitives: Option<RawBoundedPrimitives>,
}

struct RawBoundedPrimitives(Vec<RawPrimitive>);

impl<'de> Deserialize<'de> for RawBoundedPrimitives {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        de_vec_prims(d).map(Self)
    }
}

#[derive(Deserialize)]
struct RawAttributes {
    #[serde(default, rename = "POSITION", deserialize_with = "de_opt_usize")]
    position: Option<usize>,
    #[serde(default, rename = "NORMAL", deserialize_with = "de_opt_usize")]
    normal: Option<usize>,
    #[serde(default, rename = "TEXCOORD_0", deserialize_with = "de_opt_usize")]
    texcoord_0: Option<usize>,
    #[serde(default, rename = "TANGENT", deserialize_with = "de_opt_usize")]
    tangent: Option<usize>,
    #[serde(default, rename = "COLOR_0", deserialize_with = "de_opt_usize")]
    color_0: Option<usize>,
}

#[derive(Deserialize)]
struct RawPrimitive {
    attributes: Option<RawAttributes>,
    #[serde(default, deserialize_with = "de_opt_usize")]
    indices: Option<usize>,
    #[serde(default, deserialize_with = "de_opt_usize")]
    material: Option<usize>,
    mode: Option<u64>,
}

#[derive(Deserialize)]
struct RawNode {
    #[serde(default, deserialize_with = "de_short_opt_string")]
    name: Option<String>,
    #[serde(default, deserialize_with = "de_opt_usize")]
    mesh: Option<usize>,
    #[serde(default, deserialize_with = "de_vec_children")]
    children: Vec<usize>,
    matrix: Option<[f32; 16]>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
}

/// Fast `O(N)` quote-aware JSON bracket/brace nesting-depth check (`<= MAX_GLTF_JSON_DEPTH`).
/// Prevents stack exhaustion inside `serde_json` / `IgnoredAny` on `[[[[... 10,000 deep ...]]]]`.
fn validate_json_nesting_depth(json_bytes: &[u8]) -> Result<(), GltfError> {
    let mut in_string = false;
    let mut escaped = false;
    let mut depth: usize = 0;

    for &b in json_bytes {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth = depth.saturating_add(1);
                if depth > MAX_GLTF_JSON_DEPTH {
                    return Err(GltfError::LimitExceeded(format!(
                        "JSON nesting depth {depth} exceeds maximum {MAX_GLTF_JSON_DEPTH}"
                    )));
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    Ok(())
}

/// Checks whether the JSON chunk explicitly contains a top-level `"scenes"` key (distinguishing
/// omitted `"scenes"` from `"scenes": []` without keeping a `serde_json::Value` DOM).
fn map_serde_gltf_error(err: serde_json::Error) -> GltfError {
    let msg = err.to_string();
    if let Some((_, rest)) = msg.split_once(LIMIT_ERR_TAG) {
        let clean = rest
            .split(" at line ")
            .next()
            .unwrap_or(rest)
            .trim()
            .to_owned();
        return GltfError::LimitExceeded(clean);
    }
    if let Some((_, rest)) = msg.split_once(REF_ERR_TAG) {
        let clean = rest
            .split(" at line ")
            .next()
            .unwrap_or(rest)
            .trim()
            .to_owned();
        return GltfError::InvalidReference(clean);
    }
    GltfError::JsonSyntax(msg)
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
    let declared_len_u32 = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let declared_len = usize::try_from(declared_len_u32)
        .map_err(|_| GltfError::InvalidGlbHeader("GLB declared length overflows usize".into()))?;
    if declared_len > bytes.len() || declared_len < 20 {
        return Err(GltfError::InvalidGlbHeader(format!(
            "declared length {declared_len} invalid for {} available bytes",
            bytes.len()
        )));
    }

    let mut cursor = 12usize;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin_chunk: Option<&[u8]> = None;

    while cursor.saturating_add(8) <= declared_len {
        let chunk_len_u32 = u32::from_le_bytes([
            bytes[cursor],
            bytes[cursor + 1],
            bytes[cursor + 2],
            bytes[cursor + 3],
        ]);
        let chunk_len = usize::try_from(chunk_len_u32)
            .map_err(|_| GltfError::InvalidGlbHeader("chunk length overflows usize".into()))?;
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
    if let Some(bin) = bin_chunk
        && bin.len() > MAX_GLTF_BUFFER_BYTES
    {
        return Err(GltfError::LimitExceeded(format!(
            "BIN chunk size {} exceeds maximum {MAX_GLTF_BUFFER_BYTES}",
            bin.len()
        )));
    }

    validate_json_nesting_depth(json_bytes)?;
    let raw: RawGltfRoot = serde_json::from_slice(json_bytes).map_err(map_serde_gltf_error)?;
    parse_gltf_document(&raw, bin_chunk)
}

/// Decodes a `.glb` byte slice and registers all images, materials, and meshes in `assets`.
pub fn load_glb_from_bytes(
    bytes: &[u8],
    assets: &mut AssetServer,
) -> Result<GltfSceneAsset, GltfError> {
    Ok(decode_glb_bytes(bytes)?.register(assets))
}

enum BufferBacking<'a> {
    Borrowed(&'a [u8]),
    Owned(Vec<u8>),
}

impl BufferBacking<'_> {
    #[inline]
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Borrowed(s) => s,
            Self::Owned(v) => v.as_slice(),
        }
    }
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

enum ValidatedImageSource {
    BufferView {
        view_index: usize,
        expected_rgba_bytes: usize,
    },
    DataUri {
        bytes: Vec<u8>,
        expected_rgba_bytes: usize,
    },
}

fn parse_gltf_document<'a>(
    raw: &'a RawGltfRoot,
    glb_bin: Option<&'a [u8]>,
) -> Result<DecodedGltfDocument, GltfError> {
    // =========================================================================
    // STAGE 1: Single Hoisted Count-Only Document Validation & Budget Pre-Pass
    //          (Zero PNG decodes, zero vertex/index `Vec` allocations, zero BIN copy!)
    // =========================================================================
    let version = raw
        .asset
        .as_ref()
        .and_then(|a| a.version.as_deref())
        .ok_or_else(|| GltfError::UnsupportedVersion("missing asset.version".into()))?;
    if !version.starts_with("2.") {
        return Err(GltfError::UnsupportedVersion(version.to_string()));
    }

    // 1. Buffers (zero-copy borrow for `buffers[0]` BIN chunk; pre-capped Base64 for `data:` URIs).
    let mut buffers: Vec<BufferBacking<'a>> = Vec::with_capacity(raw.buffers.len());
    let mut total_buffer_bytes: usize = 0;
    for (bi, b) in raw.buffers.iter().enumerate() {
        let declared_len = b
            .byte_length
            .ok_or_else(|| GltfError::InvalidReference(format!("buffers[{bi}].byteLength")))?;
        if declared_len > MAX_GLTF_BUFFER_BYTES {
            return Err(GltfError::LimitExceeded(format!(
                "buffers[{bi}].byteLength {declared_len} exceeds maximum {MAX_GLTF_BUFFER_BYTES}"
            )));
        }
        let backing = if let Some(ref uri) = b.uri {
            let (_mime, decoded) = decode_data_uri_or_reject_external(uri, MAX_GLTF_BUFFER_BYTES)?;
            if decoded.len() < declared_len {
                return Err(GltfError::InvalidReference(format!(
                    "buffers[{bi}] has {} bytes < byteLength {declared_len}",
                    decoded.len()
                )));
            }
            BufferBacking::Owned(decoded)
        } else if bi == 0 {
            let bin = glb_bin.ok_or_else(|| {
                GltfError::InvalidGlbHeader("buffers[0] has no uri and GLB has no BIN chunk".into())
            })?;
            if bin.len() < declared_len {
                return Err(GltfError::InvalidReference(format!(
                    "buffers[0] has {} bytes < byteLength {declared_len}",
                    bin.len()
                )));
            }
            BufferBacking::Borrowed(bin)
        } else {
            return Err(GltfError::InvalidReference(format!(
                "buffers[{bi}] omits uri outside buffer 0"
            )));
        };

        total_buffer_bytes = total_buffer_bytes
            .checked_add(backing.as_slice().len())
            .ok_or_else(|| GltfError::LimitExceeded("cumulative buffer byte overflow".into()))?;
        if total_buffer_bytes > MAX_GLTF_BUFFER_BYTES {
            return Err(GltfError::LimitExceeded(format!(
                "cumulative buffer bytes {total_buffer_bytes} exceed maximum {MAX_GLTF_BUFFER_BYTES}"
            )));
        }
        buffers.push(backing);
    }

    // 2. BufferViews.
    let mut views: Vec<BufferViewDesc> = Vec::with_capacity(raw.buffer_views.len());
    for (vi, v) in raw.buffer_views.iter().enumerate() {
        let buffer = v
            .buffer
            .ok_or_else(|| GltfError::InvalidReference(format!("bufferViews[{vi}].buffer")))?;
        let byte_length = v
            .byte_length
            .ok_or_else(|| GltfError::InvalidReference(format!("bufferViews[{vi}].byteLength")))?;
        let buf = buffers.get(buffer).ok_or_else(|| {
            GltfError::InvalidReference(format!("bufferViews[{vi}] -> buffer {buffer}"))
        })?;
        let end = v.byte_offset.checked_add(byte_length).ok_or_else(|| {
            GltfError::InvalidReference(format!("bufferViews[{vi}] offset+length overflow"))
        })?;
        if end > buf.as_slice().len() {
            return Err(GltfError::InvalidReference(format!(
                "bufferViews[{vi}] range {}..{end} exceeds buffer length {}",
                v.byte_offset,
                buf.as_slice().len()
            )));
        }
        views.push(BufferViewDesc {
            buffer,
            byte_offset: v.byte_offset,
            byte_length,
            byte_stride: v.byte_stride,
        });
    }

    // 3. Accessors (reject `sparse` explicitly in the hoisted pre-pass!).
    let mut accessors: Vec<AccessorDesc<'a>> = Vec::with_capacity(raw.accessors.len());
    for (ai, a) in raw.accessors.iter().enumerate() {
        if a.sparse.is_some() {
            return Err(GltfError::UnsupportedAccessorFormat(format!(
                "sparse accessor {ai} unsupported"
            )));
        }
        let component_type = a
            .component_type
            .ok_or_else(|| GltfError::InvalidReference(format!("accessors[{ai}].componentType")))?;
        let count = a
            .count
            .ok_or_else(|| GltfError::InvalidReference(format!("accessors[{ai}].count")))?;
        let kind = a
            .kind
            .as_deref()
            .ok_or_else(|| GltfError::InvalidReference(format!("accessors[{ai}].type")))?;
        accessors.push(AccessorDesc {
            buffer_view: a.buffer_view,
            byte_offset: a.byte_offset,
            component_type,
            count,
            kind,
            normalized: a.normalized,
        });
    }

    // 4. Pre-validate all Images via PNG `IHDR` headers (zero pixel decoding yet!).
    let mut pending_images: Vec<ValidatedImageSource> = Vec::with_capacity(raw.images.len());
    let mut total_decoded_image_bytes: usize = 0;
    for (ii, img) in raw.images.iter().enumerate() {
        if let Some(ref mime) = img.mime_type
            && !mime.eq_ignore_ascii_case("image/png")
        {
            return Err(GltfError::UnsupportedImageMime(mime.clone()));
        }
        if let Some(ref uri) = img.uri {
            let (uri_mime, raw_bytes) =
                decode_data_uri_or_reject_external(uri, MAX_GLTF_IMAGE_RGBA_BYTES)?;
            if let Some(m) = uri_mime
                && !m.is_empty()
                && !m.eq_ignore_ascii_case("image/png")
            {
                return Err(GltfError::UnsupportedImageMime(m));
            }
            sniff_non_png_magic(&raw_bytes)?;
            let rgba_estimate = validate_png_ihdr_limits(ii, &raw_bytes)?;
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
            pending_images.push(ValidatedImageSource::DataUri {
                bytes: raw_bytes,
                expected_rgba_bytes: rgba_estimate,
            });
        } else if let Some(bvi) = img.buffer_view {
            let bv = views.get(bvi).ok_or_else(|| {
                GltfError::InvalidReference(format!("images[{ii}] -> bufferView {bvi}"))
            })?;
            let slice =
                &buffers[bv.buffer].as_slice()[bv.byte_offset..(bv.byte_offset + bv.byte_length)];
            sniff_non_png_magic(slice)?;
            let rgba_estimate = validate_png_ihdr_limits(ii, slice)?;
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
            pending_images.push(ValidatedImageSource::BufferView {
                view_index: bvi,
                expected_rgba_bytes: rgba_estimate,
            });
        } else {
            return Err(GltfError::InvalidReference(format!(
                "images[{ii}] specifies neither bufferView nor data URI"
            )));
        }
    }

    // 5. Textures -> image index lookup validation.
    let mut texture_sources: Vec<Option<usize>> = Vec::with_capacity(raw.textures.len());
    for t in &raw.textures {
        if let Some(si) = t.source
            && si >= pending_images.len()
        {
            return Err(GltfError::InvalidReference(format!(
                "texture.source {si} >= images.len() {}",
                pending_images.len()
            )));
        }
        texture_sources.push(t.source);
    }
    let resolve_tex = |idx_opt: Option<usize>| -> Result<Option<usize>, GltfError> {
        let Some(ti) = idx_opt else {
            return Ok(None);
        };
        texture_sources
            .get(ti)
            .copied()
            .ok_or_else(|| GltfError::InvalidReference(format!("texture index {ti}")))
    };

    // 6. Materials validation (check all texture indices pre-pass).
    let mut materials: Vec<DecodedGltfMaterial> = Vec::with_capacity(raw.materials.len());
    for m in &raw.materials {
        let alpha_cutoff = m.alpha_cutoff.unwrap_or(0.5);
        let alpha_mode = match m.alpha_mode.as_deref().unwrap_or("OPAQUE") {
            "MASK" => AlphaMode3d::Mask(alpha_cutoff),
            "BLEND" => AlphaMode3d::Blend,
            _ => AlphaMode3d::Opaque,
        };
        let mut mat = StandardMaterial3d {
            label: m.name.clone(),
            double_sided: m.double_sided,
            alpha_mode,
            ..StandardMaterial3d::default()
        };

        let mut base_color_image = None;
        let mut metallic_roughness_image = None;
        if let Some(ref pbr) = m.pbr {
            if let Some([lr, lg, lb, la]) = pbr.base_color_factor {
                mat.base_color = Color::rgba(
                    linear_channel_to_srgb(lr),
                    linear_channel_to_srgb(lg),
                    linear_channel_to_srgb(lb),
                    la,
                );
            }
            mat.metallic = pbr.metallic_factor.unwrap_or(1.0);
            mat.roughness = pbr.roughness_factor.unwrap_or(1.0);
            base_color_image = resolve_tex(pbr.base_color_texture.as_ref().and_then(|t| t.index))?;
            metallic_roughness_image = resolve_tex(
                pbr.metallic_roughness_texture
                    .as_ref()
                    .and_then(|t| t.index),
            )?;
        } else {
            mat.metallic = 1.0;
            mat.roughness = 1.0;
        }

        let normal_image = resolve_tex(m.normal_texture.as_ref().and_then(|t| t.index))?;
        if let Some(ref ni) = m.normal_texture {
            mat.normal_scale = ni.scale.unwrap_or(1.0);
        }

        let occlusion_image = resolve_tex(m.occlusion_texture.as_ref().and_then(|t| t.index))?;
        if let Some(ref oi) = m.occlusion_texture {
            mat.occlusion_strength = oi.strength.unwrap_or(1.0);
        }

        let emissive_image = resolve_tex(m.emissive_texture.as_ref().and_then(|t| t.index))?;
        if let Some([er, eg, eb]) = m.emissive_factor {
            mat.emissive = Color::rgba(
                linear_channel_to_srgb(er),
                linear_channel_to_srgb(eg),
                linear_channel_to_srgb(eb),
                1.0,
            );
        }
        if m.extensions
            .as_ref()
            .and_then(|e| e.khr_materials_unlit.as_ref())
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

    // 7. Meshes & primitives count-only budget validation (cumulative primitives, vertices,
    //    indices, accessor types/bounds, and material indices checked BEFORE reading buffers!).
    validate_meshes_pre_read(&raw.meshes, &accessors, &views, &buffers, materials.len())?;

    // 8. Nodes & Scenes count-only validation (`MAX_GLTF_SCENE_SUBMESH_INSTANCES`, duplicate
    //    children, cycles, `MAX_GLTF_HIERARCHY_DEPTH`, `scene` range, and `scene.nodes` true-root
    //    & duplicate validation — ALL BEFORE decoding any PNG or vertex buffer!).
    let (nodes, scene_roots) = validate_and_propagate_nodes_and_scenes(raw)?;

    // =========================================================================
    // STAGE 2: Materialization (Runs ONLY after 100% of Stage 1 succeeded!)
    // =========================================================================

    // 2a. Decode unique PNGs (deduplicating `bufferView` sources + ignoring `iCCP`/text chunks).
    let mut images: Vec<ImageAsset> = Vec::with_capacity(pending_images.len());
    let mut decoded_by_view: HashMap<usize, usize> = HashMap::new();
    for (ii, src) in pending_images.iter().enumerate() {
        match src {
            ValidatedImageSource::BufferView {
                view_index,
                expected_rgba_bytes,
            } => {
                if let Some(&first_img_idx) = decoded_by_view.get(view_index) {
                    images.push(images[first_img_idx].clone());
                } else {
                    let bv = views[*view_index];
                    let bytes = &buffers[bv.buffer].as_slice()
                        [bv.byte_offset..(bv.byte_offset + bv.byte_length)];
                    let decoded = decode_png_ignoring_metadata(ii, bytes, *expected_rgba_bytes)?;
                    decoded_by_view.insert(*view_index, ii);
                    images.push(decoded);
                }
            }
            ValidatedImageSource::DataUri {
                bytes,
                expected_rgba_bytes,
            } => {
                let decoded = decode_png_ignoring_metadata(ii, bytes, *expected_rgba_bytes)?;
                images.push(decoded);
            }
        }
    }

    // 2b. Materialize validated mesh primitives & synthesize smooth normals / MikkTSpace tangents.
    let mut meshes: Vec<MeshAsset> = Vec::with_capacity(raw.meshes.len());
    let mut mesh_material_indices: Vec<Vec<usize>> = Vec::with_capacity(raw.meshes.len());
    let mut fallback_mat_idx: Option<usize> = None;

    for raw_mesh in &raw.meshes {
        let prims = &raw_mesh
            .primitives
            .as_ref()
            .expect("validated non-empty primitives in Stage 1")
            .0;
        let mut merged_vertices: Vec<Vertex3d> = Vec::new();
        let mut merged_indices: Vec<u32> = Vec::new();
        let mut submeshes: Vec<SubMesh3d> = Vec::with_capacity(prims.len());
        let mut mat_slots: Vec<usize> = Vec::new();

        for (pi, prim) in prims.iter().enumerate() {
            let attrs = prim
                .attributes
                .as_ref()
                .expect("validated attributes in Stage 1");
            let pos_acc = attrs.position.expect("validated POSITION in Stage 1");
            let positions = read_vec3_f32(pos_acc, &accessors, &views, &buffers)?;
            let vert_count = positions.len();

            let normals_opt = match attrs.normal {
                Some(na) => Some(read_vec3_f32(na, &accessors, &views, &buffers)?),
                None => None,
            };
            let uvs_opt = match attrs.texcoord_0 {
                Some(ua) => Some(read_uv2(ua, &accessors, &views, &buffers)?),
                None => None,
            };
            let tangents_opt = match attrs.tangent {
                Some(ta) => Some(read_vec4_f32(ta, &accessors, &views, &buffers)?),
                None => None,
            };
            let colors_opt = match attrs.color_0 {
                Some(ca) => Some(read_color4(ca, &accessors, &views, &buffers)?),
                None => None,
            };

            let vert_count_u32 = u32::try_from(vert_count).map_err(|_| {
                GltfError::LimitExceeded(format!("vertex count {vert_count} overflows u32"))
            })?;
            let local_indices: Vec<u32> = match prim.indices {
                Some(ia) => read_indices_u32(ia, &accessors, &views, &buffers)?,
                None => (0..vert_count_u32).collect(),
            };
            for &idx in &local_indices {
                if idx >= vert_count_u32 {
                    return Err(GltfError::InvalidReference(format!(
                        "primitive {pi} index {idx} >= vertex count {vert_count}"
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

            let doc_mat_idx = match prim.material {
                Some(mi_usize) => mi_usize,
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

            let sub_aabb = Aabb3d::from_points(local_indices.iter().map(|&i| {
                let vi = usize::try_from(i).unwrap_or(0);
                Vec3::from_array(local_verts[vi].position)
            }));
            let base_v = u32::try_from(merged_vertices.len()).map_err(|_| {
                GltfError::LimitExceeded("merged mesh vertex count overflows u32".into())
            })?;
            let first_index = u32::try_from(merged_indices.len()).map_err(|_| {
                GltfError::LimitExceeded("merged mesh index count overflows u32".into())
            })?;
            let index_count = u32::try_from(local_indices.len()).map_err(|_| {
                GltfError::LimitExceeded("primitive index count overflows u32".into())
            })?;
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
            raw_mesh.name.clone(),
        ));
        mesh_material_indices.push(mat_slots);
    }

    Ok(DecodedGltfDocument {
        images,
        materials,
        meshes,
        mesh_material_indices,
        nodes,
        scene_roots,
    })
}

fn sniff_non_png_magic(bytes: &[u8]) -> Result<(), GltfError> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Err(GltfError::UnsupportedImageMime("image/jpeg".into()));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Err(GltfError::UnsupportedImageMime("image/webp".into()));
    }
    if bytes.starts_with(&[0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30]) {
        return Err(GltfError::UnsupportedImageMime("image/ktx2".into()));
    }
    Ok(())
}

/// Decodes an embedded PNG while explicitly ignoring `iCCP` and text chunks (`tEXt`/`zTXt`/`iTXt`)
/// and bounding `png::Decoder` auxiliary memory to `expected_rgba_bytes + 64 KiB`.
fn decode_png_ignoring_metadata(
    image_index: usize,
    png_bytes: &[u8],
    expected_rgba_bytes: usize,
) -> Result<ImageAsset, GltfError> {
    let limits = png::Limits {
        bytes: expected_rgba_bytes.saturating_add(64 * 1024),
    };
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(png_bytes), limits);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_ignore_text_chunk(true);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| GltfError::ImageDecode(format!("images[{image_index}]: {e}")))?;
    let buf_len = reader.output_buffer_size().ok_or_else(|| {
        GltfError::ImageDecode(format!("images[{image_index}]: PNG output buffer overflow"))
    })?;
    if buf_len > expected_rgba_bytes {
        return Err(GltfError::LimitExceeded(format!(
            "images[{image_index}] expanded PNG buffer {buf_len} exceeds expected RGBA cap {expected_rgba_bytes}"
        )));
    }
    let mut buf = vec![0u8; buf_len];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| GltfError::ImageDecode(format!("images[{image_index}]: {e}")))?;
    let slice = &buf[..info.buffer_size()];
    let rgba8 = match info.color_type {
        png::ColorType::Rgba => slice.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(expected_rgba_bytes);
            for px in slice.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(expected_rgba_bytes);
            for &g in slice {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(expected_rgba_bytes);
            for px in slice.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Indexed => {
            return Err(GltfError::ImageDecode(format!(
                "images[{image_index}]: indexed PNG was not expanded"
            )));
        }
    };
    Ok(ImageAsset {
        width: info.width,
        height: info.height,
        rgba8,
    })
}

/// Validates all mesh primitives, cumulative vertex/index/primitive caps, material references, and
/// accessor formats/ranges **before** reading or allocating any vertex/index buffers.
fn validate_meshes_pre_read(
    meshes: &[RawMesh],
    accessors: &[AccessorDesc<'_>],
    views: &[BufferViewDesc],
    buffers: &[BufferBacking<'_>],
    materials_len: usize,
) -> Result<(), GltfError> {
    let mut total_primitives: usize = 0;
    let mut total_vertices: usize = 0;
    let mut total_indices: usize = 0;

    for (mi, mesh_val) in meshes.iter().enumerate() {
        let prims = &mesh_val
            .primitives
            .as_ref()
            .ok_or_else(|| GltfError::InvalidReference(format!("meshes[{mi}].primitives missing")))?
            .0;
        if prims.is_empty() {
            return Err(GltfError::InvalidReference(format!(
                "meshes[{mi}].primitives is empty"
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
            let mode = prim.mode.unwrap_or(MODE_TRIANGLES);
            if mode != MODE_TRIANGLES {
                return Err(GltfError::UnsupportedPrimitiveMode(mode));
            }
            if let Some(mat_idx) = prim.material
                && mat_idx >= materials_len
            {
                return Err(GltfError::InvalidReference(format!(
                    "primitive material {mat_idx} >= materials.len() {materials_len}"
                )));
            }
            let attrs = prim.attributes.as_ref().ok_or_else(|| {
                GltfError::InvalidReference(format!(
                    "meshes[{mi}].primitives[{pi}].attributes missing"
                ))
            })?;
            let pos_acc_idx = attrs.position.ok_or_else(|| {
                GltfError::InvalidReference(format!(
                    "meshes[{mi}].primitives[{pi}] missing POSITION"
                ))
            })?;
            let pos_acc = accessors
                .get(pos_acc_idx)
                .ok_or_else(|| GltfError::InvalidReference(format!("accessor {pos_acc_idx}")))?;
            if pos_acc.count > MAX_GLTF_VERTICES_PER_PRIMITIVE {
                return Err(GltfError::LimitExceeded(format!(
                    "meshes[{mi}].primitives[{pi}] vertex count {} exceeds maximum {MAX_GLTF_VERTICES_PER_PRIMITIVE}",
                    pos_acc.count
                )));
            }
            if pos_acc.kind != "VEC3" || pos_acc.component_type != COMP_F32 {
                return Err(GltfError::UnsupportedAccessorFormat(format!(
                    "expected VEC3/FLOAT on accessor {pos_acc_idx}, got {}/{}",
                    pos_acc.kind, pos_acc.component_type
                )));
            }
            if pos_acc.count < 3 {
                return Err(GltfError::InvalidReference(format!(
                    "meshes[{mi}].primitives[{pi}] has < 3 vertices"
                )));
            }
            let _ = accessor_slice(pos_acc_idx, 12, accessors, views, buffers)?;

            total_vertices = total_vertices.checked_add(pos_acc.count).ok_or_else(|| {
                GltfError::LimitExceeded("cumulative vertex count overflow".into())
            })?;
            if total_vertices > MAX_GLTF_TOTAL_VERTICES {
                return Err(GltfError::LimitExceeded(format!(
                    "meshes[{mi}].primitives[{pi}] brings cumulative vertex count to {total_vertices} (max {MAX_GLTF_TOTAL_VERTICES})"
                )));
            }

            if let Some(na) = attrs.normal {
                let acc = accessors
                    .get(na)
                    .ok_or_else(|| GltfError::InvalidReference(format!("accessor {na}")))?;
                if acc.count != pos_acc.count {
                    return Err(GltfError::InvalidReference(format!(
                        "meshes[{mi}].primitives[{pi}] attribute NORMAL count {} != POSITION count {}",
                        acc.count, pos_acc.count
                    )));
                }
                if acc.kind != "VEC3" || acc.component_type != COMP_F32 {
                    return Err(GltfError::UnsupportedAccessorFormat(format!(
                        "expected VEC3/FLOAT on accessor {na}, got {}/{}",
                        acc.kind, acc.component_type
                    )));
                }
                let _ = accessor_slice(na, 12, accessors, views, buffers)?;
            }
            if let Some(ua) = attrs.texcoord_0 {
                let acc = accessors
                    .get(ua)
                    .ok_or_else(|| GltfError::InvalidReference(format!("accessor {ua}")))?;
                if acc.count != pos_acc.count {
                    return Err(GltfError::InvalidReference(format!(
                        "meshes[{mi}].primitives[{pi}] attribute TEXCOORD_0 count {} != POSITION count {}",
                        acc.count, pos_acc.count
                    )));
                }
                if acc.kind != "VEC2" {
                    return Err(GltfError::UnsupportedAccessorFormat(format!(
                        "expected VEC2 UV on accessor {ua}, got {}",
                        acc.kind
                    )));
                }
                let elem_b = match (acc.component_type, acc.normalized) {
                    (COMP_F32, _) => 8,
                    (COMP_U8, true) => 2,
                    (COMP_U16, true) => 4,
                    _ => {
                        return Err(GltfError::UnsupportedAccessorFormat(format!(
                            "unsupported UV componentType {} (normalized={})",
                            acc.component_type, acc.normalized
                        )));
                    }
                };
                let _ = accessor_slice(ua, elem_b, accessors, views, buffers)?;
            }
            if let Some(ta) = attrs.tangent {
                let acc = accessors
                    .get(ta)
                    .ok_or_else(|| GltfError::InvalidReference(format!("accessor {ta}")))?;
                if acc.count != pos_acc.count {
                    return Err(GltfError::InvalidReference(format!(
                        "meshes[{mi}].primitives[{pi}] attribute TANGENT count {} != POSITION count {}",
                        acc.count, pos_acc.count
                    )));
                }
                if acc.kind != "VEC4" || acc.component_type != COMP_F32 {
                    return Err(GltfError::UnsupportedAccessorFormat(format!(
                        "expected VEC4/FLOAT on accessor {ta}, got {}/{}",
                        acc.kind, acc.component_type
                    )));
                }
                let _ = accessor_slice(ta, 16, accessors, views, buffers)?;
            }
            if let Some(ca) = attrs.color_0 {
                let acc = accessors
                    .get(ca)
                    .ok_or_else(|| GltfError::InvalidReference(format!("accessor {ca}")))?;
                if acc.count != pos_acc.count {
                    return Err(GltfError::InvalidReference(format!(
                        "meshes[{mi}].primitives[{pi}] attribute COLOR_0 count {} != POSITION count {}",
                        acc.count, pos_acc.count
                    )));
                }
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
                let elem_b = match (acc.component_type, acc.normalized) {
                    (COMP_F32, _) => comps * 4,
                    (COMP_U8, true) => comps,
                    (COMP_U16, true) => comps * 2,
                    _ => {
                        return Err(GltfError::UnsupportedAccessorFormat(format!(
                            "unsupported COLOR_0 componentType {}",
                            acc.component_type
                        )));
                    }
                };
                let _ = accessor_slice(ca, elem_b, accessors, views, buffers)?;
            }

            let prim_indices = match prim.indices {
                Some(ia) => {
                    let idx_acc = accessors
                        .get(ia)
                        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {ia}")))?;
                    if idx_acc.count > MAX_GLTF_INDICES_PER_PRIMITIVE {
                        return Err(GltfError::LimitExceeded(format!(
                            "meshes[{mi}].primitives[{pi}] index count {} exceeds maximum {MAX_GLTF_INDICES_PER_PRIMITIVE}",
                            idx_acc.count
                        )));
                    }
                    if idx_acc.kind != "SCALAR" {
                        return Err(GltfError::UnsupportedAccessorFormat(format!(
                            "index accessor {ia} must be SCALAR, got {}",
                            idx_acc.kind
                        )));
                    }
                    let elem_b = match idx_acc.component_type {
                        COMP_U8 => 1,
                        COMP_U16 => 2,
                        COMP_U32 => 4,
                        other => {
                            return Err(GltfError::UnsupportedAccessorFormat(format!(
                                "unsupported index componentType {other}"
                            )));
                        }
                    };
                    let _ = accessor_slice(ia, elem_b, accessors, views, buffers)?;
                    idx_acc.count
                }
                None => pos_acc.count,
            };
            if prim_indices < 3 || !prim_indices.is_multiple_of(3) {
                return Err(GltfError::InvalidReference(format!(
                    "meshes[{mi}].primitives[{pi}] index count {prim_indices} invalid for TRIANGLES"
                )));
            }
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

/// Validates node mesh links, `MAX_GLTF_SCENE_SUBMESH_INSTANCES`, duplicate `node.children`,
/// single-parent & cycle/depth invariants, active `scene` range, and `scenes[*].nodes`
/// duplicate/non-root invariants in the hoisted Stage 1 pre-pass.
fn validate_and_propagate_nodes_and_scenes(
    raw: &RawGltfRoot,
) -> Result<(Vec<GltfNode>, Vec<usize>), GltfError> {
    let mut nodes: Vec<GltfNode> = Vec::with_capacity(raw.nodes.len());
    let mut total_scene_submesh_instances: usize = 0;

    for (ni, n) in raw.nodes.iter().enumerate() {
        if let Some(mi) = n.mesh {
            let Some(raw_mesh) = raw.meshes.get(mi) else {
                return Err(GltfError::InvalidReference(format!(
                    "nodes[{ni}].mesh {mi} >= meshes.len() {}",
                    raw.meshes.len()
                )));
            };
            let prim_count = raw_mesh.primitives.as_ref().map_or(0, |p| p.0.len());
            total_scene_submesh_instances = total_scene_submesh_instances
                .checked_add(prim_count)
                .ok_or_else(|| {
                GltfError::LimitExceeded("cumulative scene submesh instance count overflow".into())
            })?;
            if total_scene_submesh_instances > MAX_GLTF_SCENE_SUBMESH_INSTANCES {
                return Err(GltfError::LimitExceeded(format!(
                    "nodes[{ni}] brings cumulative scene submesh instances to {total_scene_submesh_instances} (max {MAX_GLTF_SCENE_SUBMESH_INSTANCES})"
                )));
            }
        }
        let (local_transform, local_matrix) = parse_node_transform(n);
        nodes.push(GltfNode {
            name: n.name.clone(),
            local_transform,
            local_matrix,
            world_matrix: local_matrix,
            mirrored_winding: is_mirrored_winding(local_matrix),
            parent: None,
            children: n.children.clone(),
            mesh_index: n.mesh,
        });
    }

    let node_count = nodes.len();
    let mut seen_in_node = vec![false; node_count];
    for parent_idx in 0..node_count {
        for &child_idx in &nodes[parent_idx].children {
            if child_idx >= node_count {
                return Err(GltfError::InvalidReference(format!(
                    "node {parent_idx} child {child_idx} >= nodes.len() {node_count}"
                )));
            }
            if seen_in_node[child_idx] {
                return Err(GltfError::InvalidReference(format!(
                    "nodes[{parent_idx}].children contains duplicate child index {child_idx}"
                )));
            }
            seen_in_node[child_idx] = true;
        }
        for &child_idx in &nodes[parent_idx].children {
            seen_in_node[child_idx] = false;
        }
        let children = nodes[parent_idx].children.clone();
        for child_idx in children {
            if nodes[child_idx].parent.is_some() || child_idx == parent_idx {
                return Err(GltfError::NodeCycle(child_idx));
            }
            nodes[child_idx].parent = Some(parent_idx);
        }
    }

    let mut state = vec![0u8; node_count]; // 0=unvisited, 1=visiting, 2=done
    for start in 0..node_count {
        if nodes[start].parent.is_none() {
            propagate_nodes_iterative(start, &mut nodes, &mut state)?;
        }
    }
    if let Some(unreached) = state.iter().position(|&s| s != 2) {
        return Err(GltfError::NodeCycle(unreached));
    }

    let scenes_slice: &[RawScene] = raw.scenes.as_ref().map_or(&[], |s| s.0.as_slice());
    if let Some(active_idx) = raw.scene
        && (scenes_slice.is_empty() || active_idx >= scenes_slice.len())
    {
        return Err(GltfError::InvalidReference(format!(
            "active scene index {active_idx} out of range for scenes.len() {}",
            scenes_slice.len()
        )));
    }

    // Validate EVERY scene entry in `scenes[]` for out-of-range, duplicate, or non-root nodes!
    let mut seen_root = vec![false; node_count];
    for (si, scene) in scenes_slice.iter().enumerate() {
        for &root_idx in &scene.nodes {
            if root_idx >= node_count {
                return Err(GltfError::InvalidReference(format!(
                    "scenes[{si}].nodes index {root_idx} >= nodes.len() {node_count}"
                )));
            }
            if seen_root[root_idx] {
                return Err(GltfError::InvalidReference(format!(
                    "scenes[{si}].nodes contains duplicate node index {root_idx}"
                )));
            }
            if let Some(parent_idx) = nodes[root_idx].parent {
                return Err(GltfError::InvalidReference(format!(
                    "scenes[{si}].nodes entry {root_idx} is not a root node (has parent {parent_idx})"
                )));
            }
            seen_root[root_idx] = true;
        }
        for &root_idx in &scene.nodes {
            seen_root[root_idx] = false;
        }
    }

    let scene_roots: Vec<usize> = if raw.scenes.is_some() {
        let active = raw.scene.unwrap_or(0);
        scenes_slice
            .get(active)
            .map(|s| s.nodes.clone())
            .unwrap_or_default()
    } else {
        (0..node_count)
            .filter(|&i| nodes[i].parent.is_none())
            .collect()
    };

    Ok((nodes, scene_roots))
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
    let rgba_bytes_u64 = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    let max_u64 = u64::try_from(MAX_GLTF_IMAGE_RGBA_BYTES).unwrap_or(u64::MAX);
    if rgba_bytes_u64 > max_u64 {
        return Err(GltfError::LimitExceeded(format!(
            "images[{image_index}] decoded RGBA size {rgba_bytes_u64} exceeds maximum {MAX_GLTF_IMAGE_RGBA_BYTES}"
        )));
    }
    usize::try_from(rgba_bytes_u64).map_err(|_| {
        GltfError::LimitExceeded(format!(
            "images[{image_index}] decoded RGBA size {rgba_bytes_u64} overflows usize"
        ))
    })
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

fn parse_node_transform(n: &RawNode) -> (Transform, Mat4) {
    if let Some(cols) = n.matrix {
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
    let position = n.translation.map_or(Vec3::ZERO, Vec3::from_array);
    let rotation = n.rotation.map_or(Quat::IDENTITY, |[x, y, z, w]| {
        Quat::from_xyzw(x, y, z, w).normalize()
    });
    let scale = n.scale.map_or(Vec3::ONE, Vec3::from_array);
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
    buffers: &'a [BufferBacking<'_>],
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
    let start = bv.byte_offset.checked_add(acc.byte_offset).ok_or_else(|| {
        GltfError::InvalidReference(format!("accessor {acc_idx} byteOffset overflow"))
    })?;
    let needed = if acc.count == 0 {
        0
    } else {
        (acc.count - 1)
            .checked_mul(stride)
            .and_then(|n| n.checked_add(elem_bytes))
            .ok_or_else(|| {
                GltfError::InvalidReference(format!("accessor {acc_idx} byte span overflow"))
            })?
    };
    let view_end = bv
        .byte_offset
        .checked_add(bv.byte_length)
        .ok_or_else(|| GltfError::InvalidReference(format!("bufferView {bv_idx} end overflow")))?;
    let acc_end = start
        .checked_add(needed)
        .ok_or_else(|| GltfError::InvalidReference(format!("accessor {acc_idx} end overflow")))?;
    if acc_end > view_end {
        return Err(GltfError::InvalidReference(format!(
            "accessor {acc_idx} exceeds bufferView {bv_idx}"
        )));
    }
    Ok((
        &buffers[bv.buffer].as_slice()[start..acc_end],
        stride,
        acc.count,
    ))
}

fn read_vec3_f32(
    acc_idx: usize,
    accessors: &[AccessorDesc<'_>],
    views: &[BufferViewDesc],
    buffers: &[BufferBacking<'_>],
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
    buffers: &[BufferBacking<'_>],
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
    buffers: &[BufferBacking<'_>],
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
    buffers: &[BufferBacking<'_>],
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
    buffers: &[BufferBacking<'_>],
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

/// Decodes an embedded `data:[<mime>];base64,<payload>` URI (enforcing `max_decoded_bytes` pre-alloc)
/// or rejects external file/HTTP URIs with [`GltfError::ExternalUriUnsupported`].
fn decode_data_uri_or_reject_external(
    uri: &str,
    max_decoded_bytes: usize,
) -> Result<(Option<String>, Vec<u8>), GltfError> {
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
    let decoded = decode_base64_bounded(payload, max_decoded_bytes)?;
    Ok((mime, decoded))
}

fn decode_base64_bounded(input: &str, max_decoded_bytes: usize) -> Result<Vec<u8>, GltfError> {
    let approx_len = (input.len() / 4).saturating_mul(3);
    if approx_len > max_decoded_bytes.saturating_add(4) {
        return Err(GltfError::LimitExceeded(format!(
            "base64 payload (~{approx_len} B) exceeds maximum {max_decoded_bytes}"
        )));
    }
    let mut out = Vec::with_capacity(approx_len.min(max_decoded_bytes));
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
            if out.len() >= max_decoded_bytes {
                return Err(GltfError::LimitExceeded(format!(
                    "decoded base64 payload exceeds maximum {max_decoded_bytes}"
                )));
            }
            let byte_u8 = u8::try_from((buf >> bits) & 0xFF).unwrap_or(0);
            out.push(byte_u8);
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
    let entries = [GlbMeshEntry {
        mesh,
        base_color_srgb,
        embedded_png,
        metallic: 0.1,
        roughness: 0.6,
    }];
    let nodes = [GlbNodeEntry {
        name: Some(mesh.label.clone().unwrap_or_else(|| "RootMesh".into())),
        mesh_index: Some(0),
        transform: Transform::IDENTITY,
        matrix_override: Some(node_matrix),
        children: Vec::new(),
    }];
    encode_multi_node_glb(&entries, &nodes, &[0])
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

    let mut buffer_views: Vec<serde_json::Value> = Vec::new();
    let mut accessors: Vec<serde_json::Value> = Vec::new();
    let mut images_json: Vec<serde_json::Value> = Vec::new();
    let mut textures_json: Vec<serde_json::Value> = Vec::new();
    let mut materials_json: Vec<serde_json::Value> = Vec::new();
    let mut meshes_json: Vec<serde_json::Value> = Vec::new();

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

    let nodes_json: Vec<serde_json::Value> = nodes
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
        doc["images"] = serde_json::Value::Array(images_json);
        doc["textures"] = serde_json::Value::Array(textures_json);
    }

    let mut json_bytes = serde_json::to_vec(&doc).expect("serialize multi-node glTF JSON");
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let total_len_u32 = u32::try_from(total_len).expect("GLB total length fits in u32");
    let json_len_u32 = u32::try_from(json_bytes.len()).expect("GLB JSON length fits in u32");
    let bin_len_u32 = u32::try_from(bin.len()).expect("GLB BIN length fits in u32");

    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&total_len_u32.to_le_bytes());
    out.extend_from_slice(&json_len_u32.to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&bin_len_u32.to_le_bytes());
    out.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::box_mesh;
    use serde_json::Value;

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

    fn pack_raw_bytes_glb(json_raw: &[u8], bin_payload: &[u8]) -> Vec<u8> {
        let mut jb = json_raw.to_vec();
        while !jb.len().is_multiple_of(4) {
            jb.push(b' ');
        }
        let mut bb = bin_payload.to_vec();
        while !bb.len().is_multiple_of(4) {
            bb.push(0);
        }
        let total = 12 + 8 + jb.len() + 8 + bb.len();
        let total_u32 = u32::try_from(total).unwrap();
        let jb_u32 = u32::try_from(jb.len()).unwrap();
        let bb_u32 = u32::try_from(bb.len()).unwrap();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&total_u32.to_le_bytes());
        out.extend_from_slice(&jb_u32.to_le_bytes());
        out.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
        out.extend_from_slice(&jb);
        out.extend_from_slice(&bb_u32.to_le_bytes());
        out.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(&bb);
        out
    }

    fn pack_custom_json_glb(json_val: &Value, bin_payload: &[u8]) -> Vec<u8> {
        let jb = serde_json::to_vec(json_val).unwrap();
        pack_raw_bytes_glb(&jb, bin_payload)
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
        assert!(synth_doc.nodes[0].mirrored_winding);
        for v in &synth_doc.meshes[0].vertices {
            assert!((Vec3::from_array(v.normal) - Vec3::Z).length() < 1e-5);
            assert!((Vec3::from_slice(&v.tangent[0..3]) - Vec3::X).length() < 1e-5);
            assert_eq!(v.tangent[3], 1.0);
        }
    }

    #[test]
    fn glb_rejects_oversized_png_ihdr_bomb_before_allocating() {
        let mut fake_png = Vec::with_capacity(40);
        fake_png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        fake_png.extend_from_slice(&13u32.to_be_bytes());
        fake_png.extend_from_slice(b"IHDR");
        fake_png.extend_from_slice(&20_000u32.to_be_bytes());
        fake_png.extend_from_slice(&20_000u32.to_be_bytes());
        fake_png.extend_from_slice(&[8, 6, 0, 0, 0]);
        fake_png.extend_from_slice(&0u32.to_be_bytes());

        let bomb_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": fake_png.len() }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": fake_png.len() }],
            "images": [{ "bufferView": 0, "mimeType": "image/png" }]
        });
        let glb = pack_custom_json_glb(&bomb_json, &fake_png);
        assert!(glb.len() < 360);
        let err =
            decode_glb_bytes(&glb).expect_err("20000x20000 PNG IHDR must be rejected pre-decode");
        assert!(matches!(err, GltfError::LimitExceeded(_)));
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
            let ok_glb = build_chain_glb(MAX_GLTF_HIERARCHY_DEPTH);
            let doc = decode_glb_bytes(&ok_glb).expect("256-deep chain must succeed");
            let leaf_x = doc.nodes[MAX_GLTF_HIERARCHY_DEPTH - 1]
                .world_matrix
                .w_axis
                .x;
            let expected_x = u16::try_from(MAX_GLTF_HIERARCHY_DEPTH)
                .map(f32::from)
                .unwrap_or(256.0);
            assert!((leaf_x - expected_x).abs() < 1e-3);

            let deep_glb = build_chain_glb(MAX_GLTF_HIERARCHY_DEPTH + 1);
            let deep_err =
                decode_glb_bytes(&deep_glb).expect_err("257-deep chain must hit depth cap");
            assert!(matches!(deep_err, GltfError::LimitExceeded(_)));

            let huge_glb = build_chain_glb(5_000);
            let huge_err =
                decode_glb_bytes(&huge_glb).expect_err("5,000-node chain must hit node cap");
            assert!(matches!(huge_err, GltfError::LimitExceeded(_)));

            let cycle_json = serde_json::json!({
                "asset": { "version": "2.0" },
                "nodes": [
                    { "children": [1] },
                    { "children": [0] }
                ]
            });
            let cycle_err = decode_glb_bytes(&pack_custom_json_glb(&cycle_json, &[]))
                .expect_err("2-node cycle must be rejected");
            assert!(matches!(cycle_err, GltfError::NodeCycle(_)));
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
        let vert_count = 2_001usize;
        let mut small_vert_bin = vec![0u8; vert_count * 12];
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
        let err_v = decode_glb_bytes(&vertex_bomb_glb).expect_err(
            "reused POSITION accessor exceeding MAX_GLTF_TOTAL_VERTICES must fail pre-read",
        );
        match &err_v {
            GltfError::LimitExceeded(msg) => assert!(msg.contains("cumulative vertex count")),
            other => panic!("expected LimitExceeded, got {other:?}"),
        }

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
        let err_i = decode_glb_bytes(&pack_custom_json_glb(&idx_bomb_json, &small_idx_bin))
            .expect_err(
                "reused index accessor exceeding MAX_GLTF_TOTAL_INDICES must fail pre-read",
            );
        match &err_i {
            GltfError::LimitExceeded(msg) => assert!(msg.contains("cumulative index count")),
            other => panic!("expected LimitExceeded, got {other:?}"),
        }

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
            GltfError::LimitExceeded(msg) => assert!(msg.contains("cumulative primitive count")),
            other => panic!("expected LimitExceeded, got {other:?}"),
        }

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
            GltfError::LimitExceeded(msg) => assert!(msg.contains("cumulative decoded RGBA size")),
            other => panic!("expected LimitExceeded pre-decode, got {other:?}"),
        }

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
        let err_inst = decode_glb_bytes(&pack_custom_json_glb(&inst_bomb_json, &tri36))
            .expect_err("257 nodes x 64 submeshes > MAX_GLTF_SCENE_SUBMESH_INSTANCES must fail");
        assert!(matches!(err_inst, GltfError::LimitExceeded(_)));
    }

    #[test]
    fn glb_rejects_deep_json_nesting_bomb_pre_parse() {
        // Deep JSON nesting bomb (`> MAX_GLTF_JSON_DEPTH = 64`):
        let mut deep_json = br#"{"asset":{"version":"2.0"},"extras":"#.to_vec();
        deep_json.extend(std::iter::repeat_n(b'[', 128));
        deep_json.push(b'0');
        deep_json.extend(std::iter::repeat_n(b']', 128));
        deep_json.push(b'}');
        let err_deep = decode_glb_bytes(&pack_raw_bytes_glb(&deep_json, &[]))
            .expect_err("128-deep JSON nesting must be rejected pre-parse");
        assert!(matches!(err_deep, GltfError::LimitExceeded(_)));
    }

    #[test]
    fn glb_rejects_u32_overflow_counts_offsets_sparse_and_invalid_scenes_on_native_and_wasi() {
        // 1. `count: 4294967299` (2^32 + 3) and `byteOffset: 4294967296` (2^32) MUST NOT truncate
        //    to `3` and `0` on 32-bit `wasm32`!
        let mut tri36 = [0u8; 36];
        tri36[12..16].copy_from_slice(&1.0f32.to_le_bytes());
        tri36[28..32].copy_from_slice(&1.0f32.to_le_bytes());

        let count_overflow_raw = br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":36}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":4294967299,"type":"VEC3"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        let err_cnt = decode_glb_bytes(&pack_raw_bytes_glb(count_overflow_raw, &tri36))
            .expect_err("count = 2^32 + 3 must fail on both 32-bit wasm32 and 64-bit native");
        assert!(
            matches!(
                err_cnt,
                GltfError::InvalidReference(_) | GltfError::LimitExceeded(_)
            ),
            "got {err_cnt:?}"
        );

        let offset_overflow_raw = br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":36}],"bufferViews":[{"buffer":0,"byteOffset":4294967296,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        let err_off = decode_glb_bytes(&pack_raw_bytes_glb(offset_overflow_raw, &tri36))
            .expect_err("byteOffset = 2^32 must fail on both 32-bit wasm32 and 64-bit native");
        assert!(matches!(err_off, GltfError::InvalidReference(_)));

        // 2. `accessor.sparse` must be rejected explicitly even when `bufferView` is present!
        let sparse_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": 36 }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 36 }],
            "accessors": [{
                "bufferView": 0,
                "componentType": COMP_F32,
                "count": 3,
                "type": "VEC3",
                "sparse": { "count": 1 }
            }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }]
        });
        let err_sparse = decode_glb_bytes(&pack_custom_json_glb(&sparse_json, &tri36))
            .expect_err("sparse accessor must be rejected");
        assert!(matches!(
            err_sparse,
            GltfError::UnsupportedAccessorFormat(_)
        ));

        // 3. Out-of-range `scene` (`scene >= scenes.len()` and `scene: 0` with `scenes: []`):
        let bad_scene1 = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 2,
            "scenes": [{ "nodes": [] }]
        });
        assert!(matches!(
            decode_glb_bytes(&pack_custom_json_glb(&bad_scene1, &[])),
            Err(GltfError::InvalidReference(_))
        ));
        let bad_scene2 = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": []
        });
        assert!(matches!(
            decode_glb_bytes(&pack_custom_json_glb(&bad_scene2, &[])),
            Err(GltfError::InvalidReference(_))
        ));

        // 4. Duplicate index in `scene.nodes` (`[0, 0]`), non-root child in `scene.nodes` (`[0, 1]`),
        //    duplicate index in `node.children` (`[1, 1]`), and oversized `scene.nodes` (`> 4096`):
        let dup_roots = serde_json::json!({
            "asset": { "version": "2.0" },
            "nodes": [{}],
            "scenes": [{ "nodes": [0, 0] }],
            "scene": 0
        });
        assert!(matches!(
            decode_glb_bytes(&pack_custom_json_glb(&dup_roots, &[])),
            Err(GltfError::InvalidReference(_))
        ));

        let non_root_in_scene = serde_json::json!({
            "asset": { "version": "2.0" },
            "nodes": [{ "children": [1] }, {}],
            "scenes": [{ "nodes": [0, 1] }],
            "scene": 0
        });
        assert!(matches!(
            decode_glb_bytes(&pack_custom_json_glb(&non_root_in_scene, &[])),
            Err(GltfError::InvalidReference(_))
        ));

        let dup_children = serde_json::json!({
            "asset": { "version": "2.0" },
            "nodes": [{ "children": [1, 1] }, {}],
            "scenes": [{ "nodes": [0] }],
            "scene": 0
        });
        assert!(matches!(
            decode_glb_bytes(&pack_custom_json_glb(&dup_children, &[])),
            Err(GltfError::InvalidReference(_))
        ));

        let many_roots: Vec<usize> = vec![0; MAX_GLTF_NODES + 1];
        let overflow_roots = serde_json::json!({
            "asset": { "version": "2.0" },
            "nodes": [{}],
            "scenes": [{ "nodes": many_roots }],
            "scene": 0
        });
        assert!(matches!(
            decode_glb_bytes(&pack_custom_json_glb(&overflow_roots, &[])),
            Err(GltfError::LimitExceeded(_))
        ));
    }

    #[test]
    fn glb_multi_node_hierarchy_propagates_trs_and_single_vs_double_mirror_winding() {
        let cube = box_mesh(Vec3::new(0.8, 1.0, 0.6));
        let png = make_tiny_2x2_png();
        let meshes = [
            GlbMeshEntry::pbr(&cube, Color::rgba(0.9, 0.4, 0.25, 1.0), 0.5, Some(&png)),
            GlbMeshEntry::pbr(&cube, Color::rgba(0.3, 0.75, 0.95, 0.35), 0.35, None),
        ];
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

        assert!(!scene.nodes[0].mirrored_winding);
        assert!(scene.nodes[1].mirrored_winding);
        assert!(scene.nodes[2].mirrored_winding);
        assert!(!scene.nodes[3].mirrored_winding);

        let leaf2_pos = scene.nodes[2].world_matrix.w_axis.truncate();
        let leaf3_pos = scene.nodes[3].world_matrix.w_axis.truncate();
        assert!((leaf2_pos - Vec3::new(3.0, 3.0, -3.0)).length() < 1e-5);
        assert!((leaf3_pos - Vec3::new(3.0, 0.0, -3.0)).length() < 1e-5);
    }
}
