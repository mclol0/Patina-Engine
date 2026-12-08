#![forbid(unsafe_code)]
//! GPU-free 3D mesh data model, MikkTSpace procedural primitives, material assets,
//! right-handed Y-up `[0, 1]`-depth projections, 6-plane Gribb-Hartmann frustum culling,
//! stabilized `f64` directional shadow-cascade planning, and self-contained binary glTF 2.0
//! (`.glb`) loading (`ADR-0010` Milestones `M1`–`M5`).
//!
//! All geometry, surface normals, and MikkTSpace tangent frames (`B = (N × T.xyz) * T.w`) live
//! exclusively in glTF 2.0 right-handed Y-up coordinates (`+X` east/right, `+Y` up/height,
//! `+Z` south/toward-viewer, `-Z` north/forward) in metres (`1.0 == 1.0 m`) with counter-clockwise
//! front-face winding (`FrontFace::Ccw`).

pub mod gltf_loader;
pub mod material;
pub mod primitives;
pub mod projection;
pub mod shadow;
pub mod vertex;

pub use gltf_loader::{
    DecodedGltfDocument, DecodedGltfMaterial, GlbMeshEntry, GlbNodeEntry, GltfDecodeStats,
    GltfError, GltfLoadError, GltfNode, GltfSceneAsset, MAX_GLTF_ACCESSORS, MAX_GLTF_BUFFER_BYTES,
    MAX_GLTF_BUFFER_VIEWS, MAX_GLTF_BUFFERS, MAX_GLTF_HIERARCHY_DEPTH, MAX_GLTF_IMAGE_DIMENSION,
    MAX_GLTF_IMAGE_RGBA_BYTES, MAX_GLTF_IMAGES, MAX_GLTF_INDICES_PER_PRIMITIVE,
    MAX_GLTF_JSON_BYTES, MAX_GLTF_JSON_DEPTH, MAX_GLTF_MATERIALS, MAX_GLTF_MESHES, MAX_GLTF_NODES,
    MAX_GLTF_PRIMITIVES_PER_MESH, MAX_GLTF_SAMPLERS, MAX_GLTF_SCENE_INSTANCED_INDICES,
    MAX_GLTF_SCENE_INSTANCED_VERTICES, MAX_GLTF_SCENE_SUBMESH_INSTANCES, MAX_GLTF_SCENES,
    MAX_GLTF_TEXTURES, MAX_GLTF_TOTAL_IMAGE_BYTES, MAX_GLTF_TOTAL_INDICES,
    MAX_GLTF_TOTAL_PNG_CHUNKS, MAX_GLTF_TOTAL_PNG_INPUT_BYTES, MAX_GLTF_TOTAL_PRIMITIVES,
    MAX_GLTF_TOTAL_VERTICES, MAX_GLTF_VERTICES_PER_PRIMITIVE, decode_glb_bytes,
    decode_glb_bytes_with_stats, decode_png_bytes_with_metadata_policy,
    encode_mesh_glb_with_node_matrix, encode_multi_node_glb, encode_single_mesh_glb,
    load_glb_from_bytes,
};
pub use material::{
    AlphaMode3d, MAT_TEX_BASE_COLOR, MAT_TEX_EMISSIVE, MAT_TEX_METALLIC_ROUGHNESS, MAT_TEX_NORMAL,
    MAT_TEX_OCCLUSION, MaterialUniform3d, ShadingModel3d, StandardMaterial3d,
    linear_channel_to_srgb, srgb_channel_to_linear, srgb_color_to_linear_rgba,
};
pub use primitives::{
    box_mesh, capsule, cylinder, icosphere, plane, subdivided_grid, torus, uv_sphere,
};
pub use projection::{
    Camera3d, Frustum3d, FrustumPlane3d, OBLIQUE_HEIGHT_RANGE_3D, OrbitFlyCameraController,
    Projection3d, Ray3d, RenderResolution3d, SkyMode3d, ndc_triangle_signed_area,
    oblique_view_proj_xyh, oblique_view_proj_yup_meters,
};
pub use shadow::{
    DirectionalShadowConfig3d, MAX_DIRECTIONAL_SHADOW_CASCADES, MAX_SHADOW_CASCADE_RESOLUTION,
    MIN_SHADOW_CASCADE_RESOLUTION, POST_SNAP_MIN_GUARD_TEXELS, SHADOW_CASCADE_GUARD_TEXELS,
    ShadowCascadeCount3d, StabilizedDirectionalShadowPlan3d, StabilizedShadowCascade3d,
    WEBGL2_SPEC_MIN_MAX_TEXTURE_DIMENSION_2D, build_world_origin_light_basis,
    compute_stabilized_directional_cascades, compute_stabilized_directional_cascades_with_limit,
};
pub use vertex::{
    Aabb3d, BoundingSphere3d, IndexBuffer3d, Mesh3d, MeshAsset, MeshInstanceGpu,
    MeshValidationError, SubMesh3d, Vertex3d, compute_mikktspace_tangents, compute_smooth_normals,
    is_mirrored_winding,
};
