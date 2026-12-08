//! Phase 2 3D Milestone `M3` CPU & GPU verification suite (`ADR-0010` §3.2, §5.2, §6):
//!
//! 1. Untrusted-input `.glb` reused-accessor & reused-bufferView negative amplification pins.
//! 2. CPU box-filter mipmap chain (`build_cpu_mipmap_chain`) `Rgba8UnormSrgb` (`~188` sRGB energy
//!    preservation) vs linear `Rgba8Unorm` (`128` linear) & odd-NPOT preservation pins.
//! 3. `Mesh3d`-scoped root-first `PreviousTransform` hierarchy interpolation CPU & GPU property
//!    pins (`alpha = 0.0`, `0.5`, `1.0`), leaving 2D `extract_sprites` untouched.
//! 4. GPU multi-node `.glb` spawning (`spawn_gltf_scene`) & multi-node `FrontFace::Cw`
//!    (single-mirror `det < 0`) vs `FrontFace::Ccw` (double-mirror `det > 0`) backface-culled
//!    winding parity pins across Vulkan and GL.
//! 5. GPU minified trilinear mipmap sampling pins (`Rgba8UnormSrgb` base-colour vs linear
//!    `Rgba8Unorm` ambient-occlusion map).
//! 6. 2D byte-identity off-pin round-trip recovery + `M3` 3-panel visual proof strip PNG.
#![cfg(all(not(target_arch = "wasm32"), feature = "mesh3d"))]

use std::time::Duration;

use engine_assets::{AssetServer, ImageAsset};
use engine_core::{
    Color, GlobalTransform, InheritedVisibility, PreviousTransform, Resources, ScalingMode, Time,
    Transform, ViewportConfig, Visibility, World,
};
use engine_ecs::Parent;
use engine_mesh::{
    Camera3d, GlbMeshEntry, GlbNodeEntry, GltfError, MAX_GLTF_HIERARCHY_DEPTH,
    MAX_GLTF_TOTAL_INDICES, MAX_GLTF_TOTAL_VERTICES, Mesh3d, MeshAsset, OrbitFlyCameraController,
    Projection3d, RenderResolution3d, ShadingModel3d, SkyMode3d, StandardMaterial3d, Vertex3d,
    box_mesh, cylinder, decode_glb_bytes, encode_multi_node_glb, load_glb_from_bytes, plane,
    srgb_channel_to_linear, torus, uv_sphere,
};
use engine_render::mesh3d::{
    ExtractedScene3d, MAX_HIERARCHY_DEPTH_3D, Mesh3dFrameStats, build_cpu_mipmap_chain,
    extract_mesh3d, spawn_gltf_scene,
};
use engine_render::{
    DirectionalLight, ExternalTarget, RenderFrameStats, RenderTarget, Renderer, SkyLight,
    extract_lighting, extract_look, extract_sprites, extract_view_zoom, read_texture_rgba8, wgpu,
};
use glam::{Quat, UVec2, Vec2, Vec3};

mod common;

use common::{
    EXPECTED_2D_FRAC_D2_FILT_OUTPUT_SHA256, EXPECTED_2D_FRAC_D2_OUTPUT_SHA256,
    EXPECTED_2D_FRAC_D2_SCENE_SHA256, EXPECTED_2D_OUTPUT_SHA256, EXPECTED_2D_SCENE_SHA256,
    FRAC_D2_EXPECTED_SHIFT, FRAC_D2_FILT_OUTPUT_SIZE, FRAC_D2_INT_OUTPUT_SIZE,
    assert_conformant_canonical_2d_frame, assert_conformant_fractional_density2_2d_frame,
    build_canonical_2d_fixture, build_fractional_density2_2d_fixture,
    format_unpinned_2d_frac_d2_sha256_skip_banner, format_unpinned_2d_sha256_skip_banner, gpu,
    gpu_with_info, resolve_pinned_sha256_policy_from_env, sha256_hex,
};

const LOGICAL_SMALL: UVec2 = UVec2::new(64, 36);
const OUT_SMALL: UVec2 = UVec2::new(128, 72);
const OUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn small_viewport(clear: Color) -> ViewportConfig {
    ViewportConfig {
        internal_size: LOGICAL_SMALL,
        scaling_mode: ScalingMode::Letterbox,
        scene_density: 1,
        clear_color: clear,
        ..ViewportConfig::default()
    }
}

fn render_external(
    renderer: &mut Renderer,
    world: &World,
    res: &Resources,
    out_size: UVec2,
    run_mesh3d_extract: bool,
) -> (RenderFrameStats, Mesh3dFrameStats, Vec<u8>, Vec<u8>, bool) {
    let mut rw = Resources::new();
    extract_look(world, res, &mut rw);
    extract_lighting(world, res, &mut rw);
    extract_sprites(world, res, &mut rw);
    extract_view_zoom(world, res, &mut rw);
    if run_mesh3d_extract {
        extract_mesh3d(world, res, &mut rw);
    }
    let has_scene3d = rw.get::<ExtractedScene3d>().is_some();

    let out_tex = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("gpu_3d_m3_out"),
            size: wgpu::Extent3d {
                width: out_size.x,
                height: out_size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
    let target = RenderTarget::External(ExternalTarget {
        view: out_tex.create_view(&wgpu::TextureViewDescriptor::default()),
        size: out_size,
        format: OUT_FORMAT,
    });
    let stats = renderer.render_frame(&rw, res, &target);
    let stats_3d = renderer.mesh3d_stats();
    let scene_bytes =
        read_texture_rgba8(renderer.gpu(), renderer.scene_target().color_texture()).unwrap();
    let out_bytes = read_texture_rgba8(renderer.gpu(), &out_tex).unwrap();
    (stats, stats_3d, scene_bytes, out_bytes, has_scene3d)
}

fn pixel_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn luma_srgb(px: [u8; 4]) -> f32 {
    0.2126 * (px[0] as f32 / 255.0)
        + 0.7152 * (px[1] as f32 / 255.0)
        + 0.0722 * (px[2] as f32 / 255.0)
}

fn luma_linear(px: [u8; 4]) -> f32 {
    0.2126 * srgb_channel_to_linear(px[0] as f32 / 255.0)
        + 0.7152 * srgb_channel_to_linear(px[1] as f32 / 255.0)
        + 0.0722 * srgb_channel_to_linear(px[2] as f32 / 255.0)
}

fn encode_rgba8_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let crc32 = |bytes: &[u8]| -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    };
    let adler32 = |bytes: &[u8]| -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in bytes {
            a = (a + u32::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        (b << 16) | a
    };
    let row_bytes = (width * 4) as usize;
    let mut raw = Vec::with_capacity((row_bytes + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * row_bytes..(y + 1) * row_bytes]);
    }
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65_535 + 2) * 5 + 6);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let chunks: Vec<&[u8]> = if raw.is_empty() {
        vec![&[]]
    } else {
        raw.chunks(65_535).collect()
    };
    for (idx, chunk) in chunks.iter().enumerate() {
        zlib.push(u8::from(idx + 1 == chunks.len()));
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let write_chunk = |out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]| {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let c = crc32(&out[start..]);
        out.extend_from_slice(&c.to_be_bytes());
    };
    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = 6;
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &zlib);
    write_chunk(&mut png, b"IEND", &[]);
    png
}

fn pack_raw_glb(json_str: &str, bin_payload: &[u8]) -> Vec<u8> {
    let mut jb = json_str.as_bytes().to_vec();
    while !jb.len().is_multiple_of(4) {
        jb.push(b' ');
    }
    let mut bb = bin_payload.to_vec();
    while !bb.len().is_multiple_of(4) {
        bb.push(0);
    }
    let total = 12 + 8 + jb.len() + 8 + bb.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(jb.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&jb);
    out.extend_from_slice(&(bb.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&bb);
    out
}

/// Builds a single-sided front-facing (`+Z` normal, `FrontFace::Ccw`) quad in the `XY` plane at
/// `z = 0`. When backface culling is active (`double_sided == false`), rendering this quad under
/// any transform requires exact `FrontFace::Cw` (odd mirror) vs `FrontFace::Ccw` (even mirror)
/// pipeline routing or 100% of its triangles get culled!
fn single_sided_plus_z_quad(half_w: f32, half_h: f32) -> MeshAsset {
    let verts = vec![
        Vertex3d {
            position: [-half_w, -half_h, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv0: [0.0, 1.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
            color0: [1.0, 1.0, 1.0, 1.0],
        },
        Vertex3d {
            position: [half_w, -half_h, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv0: [1.0, 1.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
            color0: [1.0, 1.0, 1.0, 1.0],
        },
        Vertex3d {
            position: [half_w, half_h, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv0: [1.0, 0.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
            color0: [1.0, 1.0, 1.0, 1.0],
        },
        Vertex3d {
            position: [-half_w, half_h, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv0: [0.0, 0.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
            color0: [1.0, 1.0, 1.0, 1.0],
        },
    ];
    MeshAsset::from_triangles(
        verts,
        vec![0, 1, 2, 0, 2, 3],
        Some("SingleSidedPlusZQuad".into()),
    )
}

fn time_with_alpha(alpha_millis_of_100: u64) -> Time {
    let mut t = Time::new(10.0); // fixed_step = 100 ms
    if alpha_millis_of_100 > 0 {
        t.advance_by(Duration::from_millis(alpha_millis_of_100));
    }
    t
}

// ---------------------------------------------------------------------------
// 1. Pure CPU Pins: Reused-Accessor GLB Bomb, sRGB vs Linear Mipmaps, & Root-First Interpolation
// ---------------------------------------------------------------------------

#[test]
fn cpu_reused_accessor_glb_negative_mipmap_and_hierarchy_interpolation_pins() {
    // (a) Reused-accessor amplification bomb (> MAX_GLTF_TOTAL_VERTICES & > MAX_GLTF_TOTAL_INDICES):
    let shared_verts = 2_502usize; // divisible by 3 for valid TRIANGLES
    let bin_v = vec![0u8; shared_verts * 12];
    let prim_copies = (MAX_GLTF_TOTAL_VERTICES / shared_verts) + 1; // 801 primitives -> 2,002,500 > 2,000,000
    let mut meshes_v = Vec::new();
    let mut rem = prim_copies;
    while rem > 0 {
        let n = rem.min(128);
        rem -= n;
        let ps = vec!["{\"attributes\":{\"POSITION\":0}}"; n].join(",");
        meshes_v.push(format!("{{\"primitives\":[{ps}]}}"));
    }
    let json_v = format!(
        "{{\"asset\":{{\"version\":\"2.0\"}},\"buffers\":[{{\"byteLength\":{bl}}}],\"bufferViews\":[{{\"buffer\":0,\"byteOffset\":0,\"byteLength\":{bl}}}],\"accessors\":[{{\"bufferView\":0,\"componentType\":5126,\"count\":{shared_verts},\"type\":\"VEC3\"}}],\"meshes\":[{m}]}}",
        bl = bin_v.len(),
        m = meshes_v.join(",")
    );
    let glb_v = pack_raw_glb(&json_v, &bin_v);
    let mut assets = AssetServer::new("");
    assert!(
        matches!(decode_glb_bytes(&glb_v), Err(GltfError::LimitExceeded(_))),
        "decode_glb_bytes must reject reused-accessor vertex amplification pre-read"
    );
    assert!(
        matches!(
            load_glb_from_bytes(&glb_v, &mut assets),
            Err(GltfError::LimitExceeded(_))
        ),
        "load_glb_from_bytes must reject reused-accessor vertex amplification pre-read"
    );

    let shared_indices = 6_000usize;
    let mut bin_i = vec![0u8; 36 + shared_indices * 2];
    bin_i[12..16].copy_from_slice(&1.0f32.to_le_bytes());
    bin_i[28..32].copy_from_slice(&1.0f32.to_le_bytes());
    let idx_copies = (MAX_GLTF_TOTAL_INDICES / shared_indices) + 1; // 1,001 primitives -> 6,006,000 > 6,000,000
    let mut meshes_i = Vec::new();
    let mut rem_i = idx_copies;
    while rem_i > 0 {
        let n = rem_i.min(128);
        rem_i -= n;
        let ps = vec!["{\"attributes\":{\"POSITION\":0},\"indices\":1}"; n].join(",");
        meshes_i.push(format!("{{\"primitives\":[{ps}]}}"));
    }
    let json_i = format!(
        "{{\"asset\":{{\"version\":\"2.0\"}},\"buffers\":[{{\"byteLength\":{bl}}}],\"bufferViews\":[{{\"buffer\":0,\"byteOffset\":0,\"byteLength\":36}},{{\"buffer\":0,\"byteOffset\":36,\"byteLength\":{il}}}],\"accessors\":[{{\"bufferView\":0,\"componentType\":5126,\"count\":3,\"type\":\"VEC3\"}},{{\"bufferView\":1,\"componentType\":5123,\"count\":{shared_indices},\"type\":\"SCALAR\"}}],\"meshes\":[{m}]}}",
        bl = bin_i.len(),
        il = shared_indices * 2,
        m = meshes_i.join(",")
    );
    let glb_i = pack_raw_glb(&json_i, &bin_i);
    assert!(
        matches!(decode_glb_bytes(&glb_i), Err(GltfError::LimitExceeded(_))),
        "decode_glb_bytes must reject reused-accessor index amplification pre-read"
    );

    // (b) CPU mipmap sRGB (~188) vs linear (128) & odd-NPOT preservation:
    let mut checker_4x4 = Vec::with_capacity(4 * 4 * 4);
    for y in 0..4u32 {
        for x in 0..4u32 {
            let v = if ((x + y) & 1) == 0 { 255u8 } else { 0u8 };
            checker_4x4.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let img_4x4 = ImageAsset {
        width: 4,
        height: 4,
        rgba8: checker_4x4,
    };
    let srgb_mips = build_cpu_mipmap_chain(&img_4x4, true).expect("sRGB mip chain");
    let lin_mips = build_cpu_mipmap_chain(&img_4x4, false).expect("linear mip chain");
    assert_eq!(srgb_mips.len(), 3); // 4x4, 2x2, 1x1
    assert_eq!(lin_mips.len(), 3);
    assert_eq!(
        srgb_mips[2].rgba8,
        vec![188, 188, 188, 255],
        "0.5 linear average must encode to ~188 sRGB, not 128"
    );
    assert_eq!(
        lin_mips[2].rgba8,
        vec![128, 128, 128, 255],
        "linear data mipmap must average 0 and 255 to 128"
    );

    // Odd 3x3 NPOT image with 1 white column and 2 black columns -> 1x1 linear mip = 85 (255 / 3)!
    let mut npot_3x3 = Vec::with_capacity(3 * 3 * 4);
    for _y in 0..3 {
        for x in 0..3 {
            let v = if x == 2 { 255u8 } else { 0u8 };
            npot_3x3.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let npot_chain = build_cpu_mipmap_chain(
        &ImageAsset {
            width: 3,
            height: 3,
            rgba8: npot_3x3,
        },
        false,
    )
    .unwrap();
    assert_eq!(npot_chain.len(), 2); // 3x3 -> 1x1
    assert_eq!(
        npot_chain[1].rgba8,
        vec![85, 85, 85, 255],
        "trailing column x=2 must be included in 3x3 -> 1x1 box filter"
    );

    // (c) Root-first `PreviousTransform` 3-level hierarchy interpolation + cycle guard on CPU:
    let mut world = World::new();
    let mesh_h = assets.insert(box_mesh(Vec3::ONE));
    let mat_h = assets.insert(StandardMaterial3d::default());

    let _cam = world.spawn((Camera3d::default(), Transform::from_xyz(0.0, 0.0, 5.0)));
    let gp_prev = Transform {
        position: Vec3::new(0.0, 0.0, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };
    let gp_curr = Transform {
        position: Vec3::new(4.0, 0.0, 0.0),
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        scale: Vec3::ONE,
    };
    let gp = world.spawn((
        gp_curr,
        PreviousTransform(gp_prev),
        GlobalTransform(gp_curr.compute_matrix()),
        Visibility::VISIBLE,
        InheritedVisibility(true),
    ));

    let p_prev = Transform::from_xyz(0.0, 1.0, 0.0);
    let p_curr = Transform::from_xyz(0.0, 3.0, 0.0);
    let p = world.spawn((
        Parent(gp),
        p_curr,
        PreviousTransform(p_prev),
        GlobalTransform(gp_curr.compute_matrix() * p_curr.compute_matrix()),
        Visibility::VISIBLE,
        InheritedVisibility(true),
    ));

    let leaf_tf = Transform::from_xyz(2.0, 0.0, 0.0);
    // Deliberately leave `GlobalTransform` at alpha=1.0 (`gp_curr * p_curr * leaf_tf`) while
    // `leaf` has `PreviousTransform == Transform`: under M2's placeholder, leaf stayed stuck at
    // alpha=1.0; under M3 root-first interpolation, leaf follows `gp(alpha) * p(alpha) * leaf_tf`!
    let leaf = world.spawn((
        Parent(p),
        leaf_tf,
        PreviousTransform(leaf_tf),
        GlobalTransform(
            gp_curr.compute_matrix() * p_curr.compute_matrix() * leaf_tf.compute_matrix(),
        ),
        Visibility::VISIBLE,
        InheritedVisibility(true),
        Mesh3d::single(mesh_h.clone(), mat_h.clone()),
    ));

    for (ms, alpha) in [
        (0u64, 0.0f32),
        (25, 0.25),
        (50, 0.5),
        (75, 0.75),
        (100, 1.0),
    ] {
        let mut res = Resources::new();
        res.insert(time_with_alpha(ms));
        let mut rw = Resources::new();
        extract_mesh3d(&world, &res, &mut rw);
        let extracted = rw.get::<ExtractedScene3d>().expect("ExtractedScene3d");
        let item = extracted
            .meshes
            .iter()
            .find(|m| m.entity_bits == leaf.to_bits().get())
            .expect("leaf Mesh3d extracted");
        let expected = Transform::interpolate(&gp_prev, &gp_curr, alpha).compute_matrix()
            * Transform::interpolate(&p_prev, &p_curr, alpha).compute_matrix()
            * leaf_tf.compute_matrix();
        let diff = (item.world_matrix - expected)
            .to_cols_array()
            .into_iter()
            .map(f32::abs)
            .fold(0.0f32, f32::max);
        assert!(
            diff < 1e-5,
            "root-first hierarchy matrix mismatch at alpha={alpha}: diff={diff}, got={:?}, expected={:?}",
            item.world_matrix,
            expected
        );
    }

    // Malformed cycle guard (`cyc_a -> cyc_b -> cyc_a`): must terminate without hanging and skip
    // cyclic `cyc_a` cleanly without polluting `interp_cache`!
    let cyc_a = world.spawn((
        Transform::from_xyz(1.0, 0.0, 0.0),
        Mesh3d::single(mesh_h.clone(), mat_h.clone()),
    ));
    let cyc_b = world.spawn((Parent(cyc_a), Transform::from_xyz(1.0, 0.0, 0.0)));
    let _ = world.insert_one(cyc_a, Parent(cyc_b));
    let mut rw_cyc = Resources::new();
    extract_mesh3d(&world, &Resources::new(), &mut rw_cyc);
    let cyc_scene = rw_cyc.get::<ExtractedScene3d>().unwrap();
    assert_eq!(cyc_scene.meshes.len(), 1);
    assert_eq!(cyc_scene.meshes[0].entity_bits, leaf.to_bits().get());

    // (d) Legal 256-deep `.glb` chain spawned under `spawn_gltf_scene`'s `scene_root` (257 ECS
    //     entities total <= MAX_HIERARCHY_DEPTH_3D = 272) preserves full `root_transform`, while
    //     chains exceeding `MAX_HIERARCHY_DEPTH_3D` (> 272) skip cleanly without truncated renders!
    assert_eq!(MAX_HIERARCHY_DEPTH_3D, MAX_GLTF_HIERARCHY_DEPTH + 16);
    {
        let mut chain_assets = AssetServer::new("");
        let unit_cube = box_mesh(Vec3::ONE);
        let chain_meshes = [GlbMeshEntry::pbr(&unit_cube, Color::WHITE, 0.5, None)];
        let mut chain_nodes = Vec::with_capacity(MAX_GLTF_HIERARCHY_DEPTH);
        for i in 0..MAX_GLTF_HIERARCHY_DEPTH {
            let is_leaf = i + 1 == MAX_GLTF_HIERARCHY_DEPTH;
            chain_nodes.push(GlbNodeEntry::trs(
                format!("ChainNode{i}"),
                is_leaf.then_some(0),
                Transform::from_xyz(1.0, 0.0, 0.0),
                if is_leaf { vec![] } else { vec![i + 1] },
            ));
        }
        let chain_glb = encode_multi_node_glb(&chain_meshes, &chain_nodes, &[0]);
        let chain_scene =
            load_glb_from_bytes(&chain_glb, &mut chain_assets).expect("load 256-deep .glb");

        let mut w256 = World::new();
        w256.spawn((Camera3d::default(), Transform::from_xyz(0.0, 0.0, 10.0)));
        let root_tf = Transform::from_xyz(100.0, 20.0, -5.0);
        let spawned_256 = spawn_gltf_scene(&mut w256, &chain_scene, root_tf);
        assert_eq!(spawned_256.mesh_entities.len(), 1);

        let mut rw256 = Resources::new();
        extract_mesh3d(&w256, &Resources::new(), &mut rw256);
        let ext256 = rw256.get::<ExtractedScene3d>().unwrap();
        assert_eq!(ext256.meshes.len(), 1);
        let leaf_pos = ext256.meshes[0].world_matrix.w_axis.truncate();
        assert!(
            (leaf_pos - Vec3::new(356.0, 20.0, -5.0)).length() < 1e-3,
            "256-deep .glb under scene_root (257 entities) must include root_transform (100+256, 20, -5), got {leaf_pos:?}"
        );

        // Wrap `scene_root` under 17 more `Parent` entities (257 + 17 = 274 > 272) -> clean skip!
        let mut top = spawned_256.scene_root;
        for _ in 0..17 {
            let next_p = w256.spawn((
                Transform::from_xyz(10.0, 0.0, 0.0),
                Visibility::VISIBLE,
                InheritedVisibility(true),
            ));
            let _ = w256.insert_one(top, Parent(next_p));
            top = next_p;
        }
        extract_mesh3d(&w256, &Resources::new(), &mut rw256);
        assert!(
            rw256.get::<ExtractedScene3d>().unwrap().meshes.is_empty(),
            "> MAX_HIERARCHY_DEPTH_3D (274 > 272) entity must skip cleanly instead of rendering truncated"
        );
    }

    // (e) Alpha-weighted sRGB mipmap cutout fringe immunity + LUT performance (< 400 ms on 2048x2048):
    {
        let cutout_2x2 = ImageAsset {
            width: 2,
            height: 2,
            rgba8: vec![
                0, 255, 0, 255, // opaque green leaf texel
                0, 0, 0, 0, // transparent black empty texel
                0, 0, 0, 0, // transparent black empty texel
                0, 0, 0, 0, // transparent black empty texel
            ],
        };
        let cutout_mips = build_cpu_mipmap_chain(&cutout_2x2, true).unwrap();
        assert_eq!(
            cutout_mips[1].rgba8,
            vec![0, 255, 0, 64],
            "alpha-weighted sRGB mip must preserve pure green RGB [0, 255, 0] with zero black fringe bleed"
        );

        let fully_transparent_2x2 = ImageAsset {
            width: 2,
            height: 2,
            rgba8: vec![
                255, 0, 0, 0, //
                255, 0, 0, 0, //
                0, 0, 0, 0, //
                0, 0, 0, 0, //
            ],
        };
        let zero_alpha_mips = build_cpu_mipmap_chain(&fully_transparent_2x2, true).unwrap();
        assert_eq!(zero_alpha_mips[1].rgba8, vec![188, 0, 0, 0]);

        let big_2048 = ImageAsset {
            width: 2048,
            height: 2048,
            rgba8: vec![180u8; 2048 * 2048 * 4],
        };
        let t0 = std::time::Instant::now();
        let big_mips = build_cpu_mipmap_chain(&big_2048, true).unwrap();
        let mip_elapsed = t0.elapsed();
        assert_eq!(big_mips.len(), 12);
        assert!(
            mip_elapsed < Duration::from_millis(400),
            "2048x2048 12-level LUT sRGB mipmap chain must complete in < 400 ms, took {mip_elapsed:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. GPU Multi-Node `.glb` Spawning & Mipmapped sRGB vs Linear Sampling Pins
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_multi_node_glb_spawning_and_mipmapped_srgb_vs_linear_sampling_pins() {
    let gpu = gpu();
    let clear = Color::from_rgba8(10, 12, 18, 255);
    let vp = small_viewport(clear);
    let mut renderer = Renderer::new(gpu, None, &vp);

    // --- Part A: Multi-node `.glb` GPU render pin ---
    {
        let mut assets = AssetServer::new("");
        let mut red_png_rgba = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            red_png_rgba.extend_from_slice(&[240, 60, 48, 255]);
        }
        let mut cyan_png_rgba = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            cyan_png_rgba.extend_from_slice(&[44, 212, 236, 255]);
        }
        let red_png = encode_rgba8_png(4, 4, &red_png_rgba);
        let cyan_png = encode_rgba8_png(4, 4, &cyan_png_rgba);

        let block = box_mesh(Vec3::new(0.85, 0.85, 0.85));
        let meshes = [
            GlbMeshEntry::pbr(&block, Color::WHITE, 0.55, Some(&red_png)),
            GlbMeshEntry::pbr(&block, Color::WHITE, 0.55, Some(&cyan_png)),
            GlbMeshEntry::pbr(&block, Color::from_rgba8(240, 210, 56, 255), 0.45, None),
        ];
        // Root at x=-1.2 (Red), child of Root at local x=+1.2 -> world x=0.0 (Cyan),
        // grandchild of Child at local x=+1.2 -> world x=+1.2 (Gold).
        let nodes = [
            GlbNodeEntry::trs(
                "RootRed",
                Some(0),
                Transform::from_xyz(-1.2, 0.0, 0.0),
                vec![1],
            ),
            GlbNodeEntry::trs(
                "ChildCyan",
                Some(1),
                Transform::from_xyz(1.2, 0.0, 0.0),
                vec![2],
            ),
            GlbNodeEntry::trs(
                "GrandchildGold",
                Some(2),
                Transform::from_xyz(1.2, 0.0, 0.0),
                vec![],
            ),
        ];
        let glb = encode_multi_node_glb(&meshes, &nodes, &[0]);
        let glb_scene = load_glb_from_bytes(&glb, &mut assets).expect("load multi-node .glb");

        let mut world = World::new();
        world.spawn((
            Camera3d {
                projection: Projection3d::Orthographic {
                    vertical_size: 2.7,
                    near: 0.1,
                    far: 30.0,
                },
                sky_mode: SkyMode3d::SolidColor(clear),
                exposure: 1.0,
                ..Camera3d::default()
            },
            Transform::from_xyz(0.0, 0.0, 5.0),
        ));
        world.spawn((DirectionalLight::new(Vec3::new(0.0, 1.0, 0.25))
            .with_color(Vec3::ONE)
            .with_intensity(1.35),));
        let spawned = spawn_gltf_scene(&mut world, &glb_scene, Transform::IDENTITY);
        assert_eq!(spawned.mesh_entities.len(), 3);

        let mut res = Resources::new();
        res.insert(vp.clone());
        res.insert(assets);
        res.insert(SkyLight::new(Vec3::splat(0.25), Vec3::splat(0.15)).with_intensity(1.0));

        let (_stats, s3d, scene_bytes, _out_bytes, has_3d) =
            render_external(&mut renderer, &world, &res, OUT_SMALL, true);
        assert!(has_3d);
        assert_eq!(s3d.drawn_submeshes, 3);

        // SceneTarget is 66x38 (inner 64x36 at offset (1,1)).
        // Orthographic half_height=1.35, aspect=64/36=1.7778 -> half_width=2.4.
        // x=-1.2 -> sx = 1 + (1.2 / 4.8)*64 = 17; x=0.0 -> sx = 33; x=+1.2 -> sx = 49; sy = 19.
        let px_left = pixel_at(&scene_bytes, 66, 17, 19);
        let px_mid = pixel_at(&scene_bytes, 66, 33, 19);
        let px_right = pixel_at(&scene_bytes, 66, 49, 19);
        assert!(
            px_left[0] > px_left[2] + 80,
            "RootRed node expected red-dominant at sx=17, got {px_left:?}"
        );
        assert!(
            px_mid[2] > px_mid[0] + 70 && px_mid[1] > px_mid[0] + 50,
            "ChildCyan node expected cyan-dominant at sx=33, got {px_mid:?}"
        );
        assert!(
            px_right[0] > px_right[2] + 80 && px_right[1] > px_right[2] + 60,
            "GrandchildGold node expected gold-dominant at sx=49, got {px_right:?}"
        );
    }

    // --- Part B: GPU minified CPU-mipmapped `Rgba8UnormSrgb` vs linear `Rgba8Unorm` pin ---
    {
        let mut assets = AssetServer::new("");
        let mut fine_checker = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64u32 {
            for x in 0..64u32 {
                let v = if ((x + y) & 1) == 0 { 255u8 } else { 0u8 };
                fine_checker.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let checker_tex = assets.insert(ImageAsset {
            width: 64,
            height: 64,
            rgba8: fine_checker,
        });

        // 0.72 x 0.72 quad in ortho half_width=2.4 covers ~9.6 x 9.6 SceneTarget pixels,
        // sampling mip ~2.7 of the 64x64 texture!
        let quad = assets.insert(single_sided_plus_z_quad(0.36, 0.36));

        // 1) Left quad (-1.2, 0, 0): unlit base_color_texture (`Rgba8UnormSrgb` mip chain -> 0.5 linear).
        let mut srgb_base_mat = StandardMaterial3d {
            base_color: Color::WHITE,
            base_color_texture: Some(checker_tex.clone()),
            unlit: true,
            ..StandardMaterial3d::default()
        };
        srgb_base_mat.shading_model = ShadingModel3d::Pbr;
        let mat_srgb_h = assets.insert(srgb_base_mat);

        // 2) Middle quad (0.0, 0, 0): ambient-only lit white quad WITH linear `occlusion_texture`
        //    (`Rgba8Unorm` linear mip chain -> R = 128/255 ≈ 0.502 linear occlusion!).
        let mut lin_ao_mat = StandardMaterial3d::pbr(Color::WHITE, 0.9);
        lin_ao_mat.occlusion_texture = Some(checker_tex);
        lin_ao_mat.occlusion_strength = 1.0;
        let mat_ao_h = assets.insert(lin_ao_mat);

        // 3) Right quad (+1.2, 0, 0): identical ambient-only lit white quad WITHOUT occlusion (AO = 1.0).
        let mat_ref_h = assets.insert(StandardMaterial3d::pbr(Color::WHITE, 0.9));

        let mut world = World::new();
        world.spawn((
            Camera3d {
                projection: Projection3d::Orthographic {
                    vertical_size: 2.7,
                    near: 0.1,
                    far: 30.0,
                },
                sky_mode: SkyMode3d::SolidColor(clear),
                exposure: 1.0,
                ..Camera3d::default()
            },
            Transform::from_xyz(0.0, 0.0, 5.0),
        ));
        world.spawn((
            Mesh3d::single(quad.clone(), mat_srgb_h),
            Transform::from_xyz(-1.2, 0.0, 0.0),
        ));
        world.spawn((
            Mesh3d::single(quad.clone(), mat_ao_h),
            Transform::from_xyz(0.0, 0.0, 0.0),
        ));
        world.spawn((
            Mesh3d::single(quad, mat_ref_h),
            Transform::from_xyz(1.2, 0.0, 0.0),
        ));

        let mut res = Resources::new();
        res.insert(vp);
        res.insert(assets);
        // Pure uniform SkyLight ambient (no DirectionalLight) so diffuse radiance scales linearly with AO!
        res.insert(SkyLight::new(Vec3::splat(0.65), Vec3::splat(0.65)).with_intensity(1.0));

        let (_stats, s3d, scene_bytes, _out_bytes, _) =
            render_external(&mut renderer, &world, &res, OUT_SMALL, true);
        assert_eq!(s3d.drawn_submeshes, 3);

        // Verify left sRGB mipmapped quad has uniform anti-aliased interior (no 0/255 Moire spikes!).
        // Note: unlit PBR still tone-maps linear 0.5 through Reinhard/ACES or exposure; check
        // consistency across a 3x3 neighbourhood AND verify linear radiance beats wrong-gamma 0.214!
        let mut srgb_samples = Vec::new();
        for sy in 18..=20 {
            for sx in 16..=18 {
                srgb_samples.push(pixel_at(&scene_bytes, 66, sx, sy)[0]);
            }
        }
        let min_s = *srgb_samples.iter().min().unwrap();
        let max_s = *srgb_samples.iter().max().unwrap();
        assert!(
            max_s.saturating_sub(min_s) <= 4 && min_s >= 170,
            "minified Rgba8UnormSrgb checkerboard must sample uniform ~188 sRGB mip without Moire aliasing, got samples={srgb_samples:?}"
        );

        // Verify linear `Rgba8Unorm` AO mipmap halves linear ambient radiance relative to unoccluded reference!
        let ao_lin = luma_linear(pixel_at(&scene_bytes, 66, 33, 19));
        let ref_lin = luma_linear(pixel_at(&scene_bytes, 66, 49, 19));
        let ratio = ao_lin / ref_lin.max(1e-5);
        assert!(
            (0.42..=0.58).contains(&ratio),
            "minified linear Rgba8Unorm occlusion mip must attenuate linear ambient by ~0.50 (not ~0.73 sRGB!), got ao_lin={ao_lin:.4} ref_lin={ref_lin:.4} ratio={ratio:.4}"
        );
    }
}

// ---------------------------------------------------------------------------
// 3. GPU Root-First `PreviousTransform` Motion & Single- vs Double-Mirror Hierarchy Pins
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_interpolated_parent_child_motion_and_single_vs_double_mirror_hierarchy_pins() {
    let gpu = gpu();
    let clear = Color::from_rgba8(8, 10, 14, 255);
    let vp = small_viewport(clear);
    let mut renderer = Renderer::new(gpu, None, &vp);

    // --- Part A: Interpolated parent -> child `PreviousTransform` motion at alpha = 0.0, 0.5, 1.0 ---
    {
        let mut assets = AssetServer::new("");
        let marker_mesh = assets.insert(box_mesh(Vec3::splat(0.55)));
        let bright_mat = StandardMaterial3d {
            base_color: Color::from_rgba8(250, 220, 80, 255),
            unlit: true,
            ..StandardMaterial3d::default()
        };
        let marker_mat = assets.insert(bright_mat);

        let mut world = World::new();
        world.spawn((
            Camera3d {
                projection: Projection3d::Orthographic {
                    vertical_size: 2.7,
                    near: 0.1,
                    far: 30.0,
                },
                sky_mode: SkyMode3d::SolidColor(clear),
                exposure: 1.0,
                ..Camera3d::default()
            },
            Transform::from_xyz(0.0, 0.0, 5.0),
        ));

        // Parent moves from x = -1.8 to x = +0.6; child sits at constant local offset +0.6 X
        // (so child world X sweeps -1.2 -> 0.0 -> +1.2 across alpha = 0.0, 0.5, 1.0!).
        let parent_prev = Transform::from_xyz(-1.8, 0.0, 0.0);
        let parent_curr = Transform::from_xyz(0.6, 0.0, 0.0);
        let parent_e = world.spawn((
            parent_curr,
            PreviousTransform(parent_prev),
            GlobalTransform(parent_curr.compute_matrix()),
            Visibility::VISIBLE,
            InheritedVisibility(true),
        ));

        let child_local = Transform::from_xyz(0.6, 0.0, 0.0);
        world.spawn((
            Parent(parent_e),
            child_local,
            PreviousTransform(child_local),
            // GlobalTransform is post-tick (x = +1.2); at alpha = 0.5 child MUST render at x = 0.0!
            GlobalTransform(parent_curr.compute_matrix() * child_local.compute_matrix()),
            Visibility::VISIBLE,
            InheritedVisibility(true),
            Mesh3d::single(marker_mesh, marker_mat),
        ));

        let mut res = Resources::new();
        res.insert(vp.clone());
        res.insert(assets);
        let mut centroids_x = Vec::new();
        for ms in [0u64, 50, 100] {
            res.insert(time_with_alpha(ms));
            let (_stats, s3d, scene_bytes, _out_bytes, _) =
                render_external(&mut renderer, &world, &res, OUT_SMALL, true);
            assert_eq!(s3d.drawn_submeshes, 1);

            let mut sum_x = 0.0f32;
            let mut count = 0.0f32;
            for sy in 1..37u32 {
                for sx in 1..65u32 {
                    let px = pixel_at(&scene_bytes, 66, sx, sy);
                    if px[0] > 180 && px[1] > 150 {
                        sum_x += sx as f32;
                        count += 1.0;
                    }
                }
            }
            assert!(
                count >= 16.0,
                "expected lit child pixels at ms={ms}, got count={count}"
            );
            centroids_x.push(sum_x / count);
        }

        let (c0, c_half, c1) = (centroids_x[0], centroids_x[1], centroids_x[2]);
        assert!(
            c0 + 10.0 < c_half && c_half + 10.0 < c1,
            "child centroid must sweep monotonically across screen: alpha(0.0)={c0:.2}, alpha(0.5)={c_half:.2}, alpha(1.0)={c1:.2}"
        );
        let mid_expected = 0.5 * (c0 + c1);
        assert!(
            (c_half - mid_expected).abs() <= 1.25,
            "alpha=0.5 child centroid {c_half:.2} must match midpoint {mid_expected:.2} within 1.25 texels"
        );
    }

    // --- Part B: Multi-node `FrontFace::Cw` (single mirror) vs `FrontFace::Ccw` (double mirror) ---
    {
        let mut assets = AssetServer::new("");
        // Single-sided +Z quad (`double_sided == false` by default in glTF!): wrong front-face
        // parity culls 100% of the node to background clear colour!
        let one_sided_quad = single_sided_plus_z_quad(0.42, 0.42);
        let meshes = [
            GlbMeshEntry::pbr(
                &one_sided_quad,
                Color::from_rgba8(236, 92, 74, 255),
                0.5,
                None,
            ),
            GlbMeshEntry::pbr(
                &one_sided_quad,
                Color::from_rgba8(82, 218, 134, 255),
                0.5,
                None,
            ),
            GlbMeshEntry::pbr(
                &one_sided_quad,
                Color::from_rgba8(96, 168, 246, 255),
                0.5,
                None,
            ),
        ];
        // Node 0: MirroredParent at x = -1.2, scale = (-1, 1, 1) -> det = -1 (`FrontFace::Cw`, Red)
        // Node 1: UnmirroredChild of 0 at local x = -1.2 -> world x = -1.2 + (-1)*(-1.2) = 0.0,
        //         scale = (1, 1, 1) -> world det = -1 (`FrontFace::Cw`, Green)
        // Node 2: DoubleMirroredChild of 0 at local x = -2.4 -> world x = -1.2 + (-1)*(-2.4) = +1.2,
        //         scale = (-1, 1, 1) -> world det = (-1)*(-1) = +1 (`FrontFace::Ccw`, Blue)!
        let nodes = [
            GlbNodeEntry::trs(
                "MirroredParentCw",
                Some(0),
                Transform {
                    position: Vec3::new(-1.2, 0.0, 0.0),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::new(-1.0, 1.0, 1.0),
                },
                vec![1, 2],
            ),
            GlbNodeEntry::trs(
                "InheritedMirrorChildCw",
                Some(1),
                Transform::from_xyz(-1.2, 0.0, 0.0),
                vec![],
            ),
            GlbNodeEntry::trs(
                "DoubleMirrorChildCcw",
                Some(2),
                Transform {
                    position: Vec3::new(-2.4, 0.0, 0.0),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::new(-1.0, 1.0, 1.0),
                },
                vec![],
            ),
        ];
        let glb = encode_multi_node_glb(&meshes, &nodes, &[0]);
        let glb_scene = load_glb_from_bytes(&glb, &mut assets).expect("load mirror hierarchy .glb");
        assert!(glb_scene.nodes[0].mirrored_winding);
        assert!(glb_scene.nodes[1].mirrored_winding);
        assert!(!glb_scene.nodes[2].mirrored_winding);

        // Confirm backface culling is genuinely active (`double_sided == false`) on all 3 materials!
        for mat_h in &glb_scene.materials {
            assert!(!assets.get(mat_h).unwrap().double_sided);
        }

        let mut world = World::new();
        world.spawn((
            Camera3d {
                projection: Projection3d::Orthographic {
                    vertical_size: 2.7,
                    near: 0.1,
                    far: 30.0,
                },
                sky_mode: SkyMode3d::SolidColor(clear),
                exposure: 1.0,
                ..Camera3d::default()
            },
            Transform::from_xyz(0.0, 0.0, 5.0),
        ));
        // Head-on sun toward +Z (`world_space::xyh_to_yup((0, 1, 0)) == (0, 0, 1)` = +Z!).
        world.spawn((DirectionalLight::new(Vec3::new(0.0, 1.0, 0.0))
            .with_color(Vec3::ONE)
            .with_intensity(1.4),));
        spawn_gltf_scene(&mut world, &glb_scene, Transform::IDENTITY);

        let mut res = Resources::new();
        res.insert(vp);
        res.insert(assets);
        res.insert(SkyLight::new(Vec3::splat(0.2), Vec3::splat(0.2)).with_intensity(1.0));

        let (_stats, s3d, scene_bytes, _out_bytes, _) =
            render_external(&mut renderer, &world, &res, OUT_SMALL, true);
        assert_eq!(s3d.drawn_submeshes, 3);

        let clear_luma = luma_srgb([8, 10, 14, 255]);
        let px_cw_parent = pixel_at(&scene_bytes, 66, 17, 19);
        let px_cw_child = pixel_at(&scene_bytes, 66, 33, 19);
        let px_ccw_double = pixel_at(&scene_bytes, 66, 49, 19);

        assert!(
            luma_srgb(px_cw_parent) > clear_luma + 0.28 && px_cw_parent[0] > px_cw_parent[2] + 60,
            "single-mirrored parent (Cw) was backface-culled or unlit: {px_cw_parent:?}"
        );
        assert!(
            luma_srgb(px_cw_child) > clear_luma + 0.35 && px_cw_child[1] > px_cw_child[0] + 60,
            "inherited-mirror child (Cw) was backface-culled or unlit: {px_cw_child:?}"
        );
        assert!(
            luma_srgb(px_ccw_double) > clear_luma + 0.30
                && px_ccw_double[2] > px_ccw_double[0] + 60,
            "double-mirrored child (Ccw) was backface-culled or unlit: {px_ccw_double:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 4. 2D Off-Pin Round-Trip Recovery & M3 3-Panel Visual Proof Strip PNG
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m3_2d_off_pin_round_trip_and_visual_proof_strip() {
    let (vp_2d, world_2d, res_2d) = build_canonical_2d_fixture();
    let (gpu, adapter_info) = gpu_with_info();
    let strict_pinned = resolve_pinned_sha256_policy_from_env(&adapter_info);
    let mut renderer = Renderer::new(gpu, None, &vp_2d);

    let run_2d_pass = |renderer: &mut Renderer| -> (Vec<u8>, Vec<u8>) {
        let mut rw = Resources::new();
        extract_look(&world_2d, &res_2d, &mut rw);
        extract_lighting(&world_2d, &res_2d, &mut rw);
        extract_sprites(&world_2d, &res_2d, &mut rw);
        extract_view_zoom(&world_2d, &res_2d, &mut rw);
        extract_mesh3d(&world_2d, &res_2d, &mut rw);
        assert!(rw.get::<ExtractedScene3d>().is_none());

        let out_tex = renderer
            .gpu()
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gpu_3d_m3_2d_pin_out"),
                size: wgpu::Extent3d {
                    width: OUT_SMALL.x,
                    height: OUT_SMALL.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
        let target = RenderTarget::External(ExternalTarget {
            view: out_tex.create_view(&wgpu::TextureViewDescriptor::default()),
            size: OUT_SMALL,
            format: wgpu::TextureFormat::Rgba8Unorm,
        });
        let stats = renderer.render_frame(&rw, &res_2d, &target);
        assert!(stats.rendered);
        assert_eq!(stats.sprites.drawn, 4);
        assert_eq!(renderer.mesh3d_stats(), Default::default());
        let sb =
            read_texture_rgba8(renderer.gpu(), renderer.scene_target().color_texture()).unwrap();
        let ob = read_texture_rgba8(renderer.gpu(), &out_tex).unwrap();
        assert_conformant_canonical_2d_frame(&sb, &ob);
        (sb, ob)
    };

    let (_vp_d2, world_d2, res_d2) = build_fractional_density2_2d_fixture();
    let run_2d_frac_d2_pass = |renderer: &mut Renderer| -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut rw = Resources::new();
        extract_look(&world_d2, &res_d2, &mut rw);
        extract_lighting(&world_d2, &res_d2, &mut rw);
        extract_sprites(&world_d2, &res_d2, &mut rw);
        extract_view_zoom(&world_d2, &res_d2, &mut rw);
        extract_mesh3d(&world_d2, &res_d2, &mut rw);
        assert!(rw.get::<ExtractedScene3d>().is_none());

        let mk_tex = |renderer: &Renderer, size: UVec2| {
            renderer
                .gpu()
                .device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("gpu_3d_m3_2d_frac_d2_out"),
                    size: wgpu::Extent3d {
                        width: size.x,
                        height: size.y,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
        };
        let int_tex = mk_tex(renderer, FRAC_D2_INT_OUTPUT_SIZE);
        let int_target = RenderTarget::External(ExternalTarget {
            view: int_tex.create_view(&wgpu::TextureViewDescriptor::default()),
            size: FRAC_D2_INT_OUTPUT_SIZE,
            format: wgpu::TextureFormat::Rgba8Unorm,
        });
        let st_int = renderer.render_frame(&rw, &res_d2, &int_target);
        assert_eq!(st_int.shift, FRAC_D2_EXPECTED_SHIFT);
        assert_eq!(renderer.mesh3d_stats(), Default::default());
        let sb =
            read_texture_rgba8(renderer.gpu(), renderer.scene_target().color_texture()).unwrap();
        let ib = read_texture_rgba8(renderer.gpu(), &int_tex).unwrap();

        let filt_tex = mk_tex(renderer, FRAC_D2_FILT_OUTPUT_SIZE);
        let filt_target = RenderTarget::External(ExternalTarget {
            view: filt_tex.create_view(&wgpu::TextureViewDescriptor::default()),
            size: FRAC_D2_FILT_OUTPUT_SIZE,
            format: wgpu::TextureFormat::Rgba8Unorm,
        });
        let _st_filt = renderer.render_frame(&rw, &res_d2, &filt_target);
        let fb = read_texture_rgba8(renderer.gpu(), &filt_tex).unwrap();
        assert_conformant_fractional_density2_2d_frame(&sb, &ib, &fb);
        (sb, ib, fb)
    };

    let (pre_scene, pre_out) = run_2d_pass(&mut renderer);
    let (pre_d2_scene, pre_d2_int, pre_d2_filt) = run_2d_frac_d2_pass(&mut renderer);

    // Build and render a rich M3 3D multi-node `.glb` + mipmapped floor + interpolated hierarchy
    // scene across 3 fixed-tick interpolation phases (`alpha = 0.0, 0.5, 1.0`) on the SAME Renderer!
    let panel_logical = UVec2::new(320, 180);
    let vp_3d = ViewportConfig {
        internal_size: panel_logical,
        scaling_mode: ScalingMode::Letterbox,
        scene_density: 1,
        clear_color: Color::from_rgba8(16, 20, 32, 255),
        ..ViewportConfig::default()
    };

    let mut assets_3d = AssetServer::new("");
    let mut checker_64 = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let major = ((x / 4) + (y / 4)).is_multiple_of(2);
            let fine = ((x + y) & 1) == 0;
            let c = match (major, fine) {
                (true, true) => [206, 196, 178, 255],
                (true, false) => [186, 176, 160, 255],
                (false, true) => [138, 146, 158, 255],
                (false, false) => [120, 128, 140, 255],
            };
            checker_64.extend_from_slice(&c);
        }
    }
    let floor_png = encode_rgba8_png(64, 64, &checker_64);

    let mut banner_16 = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u32 {
        for x in 0..16u32 {
            // Asymmetric diagonal chevron texture so single-mirror vs double-mirror orientation is visible!
            let stripe = x < 5 || (y < 5 && x < 12);
            let c = if stripe {
                [242, 184, 72, 255]
            } else {
                [48, 118, 188, 255]
            };
            banner_16.extend_from_slice(&c);
        }
    }
    let banner_png = encode_rgba8_png(16, 16, &banner_16);

    let floor_m = plane(Vec2::new(11.0, 8.5));
    let pedestal_m = cylinder(0.45, 0.55, 20);
    let arm_m = box_mesh(Vec3::new(2.2, 0.16, 0.22));
    let orb_m = uv_sphere(0.42, 24, 16);
    let ring_m = torus(0.62, 0.12, 24, 12);
    let banner_m = box_mesh(Vec3::new(0.85, 1.05, 0.14));

    let glb_meshes = [
        GlbMeshEntry::pbr(&floor_m, Color::WHITE, 0.78, Some(&floor_png)),
        GlbMeshEntry::pbr(
            &pedestal_m,
            Color::from_rgba8(210, 198, 180, 255),
            0.5,
            None,
        ),
        GlbMeshEntry::pbr(&arm_m, Color::from_rgba8(232, 162, 86, 255), 0.32, None),
        GlbMeshEntry::pbr(&orb_m, Color::from_rgba8(96, 206, 172, 255), 0.28, None),
        GlbMeshEntry::pbr(&ring_m, Color::from_rgba8(238, 196, 98, 255), 0.30, None),
        GlbMeshEntry::pbr(&banner_m, Color::WHITE, 0.44, Some(&banner_png)),
    ];
    let glb_nodes = [
        GlbNodeEntry::trs("MipFloor", Some(0), Transform::IDENTITY, vec![]),
        GlbNodeEntry::trs(
            "Pedestal",
            Some(1),
            Transform::from_xyz(0.0, 0.275, 0.0),
            vec![2],
        ),
        GlbNodeEntry::trs(
            "InterpolatedBoomArm",
            Some(2),
            Transform::from_xyz(0.0, 0.42, 0.0),
            vec![3, 4],
        ),
        GlbNodeEntry::trs(
            "ChildJadeOrb",
            Some(3),
            Transform::from_xyz(1.15, 0.36, 0.0),
            vec![],
        ),
        GlbNodeEntry::trs(
            "ChildGoldRing",
            Some(4),
            Transform {
                position: Vec3::new(-1.15, 0.40, 0.0),
                rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                scale: Vec3::ONE,
            },
            vec![],
        ),
        GlbNodeEntry::trs(
            "SingleMirrorBannerCw",
            Some(5),
            Transform {
                position: Vec3::new(-2.1, 0.72, -1.35),
                rotation: Quat::from_rotation_y(0.22),
                scale: Vec3::new(-1.0, 1.0, 1.0),
            },
            vec![6],
        ),
        GlbNodeEntry::trs(
            "DoubleMirrorBannerCcw",
            Some(5),
            Transform {
                position: Vec3::new(-4.2, 0.0, 0.0), // under parent scale.x=-1 -> world x = +2.1!
                rotation: Quat::from_rotation_y(-0.44),
                scale: Vec3::new(-1.0, 1.0, 1.0),
            },
            vec![],
        ),
    ];
    let glb_bytes = encode_multi_node_glb(&glb_meshes, &glb_nodes, &[0, 1, 5]);
    let glb_scene =
        load_glb_from_bytes(&glb_bytes, &mut assets_3d).expect("decode showcase M3 .glb");

    let mut world_3d = World::new();
    let orbit = OrbitFlyCameraController {
        target: Vec3::new(0.0, 0.65, -0.35),
        distance: 5.4,
        yaw_rad: 0.0,
        pitch_rad: -0.36,
    };
    world_3d.spawn((
        Camera3d {
            projection: Projection3d::Perspective {
                fov_y_radians: 42.0f32.to_radians(),
                near: 0.1,
                far: 50.0,
            },
            resolution: RenderResolution3d::PixelArtSceneTarget,
            sky_mode: SkyMode3d::ProceduralAtmosphere,
            exposure: 1.08,
            active: true,
            order: 0,
        },
        orbit.to_transform(),
    ));
    world_3d.spawn((DirectionalLight::from_angles(132.0, 46.0)
        .with_color(Vec3::new(1.0, 0.94, 0.84))
        .with_intensity(1.15),));

    let spawned = spawn_gltf_scene(&mut world_3d, &glb_scene, Transform::IDENTITY);
    let boom_entity = spawned.node_entities[2].expect("InterpolatedBoomArm entity");
    let arm_prev = Transform {
        position: Vec3::new(0.0, 0.42, 0.0),
        rotation: Quat::from_rotation_y(-0.68),
        scale: Vec3::ONE,
    };
    let arm_curr = Transform {
        position: Vec3::new(0.0, 0.92, 0.0),
        rotation: Quat::from_rotation_y(0.68),
        scale: Vec3::ONE,
    };
    {
        let mut tr = world_3d.get::<&mut Transform>(boom_entity).unwrap();
        *tr = arm_curr;
    }
    {
        let mut ptr = world_3d.get::<&mut PreviousTransform>(boom_entity).unwrap();
        ptr.0 = arm_prev;
    }

    let mut res_3d = Resources::new();
    res_3d.insert(vp_3d);
    res_3d.insert(assets_3d);
    res_3d.insert(
        SkyLight::new(Vec3::new(0.28, 0.44, 0.72), Vec3::new(0.18, 0.16, 0.14))
            .with_intensity(0.55),
    );
    let mut panels: Vec<Vec<u8>> = Vec::with_capacity(3);
    for ms in [0u64, 50, 100] {
        res_3d.insert(time_with_alpha(ms));
        let (_st, s3d, _sb, panel_rgba, has_3d) =
            render_external(&mut renderer, &world_3d, &res_3d, panel_logical, true);
        assert!(has_3d);
        assert_eq!(s3d.drawn_submeshes, 7);
        panels.push(panel_rgba);
    }
    assert_ne!(
        panels[0], panels[1],
        "alpha=0.0 vs alpha=0.5 panels must differ"
    );
    assert_ne!(
        panels[1], panels[2],
        "alpha=0.5 vs alpha=1.0 panels must differ"
    );

    if let Ok(strip_path) = std::env::var("M3_PROOF_PNG")
        && !strip_path.trim().is_empty()
    {
        // Stitch 3 panels (320x180 each, integer-upscaled 2x -> 640x360 each with 4 px divider)
        // into a crisp 1928x360 M3 contact sheet PNG!
        let pw = 640usize;
        let ph = 360usize;
        let gap = 4usize;
        let total_w = pw * 3 + gap * 2;
        let mut strip = vec![14u8; total_w * ph * 4];
        for px in strip.as_chunks_mut::<4>().0 {
            *px = [12, 15, 22, 255];
        }
        for (pi, panel) in panels.iter().enumerate() {
            let x_off = pi * (pw + gap);
            for y in 0..ph {
                let sy = y / 2;
                for x in 0..pw {
                    let sx = x / 2;
                    let src_i = (sy * 320 + sx) * 4;
                    let dst_i = (y * total_w + x_off + x) * 4;
                    strip[dst_i..dst_i + 4].copy_from_slice(&panel[src_i..src_i + 4]);
                }
            }
        }
        let png_bytes = encode_rgba8_png(total_w as u32, ph as u32, &strip);
        std::fs::write(&strip_path, png_bytes).expect("write M3_PROOF_PNG");
        println!("[gpu_3d_m3] wrote M3 3-panel proof strip to {strip_path}");
    }

    // Round-trip back to BOTH pure-2D frames (canonical d=1 & fractional-camera d=2) on the SAME
    // Renderer and assert exact byte-identity before vs after M3 3D rendering!
    let (post_scene, post_out) = run_2d_pass(&mut renderer);
    let (post_d2_scene, post_d2_int, post_d2_filt) = run_2d_frac_d2_pass(&mut renderer);
    assert_eq!(
        pre_scene, post_scene,
        "Frame 1 SceneTarget round-trip mismatch"
    );
    assert_eq!(
        pre_out, post_out,
        "Frame 1 composite output round-trip mismatch"
    );
    assert_eq!(
        pre_d2_scene, post_d2_scene,
        "Frame 2 (frac_d2) SceneTarget round-trip mismatch"
    );
    assert_eq!(
        pre_d2_int, post_d2_int,
        "Frame 2 (frac_d2) 256x144 output round-trip mismatch"
    );
    assert_eq!(
        pre_d2_filt, post_d2_filt,
        "Frame 2 (frac_d2) 192x108 output round-trip mismatch"
    );

    let scene_sha = sha256_hex(&post_scene);
    let out_sha = sha256_hex(&post_out);
    let d2_scene_sha = sha256_hex(&post_d2_scene);
    let d2_out_sha = sha256_hex(&post_d2_int);
    let d2_filt_sha = sha256_hex(&post_d2_filt);
    if strict_pinned {
        assert_eq!(
            scene_sha, EXPECTED_2D_SCENE_SHA256,
            "gpu_3d_m3 post-3D Frame 1 (canonical_d1) SceneTarget SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        assert_eq!(
            out_sha, EXPECTED_2D_OUTPUT_SHA256,
            "gpu_3d_m3 post-3D Frame 1 (canonical_d1) 128x72 composite SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        assert_eq!(
            d2_scene_sha, EXPECTED_2D_FRAC_D2_SCENE_SHA256,
            "gpu_3d_m3 post-3D Frame 2 (frac_d2) SceneTarget SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        assert_eq!(
            d2_out_sha, EXPECTED_2D_FRAC_D2_OUTPUT_SHA256,
            "gpu_3d_m3 post-3D Frame 2 (frac_d2) 256x144 shift=(1,2) output SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        assert_eq!(
            d2_filt_sha, EXPECTED_2D_FRAC_D2_FILT_OUTPUT_SHA256,
            "gpu_3d_m3 post-3D Frame 2 (frac_d2) 192x108 sharp-bilinear sub_texel_frac output SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        println!(
            "[gpu_3d_m3] STRICT SHA-256 verified on pinned driver: frame=canonical_d1 backend={:?} name={:?} scene_sha256={scene_sha} output_sha256={out_sha}",
            adapter_info.backend, adapter_info.name
        );
        println!(
            "[gpu_3d_m3] STRICT SHA-256 verified on pinned driver: frame=frac_d2 backend={:?} name={:?} scene_sha256={d2_scene_sha} output_sha256={d2_out_sha} filt_output_sha256={d2_filt_sha}",
            adapter_info.backend, adapter_info.name
        );
    } else {
        println!(
            "{}",
            format_unpinned_2d_sha256_skip_banner(
                "gpu_3d_m3",
                &adapter_info,
                true,
                &scene_sha,
                &out_sha,
                "frame=canonical_d1 conformant invariants + M3->2D round-trip byte-identity verified",
            )
        );
        println!(
            "{}",
            format_unpinned_2d_frac_d2_sha256_skip_banner(
                "gpu_3d_m3",
                &adapter_info,
                true,
                (&d2_scene_sha, &d2_out_sha, &d2_filt_sha),
                "frame=frac_d2 conformant shift/sub_texel_frac invariants + M3->2D round-trip byte-identity verified",
            )
        );
    }
}
