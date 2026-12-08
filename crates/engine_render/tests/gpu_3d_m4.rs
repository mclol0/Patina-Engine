//! Phase 2 3D Milestone `M4` GPU verification suite (`ADR-0010` §3.3, §4.3, §5.1, §6):
//!
//! 1. Stabilized 1-cascade & 2-cascade `Depth24Plus` + `sampler_comparison` directional shadows
//!    across both `ShadingModel3d::Pbr` and `ShadingModel3d::StylizedBanded` (`ADR-0007` `v_k`),
//!    acne-free lit surfaces, near-vs-far cascade split & sharpness, `3×3` PCF smooth penumbra vs
//!    1-tap hard step, upstream off-frustum caster pancaking, `DirectionalLight::with_shadows(false)`,
//!    and `Mesh3d { receive_shadows: false }`.
//! 2. `AlphaMode3d::Mask` cutout shadow holes, multi-node mirrored `.glb` (`FrontFace::Cw` single-
//!    mirror vs `FrontFace::Ccw` double-mirror) caster parity, and `ShadowCaster3d(bool)` overrides
//!    (including `AlphaMode3d::Blend` opt-in and opaque opt-out).
//! 3. Zero-swimming camera-motion stability pin across 20 sub-texel translations, multi-texel
//!    grid-step translations, and yaw/pitch rotations projecting fixed world-space ground points.
//! 4. `DirectionalShadowSettings3d::disabled()` vs absent-resource byte-identity, two-frame 5-digest
//!    2D off-pin round-trip recovery, and `M4` 3-panel visual comparison strip (`M4_PROOF_PNG`).
#![cfg(all(not(target_arch = "wasm32"), feature = "mesh3d"))]

use engine_assets::{AssetServer, ImageAsset};
use engine_core::{Color, Resources, ScalingMode, Transform, ViewportConfig, World};
use engine_mesh::{
    AlphaMode3d, Camera3d, DirectionalShadowConfig3d, GlbMeshEntry, GlbNodeEntry, Mesh3d,
    OrbitFlyCameraController, Projection3d, RenderResolution3d, ShadingModel3d,
    ShadowCascadeCount3d, SkyMode3d, StandardMaterial3d, box_mesh,
    compute_stabilized_directional_cascades, cylinder, encode_multi_node_glb, load_glb_from_bytes,
    plane, srgb_channel_to_linear, torus, uv_sphere,
};
use engine_render::lighting::{LightReference, LightingSettings};
use engine_render::mesh3d::{
    DirectionalShadowSettings3d, ExtractedScene3d, Mesh3dFrameStats, RenderStats3d, ShadowCaster3d,
    extract_mesh3d, spawn_gltf_scene,
};
use engine_render::{
    DirectionalLight, ExternalTarget, LookQuality, LookSettings, RenderFrameStats, RenderTarget,
    Renderer, SkyLight, extract_lighting, extract_look, extract_sprites, extract_view_zoom,
    read_texture_rgba8, wgpu,
};
use glam::{Mat3, Quat, UVec2, Vec2, Vec3};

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

const OUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn viewport_for(size: UVec2, clear: Color) -> ViewportConfig {
    ViewportConfig {
        internal_size: size,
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
) -> (RenderFrameStats, RenderStats3d, Vec<u8>, Vec<u8>, bool) {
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
            label: Some("gpu_3d_m4_out"),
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
    let stats_3d: RenderStats3d = renderer.mesh3d_stats();
    let stats_3d_as_mesh: Mesh3dFrameStats = stats_3d;
    assert_eq!(stats_3d, stats_3d_as_mesh);
    let scene_bytes =
        read_texture_rgba8(renderer.gpu(), renderer.scene_target().color_texture()).unwrap();
    let out_bytes = read_texture_rgba8(renderer.gpu(), &out_tex).unwrap();
    (stats, stats_3d, scene_bytes, out_bytes, has_scene3d)
}

fn pixel_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn luma_linear(px: [u8; 4]) -> f32 {
    0.2126 * srgb_channel_to_linear(px[0] as f32 / 255.0)
        + 0.7152 * srgb_channel_to_linear(px[1] as f32 / 255.0)
        + 0.0722 * srgb_channel_to_linear(px[2] as f32 / 255.0)
}

fn max_channel_abs_diff(a: [u8; 4], b: [u8; 4]) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}

fn transform_looking_at(eye: Vec3, target: Vec3, up: Vec3) -> Transform {
    let back = (eye - target).normalize();
    let right = up.cross(back).normalize();
    let cam_up = back.cross(right);
    let rot = Quat::from_mat3(&Mat3::from_cols(right, cam_up, back)).normalize();
    Transform {
        position: eye,
        rotation: rot,
        scale: Vec3::ONE,
    }
}

/// Projects a 3D world-space point into `(px, py)` pixel coordinates inside an unletterboxed
/// `vp_size` Route A2 render target, returning `None` if behind the camera or outside the viewport.
fn world_to_pixel(
    world_pos: Vec3,
    cam: &Camera3d,
    cam_tf: &Transform,
    vp_size: UVec2,
) -> Option<(u32, u32)> {
    let aspect = vp_size.x as f32 / vp_size.y.max(1) as f32;
    let vp = cam.view_proj(cam_tf, aspect);
    let clip = vp * world_pos.extend(1.0);
    if clip.w <= 1e-5 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if !(-0.98..=0.98).contains(&ndc.x)
        || !(-0.98..=0.98).contains(&ndc.y)
        || !(0.0..=1.0).contains(&ndc.z)
    {
        return None;
    }
    let u = 0.5 * (ndc.x + 1.0);
    let v = 0.5 * (1.0 - ndc.y);
    let px = (u * vp_size.x as f32)
        .floor()
        .clamp(0.0, (vp_size.x - 1) as f32) as u32;
    let py = (v * vp_size.y as f32)
        .floor()
        .clamp(0.0, (vp_size.y - 1) as f32) as u32;

    // Cross-check with `Camera3d::screen_to_ray` when `world_pos` lies on the `y = 0` ground plane:
    // verify the ray through pixel centre `(px + 0.5, py + 0.5)` intersects `y = 0` in front of the
    // camera and re-projects back to `(px + 0.5, py + 0.5)` within sub-pixel precision.
    if world_pos.y.abs() < 1e-4 {
        let ray = cam.screen_to_ray(
            cam_tf,
            Vec2::new(px as f32 + 0.5, py as f32 + 0.5),
            vp_size.as_vec2(),
        );
        assert!(ray.direction.y.abs() > 1e-4);
        let t = -ray.origin.y / ray.direction.y;
        assert!(t > 0.0);
        let hit = ray.origin + ray.direction * t;
        let hit_clip = vp * hit.extend(1.0);
        let hit_ndc = hit_clip.truncate() / hit_clip.w;
        let hit_px = 0.5 * (hit_ndc.x + 1.0) * vp_size.x as f32;
        let hit_py = 0.5 * (1.0 - hit_ndc.y) * vp_size.y as f32;
        assert!(
            (hit_px - (px as f32 + 0.5)).abs() < 0.05 && (hit_py - (py as f32 + 0.5)).abs() < 0.05,
            "screen_to_ray ground hit {hit:?} failed round-trip to pixel centre ({px}+0.5, {py}+0.5): got ({hit_px}, {hit_py})"
        );
    }
    Some((px, py))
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

// ---------------------------------------------------------------------------
// 1. 1-Cascade & 2-Cascade Shadow Golden + PBR & StylizedBanded + PCF + Far Split +Pancaking Pins
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m4_one_and_two_cascade_pbr_and_stylized_pcf_and_acne_free_pins() {
    let gpu = gpu();
    let vp_size = UVec2::new(240, 135);
    let vp = viewport_for(vp_size, Color::from_rgba8(14, 18, 28, 255));
    let mut renderer = Renderer::new(gpu, None, &vp);

    // Sun straight from due East (`compass azimuth = 90°`, `elevation = 45°`):
    // `xyh_to_yup(dir)` = `(+cos 45°, +sin 45°, 0)` = `(+1/sqrt(2), +1/sqrt(2), 0)`.
    // Therefore any caster centered at `(x_c, h_c, z_c)` projects its shadow onto `y = 0` at
    // `(x_c - h_c, 0, z_c)` — strictly along `-X`!
    let sun = DirectionalLight::from_angles(90.0, 45.0)
        .with_color(Vec3::new(1.0, 0.96, 0.90))
        .with_intensity(1.35);
    let sky = SkyLight::new(Vec3::new(0.24, 0.34, 0.52), Vec3::new(0.14, 0.13, 0.12))
        .with_intensity(0.42);

    let mut assets = AssetServer::new("");
    let ground_mesh = assets.insert(plane(Vec2::new(16.0, 44.0)));
    let caster_box = assets.insert(box_mesh(Vec3::new(0.90, 1.50, 1.10)));
    let sphere_mesh = assets.insert(uv_sphere(0.55, 24, 16));
    let no_recv_tile = assets.insert(plane(Vec2::new(0.55, 0.55)));

    let pbr_ground_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(226, 224, 218, 255),
        metallic: 0.0,
        roughness: 0.95,
        shading_model: ShadingModel3d::Pbr,
        ..StandardMaterial3d::default()
    });
    let stylized_ground_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(226, 224, 218, 255),
        shading_model: ShadingModel3d::StylizedBanded {
            bands: 3,
            wrap: 0.0,
            rim_strength: 0.0,
        },
        ..StandardMaterial3d::default()
    });
    let pbr_caster_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(218, 112, 84, 255),
        metallic: 0.05,
        roughness: 0.60,
        shading_model: ShadingModel3d::Pbr,
        ..StandardMaterial3d::default()
    });
    let stylized_caster_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(92, 184, 222, 255),
        shading_model: ShadingModel3d::StylizedBanded {
            bands: 3,
            wrap: 0.15,
            rim_strength: 0.10,
        },
        ..StandardMaterial3d::default()
    });

    let cam = Camera3d {
        projection: Projection3d::Perspective {
            fov_y_radians: 44.0f32.to_radians(),
            near: 0.2,
            far: 60.0,
        },
        resolution: RenderResolution3d::PixelArtSceneTarget,
        sky_mode: SkyMode3d::ProceduralAtmosphere,
        exposure: 1.0,
        active: true,
        order: 0,
    };
    let cam_tf = transform_looking_at(Vec3::new(0.0, 4.2, 3.6), Vec3::new(0.0, 0.0, -4.0), Vec3::Y);

    let mut world = World::new();
    world.spawn((cam.clone(), cam_tf));
    world.spawn((sun,));

    // Left half (`z = -1.2`) PBR ground + PBR box caster + PBR sphere;
    // Near foreground (`z = -3.4`) StylizedBanded ground + StylizedBanded box caster + sphere;
    // Far Cascade-1 region (`z = -17.5`, beyond Cascade 0 split ~9.5 m for max_distance=32 m) far caster!
    world.spawn((
        Transform::from_xyz(0.0, 0.0, -1.2),
        Mesh3d::single(
            assets.insert(plane(Vec2::new(14.0, 2.2))),
            pbr_ground_mat.clone(),
        ),
    ));
    world.spawn((
        Transform::from_xyz(0.0, 0.0, -14.0),
        Mesh3d::single(ground_mesh, stylized_ground_mat.clone()),
    ));

    // PBR near caster at `(1.1, 0.75, -1.2)` -> casts shadow along `-X` covering `x in [-0.85, +0.65], z = -1.2`
    world.spawn((
        Transform::from_xyz(1.1, 0.75, -1.2),
        Mesh3d::single(caster_box.clone(), pbr_caster_mat.clone()),
    ));
    // PBR sun-facing sphere at `(-2.8, 0.55, -1.2)` (clear of ground probes; tests acne-free lit hemisphere)
    world.spawn((
        Transform::from_xyz(-2.8, 0.55, -1.2),
        Mesh3d::single(sphere_mesh.clone(), pbr_caster_mat),
    ));

    // StylizedBanded near caster at `(1.1, 0.75, -2.5)` (view_z ~ 7.0 m < Cascade 0 split ~7.9 m for max_distance=36 m)
    // -> casts shadow covering `x in [-0.85, +0.65], z = -2.5` squarely inside Cascade 0!
    world.spawn((
        Transform::from_xyz(1.1, 0.75, -2.5),
        Mesh3d::single(caster_box.clone(), stylized_caster_mat.clone()),
    ));
    // StylizedBanded sun-facing sphere at `(-2.8, 0.55, -2.5)`
    world.spawn((
        Transform::from_xyz(-2.8, 0.55, -2.5),
        Mesh3d::single(sphere_mesh, stylized_caster_mat.clone()),
    ));

    // Receiver opt-out tile (`receive_shadows: false`) placed right inside the StylizedBanded shadow at `(0.15, 0.004, -2.5)`!
    let mut no_recv_mesh3d = Mesh3d::single(no_recv_tile, stylized_ground_mat);
    no_recv_mesh3d.receive_shadows = false;
    world.spawn((Transform::from_xyz(0.15, 0.004, -2.5), no_recv_mesh3d));

    // Far Cascade-1 caster (`z = -17.0`, wide pillar `2.0 x 3.2 x 2.0`) -> casts shadow onto `x in [-2.6, -0.4], z = -17.0`
    let far_pillar = assets.insert(box_mesh(Vec3::new(1.4, 3.2, 2.2)));
    world.spawn((
        Transform::from_xyz(1.2, 1.6, -17.0),
        Mesh3d::single(far_pillar, stylized_caster_mat.clone()),
    ));

    // Upstream off-frustum shadow caster (`x = +5.6, y = 2.8, z = -5.8`) completely outside the 44° camera view frustum
    // at `z = -5.8` (frustum half-width at dist ~10 m is ~4.3 m, while caster AABB is `x in [5.1, 6.1]`)!
    // At 45° sun elevation from `+X`, height `[0.0, 5.6]` casts its shadow tip onto `x in [-0.1, +1.2], z = -5.8` inside view!
    let off_frustum_tower = assets.insert(box_mesh(Vec3::new(1.0, 5.6, 1.4)));
    world.spawn((
        Transform::from_xyz(5.6, 2.8, -5.8),
        Mesh3d::single(off_frustum_tower, stylized_caster_mat),
    ));

    let mut res = Resources::new();
    res.insert(vp);
    res.insert(assets);
    res.insert(sky);
    res.insert(LookSettings {
        quality: LookQuality::High,
        lighting: LightingSettings {
            enabled: true,
            exposure: 1.0,
            wrap: 0.0,
            sun_bands: 3,
            ..LightingSettings::default()
        },
        ..LookSettings::default()
    });
    res.insert(LightReference::new(&sun, sky));
    res.insert(LookSettings {
        quality: LookQuality::High,
        lighting: LightingSettings {
            enabled: true,
            exposure: 1.0,
            wrap: 0.0,
            sun_bands: 3,
            ..LightingSettings::default()
        },
        ..LookSettings::default()
    });
    res.insert(LightReference::new(&sun, sky));

    // Baseline: Shadows Off
    res.insert(DirectionalShadowSettings3d::disabled());
    let (_st_off, s3d_off, _sb_off, rgba_off, _) =
        render_external(&mut renderer, &world, &res, vp_size, true);
    assert_eq!(s3d_off.shadow_passes, 0);
    assert_eq!(s3d_off.shadow_caster_draws, 0);

    // 1-Cascade (`256x256`, `max_distance = 36.0`, `3x3` PCF)
    let one_cfg = DirectionalShadowSettings3d::one_cascade()
        .with_resolution(256)
        .with_max_distance(36.0);
    res.insert(one_cfg);
    let (_st_1c, s3d_1c, _sb_1c, rgba_1c, _) =
        render_external(&mut renderer, &world, &res, vp_size, true);
    assert_eq!(s3d_1c.shadow_passes, 1);
    assert!(s3d_1c.shadow_caster_draws >= 4);

    // 2-Cascade (`2x256 = 512x256`, `max_distance = 36.0`, `3x3` PCF)
    let two_cfg = DirectionalShadowSettings3d::two_cascades()
        .with_resolution(256)
        .with_max_distance(36.0);
    let plan_2c = compute_stabilized_directional_cascades(
        &cam,
        &cam_tf,
        vp_size.x as f32 / vp_size.y as f32,
        Vec3::new(
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
            0.0,
        ),
        &two_cfg.config,
    );
    assert!(
        plan_2c.cascades[0].split_far < 14.0,
        "Cascade 0 split {} must terminate well before far caster at z=-17 (view_z ~ 20.6 m)",
        plan_2c.cascades[0].split_far
    );
    res.insert(two_cfg);
    let (_st_2c, s3d_2c, _sb_2c, rgba_2c, _) =
        render_external(&mut renderer, &world, &res, vp_size, true);
    assert_eq!(s3d_2c.shadow_passes, 2);
    assert!(s3d_2c.shadow_caster_draws >= 6);

    // Probe world points across PBR & StylizedBanded & Far Cascade 1 & Off-Frustum Caster & Opt-Out Receiver!
    let p_pbr_umbra = world_to_pixel(Vec3::new(-0.20, 0.0, -1.2), &cam, &cam_tf, vp_size).unwrap();
    let p_pbr_lit = world_to_pixel(Vec3::new(-1.60, 0.0, -1.2), &cam, &cam_tf, vp_size).unwrap();
    let p_pbr_sphere_sun =
        world_to_pixel(Vec3::new(-2.38, 0.72, -1.2), &cam, &cam_tf, vp_size).unwrap();

    let p_sty_umbra = world_to_pixel(Vec3::new(-0.30, 0.0, -2.5), &cam, &cam_tf, vp_size).unwrap();
    let p_sty_no_recv =
        world_to_pixel(Vec3::new(0.15, 0.004, -2.5), &cam, &cam_tf, vp_size).unwrap();
    let p_sty_lit = world_to_pixel(Vec3::new(-1.55, 0.0, -2.5), &cam, &cam_tf, vp_size).unwrap();
    let p_sty_sphere_sun =
        world_to_pixel(Vec3::new(-2.38, 0.72, -2.5), &cam, &cam_tf, vp_size).unwrap();

    let p_off_frustum_umbra =
        world_to_pixel(Vec3::new(0.55, 0.0, -5.8), &cam, &cam_tf, vp_size).unwrap();
    let p_off_frustum_lit =
        world_to_pixel(Vec3::new(-1.20, 0.0, -5.8), &cam, &cam_tf, vp_size).unwrap();

    let p_far_umbra = world_to_pixel(Vec3::new(-1.20, 0.0, -17.0), &cam, &cam_tf, vp_size).unwrap();
    let p_far_lit = world_to_pixel(Vec3::new(-4.20, 0.0, -17.0), &cam, &cam_tf, vp_size).unwrap();

    for (label, rgba) in [("1-cascade", &rgba_1c), ("2-cascade", &rgba_2c)] {
        let pbr_u = luma_linear(pixel_at(rgba, vp_size.x, p_pbr_umbra.0, p_pbr_umbra.1));
        let pbr_l = luma_linear(pixel_at(rgba, vp_size.x, p_pbr_lit.0, p_pbr_lit.1));
        assert!(
            pbr_u < pbr_l * 0.45 && pbr_u > 0.02,
            "{label} PBR shadow umbra ({pbr_u:.4}) must drop < 45% of lit ground ({pbr_l:.4}) while preserving SkyLight (>0.02)"
        );

        let sty_u = luma_linear(pixel_at(rgba, vp_size.x, p_sty_umbra.0, p_sty_umbra.1));
        let sty_l = luma_linear(pixel_at(rgba, vp_size.x, p_sty_lit.0, p_sty_lit.1));
        assert!(
            sty_u < sty_l * 0.45 && sty_u > 0.02,
            "{label} StylizedBanded shadow umbra ({sty_u:.4}) must drop < 45% of lit ground ({sty_l:.4}) while preserving Sky(N)"
        );

        // `receive_shadows: false` tile sitting inside the StylizedBanded umbra stays fully sunlit!
        let no_recv_px = pixel_at(rgba, vp_size.x, p_sty_no_recv.0, p_sty_no_recv.1);
        let no_recv_off = pixel_at(&rgba_off, vp_size.x, p_sty_no_recv.0, p_sty_no_recv.1);
        assert!(
            max_channel_abs_diff(no_recv_px, no_recv_off) <= 2,
            "{label} receive_shadows=false tile drifted from shadows-off: got {no_recv_px:?} vs {no_recv_off:?}"
        );

        // Zero self-shadowing / acne on unoccluded ground and sun-facing curved spheres!
        for (pt_name, pt) in [
            ("pbr_lit_ground", p_pbr_lit),
            ("pbr_sun_sphere", p_pbr_sphere_sun),
            ("sty_lit_ground", p_sty_lit),
            ("sty_sun_sphere", p_sty_sphere_sun),
        ] {
            let on_px = pixel_at(rgba, vp_size.x, pt.0, pt.1);
            let off_px = pixel_at(&rgba_off, vp_size.x, pt.0, pt.1);
            assert!(
                max_channel_abs_diff(on_px, off_px) <= 2,
                "{label} self-shadow acne detected on {pt_name} at {pt:?}: on={on_px:?} vs off={off_px:?}"
            );
        }

        // Off-frustum upstream shadow caster (`x = +5.6`) casts shadow into view via pancaking + near-exempt culling!
        let off_u = luma_linear(pixel_at(
            rgba,
            vp_size.x,
            p_off_frustum_umbra.0,
            p_off_frustum_umbra.1,
        ));
        let off_l = luma_linear(pixel_at(
            rgba,
            vp_size.x,
            p_off_frustum_lit.0,
            p_off_frustum_lit.1,
        ));
        assert!(
            off_u < off_l * 0.45,
            "{label} off-frustum upstream caster must shadow visible ground: umbra={off_u:.4}, lit={off_l:.4}"
        );
    }

    // Far Cascade 1 (`z = -17.0`, view depth ~21.0 m > Cascade 0 split ~9.5 m) shadows distant caster!
    let far_u_2c = luma_linear(pixel_at(&rgba_2c, vp_size.x, p_far_umbra.0, p_far_umbra.1));
    let far_l_2c = luma_linear(pixel_at(&rgba_2c, vp_size.x, p_far_lit.0, p_far_lit.1));
    assert!(
        far_u_2c < far_l_2c * 0.50,
        "2-cascade far Cascade 1 must shadow distant caster at z=-17: umbra={far_u_2c:.4}, lit={far_l_2c:.4}"
    );

    // Near shadow edge sharpness (2-cascade Cascade 0 at 256² vs single wide 36 m 1-cascade at 256²)
    // AND `3×3` PCF smooth penumbra vs `pcf_3x3: false` 1-tap binary step!
    let two_hard_cfg = DirectionalShadowSettings3d::two_cascades()
        .with_resolution(256)
        .with_max_distance(36.0)
        .with_pcf_3x3(false);
    res.insert(two_hard_cfg);
    let (_st_hard, _s3d_hard, _sb_hard, rgba_hard, _) =
        render_external(&mut renderer, &world, &res, vp_size, true);

    // Scan horizontal row `y = p_sty_umbra.1` across the near shadow tip (`x_world ~ -0.40` -> `-1.30`)!
    let scan_y = p_sty_umbra.1;
    let x_left = p_sty_lit.0;
    let x_right = p_sty_umbra.0;
    assert!(x_left + 8 < x_right);

    let count_penumbra_and_max_step = |img: &[u8]| -> (usize, f32) {
        let lit = luma_linear(pixel_at(img, vp_size.x, x_left, scan_y));
        let umb = luma_linear(pixel_at(img, vp_size.x, x_right, scan_y));
        let span = (lit - umb).max(1e-4);
        let mut penumbra_px = 0usize;
        let mut max_adj_step = 0.0f32;
        let mut prev_t = 1.0f32;
        for x in x_left..=x_right {
            let l = luma_linear(pixel_at(img, vp_size.x, x, scan_y));
            let t = ((l - umb) / span).clamp(0.0, 1.0);
            if (0.12..=0.88).contains(&t) {
                penumbra_px += 1;
            }
            if x > x_left {
                max_adj_step = max_adj_step.max((t - prev_t).abs());
            }
            prev_t = t;
        }
        (penumbra_px, max_adj_step)
    };

    let (pen_hard, step_hard) = count_penumbra_and_max_step(&rgba_hard);
    let (pen_2c_pcf, step_2c_pcf) = count_penumbra_and_max_step(&rgba_2c);
    let (pen_1c_pcf, _step_1c_pcf) = count_penumbra_and_max_step(&rgba_1c);

    assert_eq!(
        pen_hard, 0,
        "1-tap hard shadow (pcf_3x3=false) must produce 0 intermediate penumbra pixels, got {pen_hard}"
    );
    assert!(
        step_hard > 0.90,
        "1-tap hard shadow must jump cleanly across 1 pixel (>0.90 normalized step), got {step_hard:.3}"
    );
    assert!(
        pen_2c_pcf >= 1 && step_2c_pcf < step_hard - 0.15,
        "3x3 PCF must soften the shadow edge into intermediate penumbra pixels: pen_2c={pen_2c_pcf}, step_2c={step_2c_pcf:.3} vs step_hard={step_hard:.3}"
    );
    assert!(
        pen_1c_pcf > pen_2c_pcf,
        "Near Cascade 0 (512² over ~9.5 m) must have a tighter shadow penumbra ({pen_2c_pcf} px) than wide 1-cascade (512² over 32 m, {pen_1c_pcf} px)"
    );

    // Secondary non-shadowed fill `DirectionalLight::with_shadows(false)` lifts umbra without adding shadow passes!
    world.spawn((DirectionalLight::from_angles(270.0, 55.0)
        .with_color(Vec3::new(0.65, 0.78, 1.0))
        .with_intensity(0.45)
        .with_shadows(false),));
    res.insert(two_cfg);
    let (_st_fill, s3d_fill, _sb_fill, rgba_fill, _) =
        render_external(&mut renderer, &world, &res, vp_size, true);
    assert_eq!(
        s3d_fill.shadow_passes, 2,
        "Secondary DirectionalLight with shadows=false must not trigger extra shadow passes"
    );
    let umbra_no_fill = luma_linear(pixel_at(&rgba_2c, vp_size.x, p_pbr_umbra.0, p_pbr_umbra.1));
    let umbra_with_fill = luma_linear(pixel_at(
        &rgba_fill,
        vp_size.x,
        p_pbr_umbra.0,
        p_pbr_umbra.1,
    ));
    assert!(
        umbra_with_fill > umbra_no_fill + 0.04,
        "Unshadowed fill directional light must illuminate primary sun umbra: {umbra_with_fill:.4} vs {umbra_no_fill:.4}"
    );
}

// ---------------------------------------------------------------------------
// 2. AlphaMode3d::Mask Cutout Window, Mirrored FrontFace::Cw .glb, & ShadowCaster3d Override Pins
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m4_alpha_mask_cutout_mirrored_cw_glb_and_shadow_caster_override_pins() {
    let gpu = gpu();
    let vp_size = UVec2::new(240, 150);
    let vp = viewport_for(vp_size, Color::from_rgba8(16, 20, 30, 255));
    let mut renderer = Renderer::new(gpu, None, &vp);

    // Sun from due South-Up (`+Z, +Y` at 45° elevation -> `compass azimuth = 180°`, `elevation = 45°`):
    // `xyh_to_yup(dir)` = `(0, +1/sqrt(2), +1/sqrt(2))`.
    // Therefore any vertical wall at `z = 0` with height `y in [0, H]` casts its shadow directly
    // North onto `y = 0, z in [-H, 0]` with `1:1` mapping `(x_ground = x_wall, z_ground = -y_wall)`!
    let sun = DirectionalLight::from_angles(180.0, 45.0)
        .with_color(Vec3::ONE)
        .with_intensity(1.40);
    let sky = SkyLight::new(Vec3::new(0.22, 0.30, 0.45), Vec3::new(0.14, 0.13, 0.12))
        .with_intensity(0.38);

    let mut assets = AssetServer::new("");

    // 32x32 cutout window texture: opaque border (`6 px` thick), transparent (`alpha = 0`) 20x20 center!
    let mut window_rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32u32 {
        for x in 0..32u32 {
            let is_border = !(7..25).contains(&x) || !(7..25).contains(&y);
            if is_border {
                window_rgba.extend_from_slice(&[216, 158, 82, 255]);
            } else {
                window_rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    let window_tex = assets.insert(ImageAsset {
        width: 32,
        height: 32,
        rgba8: window_rgba,
    });

    let floor_mesh = assets.insert(plane(Vec2::new(12.0, 10.0)));
    let floor_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(230, 228, 222, 255),
        shading_model: ShadingModel3d::StylizedBanded {
            bands: 3,
            wrap: 0.0,
            rim_strength: 0.0,
        },
        ..StandardMaterial3d::default()
    });

    // Thin box wall (`1.6 m wide x 1.6 m tall x 0.06 m thick`) centered at `(x = -2.2, y = 0.8, z = 0.0)`
    // with `AlphaMode3d::Mask { cutoff: 0.5 }` (`double_sided: false`, testing backface-culled mask shadow!).
    let cutout_wall_mesh = assets.insert(box_mesh(Vec3::new(1.6, 1.6, 0.06)));
    let cutout_wall_mat = assets.insert(StandardMaterial3d {
        base_color: Color::WHITE,
        base_color_texture: Some(window_tex),
        alpha_mode: AlphaMode3d::Mask(0.5),
        double_sided: false,
        shading_model: ShadingModel3d::Pbr,
        ..StandardMaterial3d::default()
    });

    // Multi-node `.glb` with single-sided (`double_sided: false`) monoliths:
    // - Node 0 (`SingleMirrorCw`): `scale = (-1, 1, 1)` at `x = 0.0, y = 0.75, z = 0.0` (`det < 0` -> `FrontFace::Cw` shadow pipeline)
    // - Node 1 (`DoubleMirrorCcw`, child of Node 0): `scale = (-1, 1, 1)` at local `x = -2.2` -> world `x = +2.2, y = 0.75, z = 0.0` (`det > 0` -> `FrontFace::Ccw`)
    let glb_box = box_mesh(Vec3::new(1.0, 1.5, 0.24));
    let glb_meshes = [GlbMeshEntry::pbr(
        &glb_box,
        Color::from_rgba8(96, 168, 224, 255),
        0.55,
        None,
    )];
    let glb_nodes = [
        GlbNodeEntry::trs(
            "SingleMirrorCw",
            Some(0),
            Transform {
                position: Vec3::new(0.0, 0.75, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(-1.0, 1.0, 1.0),
            },
            vec![1],
        ),
        GlbNodeEntry::trs(
            "DoubleMirrorCcw",
            Some(0),
            Transform {
                position: Vec3::new(-2.2, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(-1.0, 1.0, 1.0),
            },
            vec![],
        ),
    ];
    let glb_bytes = encode_multi_node_glb(&glb_meshes, &glb_nodes, &[0]);
    let glb_scene = load_glb_from_bytes(&glb_bytes, &mut assets).expect("decode M4 mirrored .glb");

    // Top-down / high-angle camera inspecting the `z in [-2.2, +0.2]` shadow field north of `z = 0`!
    let cam = Camera3d {
        projection: Projection3d::Perspective {
            fov_y_radians: 46.0f32.to_radians(),
            near: 0.2,
            far: 30.0,
        },
        resolution: RenderResolution3d::PixelArtSceneTarget,
        sky_mode: SkyMode3d::ProceduralAtmosphere,
        exposure: 1.0,
        active: true,
        order: 0,
    };
    let cam_tf = transform_looking_at(
        Vec3::new(0.0, 6.2, -3.4),
        Vec3::new(0.0, 0.0, -1.0),
        -Vec3::Z,
    );

    let mut world = World::new();
    world.spawn((cam.clone(), cam_tf));
    world.spawn((sun,));
    world.spawn((
        Transform::from_xyz(0.0, 0.0, -1.2),
        Mesh3d::single(floor_mesh, floor_mat),
    ));
    world.spawn((
        Transform::from_xyz(-2.2, 0.8, 0.0),
        Mesh3d::single(cutout_wall_mesh, cutout_wall_mat),
    ));
    let spawned_glb = spawn_gltf_scene(&mut world, &glb_scene, Transform::IDENTITY);
    assert_eq!(spawned_glb.mesh_entities.len(), 2);

    // Also test `AlphaMode3d::Blend` default (no shadow) vs `ShadowCaster3d(true)` opt-in, and
    // opaque `ShadowCaster3d(false)` suppression!
    let small_panel = assets.insert(box_mesh(Vec3::new(0.85, 1.2, 0.14)));
    let blend_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(120, 220, 180, 110),
        alpha_mode: AlphaMode3d::Blend,
        shading_model: ShadingModel3d::Pbr,
        ..StandardMaterial3d::default()
    });
    let opaque_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(220, 96, 110, 255),
        shading_model: ShadingModel3d::Pbr,
        ..StandardMaterial3d::default()
    });

    // Default Blend at `x = -1.0, z = -1.6` (casts north onto `z in [-2.8, -1.6]`)
    let blend_default_e = world.spawn((
        Transform::from_xyz(-1.0, 0.6, -1.6),
        Mesh3d::single(small_panel.clone(), blend_mat.clone()),
    ));
    // Opted-in Blend (`ShadowCaster3d(true)`) at `x = +0.2, z = -1.6`
    world.spawn((
        Transform::from_xyz(0.2, 0.6, -1.6),
        Mesh3d::single(small_panel.clone(), blend_mat),
        ShadowCaster3d(true),
    ));
    // Suppressed Opaque (`ShadowCaster3d(false)`) at `x = +1.4, z = -1.6`
    world.spawn((
        Transform::from_xyz(1.4, 0.6, -1.6),
        Mesh3d::single(small_panel, opaque_mat),
        ShadowCaster3d(false),
    ));

    let mut res = Resources::new();
    res.insert(vp);
    res.insert(assets);
    res.insert(sky);
    res.insert(LookSettings {
        quality: LookQuality::High,
        lighting: LightingSettings {
            enabled: true,
            exposure: 1.0,
            wrap: 0.0,
            sun_bands: 3,
            ..LightingSettings::default()
        },
        ..LookSettings::default()
    });
    res.insert(LightReference::new(&sun, sky));
    res.insert(LookSettings {
        quality: LookQuality::High,
        lighting: LightingSettings {
            enabled: true,
            exposure: 1.0,
            wrap: 0.0,
            sun_bands: 3,
            ..LightingSettings::default()
        },
        ..LookSettings::default()
    });
    res.insert(LightReference::new(&sun, sky));
    res.insert(
        DirectionalShadowSettings3d::one_cascade()
            .with_resolution(1024)
            .with_max_distance(16.0),
    );

    let (_st, s3d, _sb, rgba, _) = render_external(&mut renderer, &world, &res, vp_size, true);
    assert_eq!(s3d.shadow_passes, 1);

    let lit_ref_pt = world_to_pixel(Vec3::new(-3.6, 0.0, -0.8), &cam, &cam_tf, vp_size).unwrap();
    let lit_luma = luma_linear(pixel_at(&rgba, vp_size.x, lit_ref_pt.0, lit_ref_pt.1));

    // (a) `AlphaMode3d::Mask` cutout wall centered at `x = -2.2, y in [0, 1.6], z = 0` casts shadow onto
    //     `x in [-3.0, -1.4], z in [-1.6, 0.0]`. Outer border (`z = -1.48` top frame, `z = -0.14` bottom frame)
    //     is shadowed, while transparent center window (`x = -2.2, z = -0.80`) is bright sunlit!
    let p_mask_top_frame =
        world_to_pixel(Vec3::new(-2.2, 0.0, -1.46), &cam, &cam_tf, vp_size).unwrap();
    let p_mask_hole_center =
        world_to_pixel(Vec3::new(-2.2, 0.0, -0.80), &cam, &cam_tf, vp_size).unwrap();
    let l_mask_frame = luma_linear(pixel_at(
        &rgba,
        vp_size.x,
        p_mask_top_frame.0,
        p_mask_top_frame.1,
    ));
    let l_mask_hole = luma_linear(pixel_at(
        &rgba,
        vp_size.x,
        p_mask_hole_center.0,
        p_mask_hole_center.1,
    ));
    assert!(
        l_mask_frame < lit_luma * 0.45,
        "AlphaMode3d::Mask opaque frame border must cast dark shadow: frame={l_mask_frame:.4} vs lit={lit_luma:.4}"
    );
    assert!(
        l_mask_hole > lit_luma * 0.90,
        "AlphaMode3d::Mask transparent window must punch a sunlit hole inside the shadow: hole={l_mask_hole:.4} vs lit={lit_luma:.4}"
    );

    // (b) Single-mirror (`FrontFace::Cw`, `x = 0.0`) and double-mirror (`FrontFace::Ccw`, `x = +2.2`) `.glb` shadows!
    let p_cw_shadow = world_to_pixel(Vec3::new(0.0, 0.0, -0.85), &cam, &cam_tf, vp_size).unwrap();
    let p_ccw_shadow = world_to_pixel(Vec3::new(2.2, 0.0, -0.85), &cam, &cam_tf, vp_size).unwrap();
    let px_cw = pixel_at(&rgba, vp_size.x, p_cw_shadow.0, p_cw_shadow.1);
    let px_ccw = pixel_at(&rgba, vp_size.x, p_ccw_shadow.0, p_ccw_shadow.1);
    assert!(
        luma_linear(px_cw) < lit_luma * 0.45,
        "Single-mirror FrontFace::Cw .glb node failed to cast shadow: luma={:.4} vs lit={lit_luma:.4}",
        luma_linear(px_cw)
    );
    assert!(
        luma_linear(px_ccw) < lit_luma * 0.45,
        "Double-mirror FrontFace::Ccw .glb node failed to cast shadow: luma={:.4} vs lit={lit_luma:.4}",
        luma_linear(px_ccw)
    );
    assert!(
        max_channel_abs_diff(px_cw, px_ccw) <= 3,
        "Single-mirror Cw and double-mirror Ccw shadow umbras must match symmetrically: cw={px_cw:?} vs ccw={px_ccw:?}"
    );

    // (c) `AlphaMode3d::Blend` default vs `ShadowCaster3d(true)` vs opaque `ShadowCaster3d(false)`
    //     (sampled at `z = -2.35`, north of the panels at `z = -1.6` so the camera at `(0, 6.2, -3.4)`
    //     has a completely unobstructed line of sight to the ground behind all three panels):
    let p_blend_def = world_to_pixel(Vec3::new(-1.0, 0.0, -2.35), &cam, &cam_tf, vp_size).unwrap();
    let p_blend_opt = world_to_pixel(Vec3::new(0.2, 0.0, -2.35), &cam, &cam_tf, vp_size).unwrap();
    let p_opaque_off = world_to_pixel(Vec3::new(1.4, 0.0, -2.35), &cam, &cam_tf, vp_size).unwrap();
    let _ = blend_default_e;

    let l_blend_def = luma_linear(pixel_at(&rgba, vp_size.x, p_blend_def.0, p_blend_def.1));
    let l_blend_opt = luma_linear(pixel_at(&rgba, vp_size.x, p_blend_opt.0, p_blend_opt.1));
    let l_opaque_off = luma_linear(pixel_at(&rgba, vp_size.x, p_opaque_off.0, p_opaque_off.1));

    assert!(
        l_blend_def > lit_luma * 0.90,
        "Default AlphaMode3d::Blend must not cast opaque shadow depth: got {l_blend_def:.4} vs lit={lit_luma:.4}"
    );
    assert!(
        l_blend_opt < lit_luma * 0.45,
        "AlphaMode3d::Blend with ShadowCaster3d(true) must cast shadow: got {l_blend_opt:.4} vs lit={lit_luma:.4}"
    );
    assert!(
        l_opaque_off > lit_luma * 0.90,
        "Opaque Mesh3d with ShadowCaster3d(false) must suppress shadow casting: got {l_opaque_off:.4} vs lit={lit_luma:.4}"
    );
}

// ---------------------------------------------------------------------------
// 3. Zero-Swimming Camera-Motion Stability Pin (Sub-Texel, Multi-Texel & Rotation Sweep)
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m4_zero_swimming_camera_motion_stability_pin() {
    let gpu = gpu();
    let vp_size = UVec2::new(320, 180);
    let vp = viewport_for(vp_size, Color::from_rgba8(12, 16, 24, 255));
    let mut renderer = Renderer::new(gpu, None, &vp);

    // Sun from due East (`compass azimuth = 90°`, `elevation = 45°`):
    // `L_yup = (+1/sqrt(2), +1/sqrt(2), 0)`.
    // Monolith box (`width = 1.0` -> `x in [0.5, 1.5]`, `height = 1.6` -> `y in [0.0, 1.6]`,
    // `depth = 2.4` -> `z in [-1.2, +1.2]`) has its top-west edge at `(x = +0.5, y = 1.6)`.
    // At 45° elevation from `+X`, that top-west edge projects its exact geometric shadow tip onto
    // the `y = 0` ground plane at **`x_edge = 0.5 - 1.6 = -1.10 m`** (`z in [-1.2, +1.2]`)!
    //   - `x < -1.10 m` is sunlit;
    //   - `x in (-1.10 m, +0.50 m)` is in shadow umbra!
    let sun = DirectionalLight::from_angles(90.0, 45.0)
        .with_color(Vec3::ONE)
        .with_intensity(1.30);
    let sky = SkyLight::new(Vec3::new(0.24, 0.32, 0.48), Vec3::new(0.14, 0.14, 0.14))
        .with_intensity(0.40);

    let mut assets = AssetServer::new("");
    // Purely view-direction-independent ground receiver (`StylizedBanded { rim_strength: 0.0 }`)
    // so any pixel change at a fixed world ground coordinate across camera motion can ONLY come
    // from shadow visibility `v_k`!
    let ground_h = assets.insert(plane(Vec2::new(14.0, 14.0)));
    let ground_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(232, 232, 228, 255),
        shading_model: ShadingModel3d::StylizedBanded {
            bands: 3,
            wrap: 0.0,
            rim_strength: 0.0,
        },
        ..StandardMaterial3d::default()
    });
    let monolith_h = assets.insert(box_mesh(Vec3::new(1.0, 1.6, 2.4)));
    let monolith_mat = assets.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(180, 96, 76, 255),
        shading_model: ShadingModel3d::Pbr,
        ..StandardMaterial3d::default()
    });

    let cam = Camera3d {
        projection: Projection3d::Perspective {
            fov_y_radians: 40.0f32.to_radians(),
            near: 0.2,
            far: 40.0,
        },
        resolution: RenderResolution3d::PixelArtSceneTarget,
        sky_mode: SkyMode3d::ProceduralAtmosphere,
        exposure: 1.0,
        active: true,
        order: 0,
    };
    let base_orbit = OrbitFlyCameraController {
        target: Vec3::new(-1.10, 0.0, 0.0),
        distance: 3.2,
        yaw_rad: 0.0,
        pitch_rad: -0.68,
    };

    // Measure Cascade 0 `world_texel_size` at `cascade_resolution = 256`, `max_distance = 18.0` (2 cascades):
    // `split_1 ~ 4.9 m`, `r_quant ~ 2.75 m`, `world_texel_size ~ 0.022 m` (`2.2 cm`), while 1 screen pixel
    // on the ground at `320x180` (`distance = 4.4 m`, `fov = 40°`) is `~1.0 cm` (< 0.5 shadow texel!).
    let shadow_cfg = DirectionalShadowSettings3d {
        enabled: true,
        config: DirectionalShadowConfig3d {
            cascades: ShadowCascadeCount3d::Two,
            cascade_resolution: 256,
            max_distance: 18.0,
            ..DirectionalShadowConfig3d::default()
        },
    };
    let ref_plan = compute_stabilized_directional_cascades(
        &cam,
        &base_orbit.to_transform(),
        vp_size.x as f32 / vp_size.y as f32,
        Vec3::new(
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
            0.0,
        ),
        &shadow_cfg.config,
    );
    let texel_m = ref_plan.cascades[0].world_texel_size;
    // Along ground `x`, `x_axis` or `y_axis` projection of `(dx, 0, 0)` onto the 45°-tilted light plane
    // has foreshortening `cos(45°) = 1/sqrt(2)`, so `1` shadow texel in light space spans `sqrt(2) * texel_m`
    // along ground `X`!
    let ground_x_per_shadow_texel = texel_m * std::f32::consts::SQRT_2;

    let mut world = World::new();
    let cam_entity = world.spawn((cam.clone(), base_orbit.to_transform()));
    world.spawn((sun,));
    world.spawn((Transform::IDENTITY, Mesh3d::single(ground_h, ground_mat)));
    world.spawn((
        Transform::from_xyz(1.0, 0.8, 0.0),
        Mesh3d::single(monolith_h, monolith_mat),
    ));

    let mut res = Resources::new();
    res.insert(vp);
    res.insert(assets);
    res.insert(sky);
    res.insert(LookSettings {
        quality: LookQuality::High,
        lighting: LightingSettings {
            enabled: true,
            exposure: 1.0,
            wrap: 0.0,
            sun_bands: 3,
            ..LightingSettings::default()
        },
        ..LookSettings::default()
    });
    res.insert(LightReference::new(&sun, sky));

    // 20 camera poses: 1 baseline + 7 sub-texel translations + 6 multi-texel grid-step translations + 6 yaw/pitch rotations!
    let mut poses: Vec<Transform> = Vec::with_capacity(20);
    poses.push(base_orbit.to_transform());
    for &(fx, fy, fz) in &[
        (0.07f32, -0.04, 0.11),
        (0.23, 0.06, -0.19),
        (0.41, -0.09, 0.37),
        (0.59, 0.12, -0.43),
        (0.73, -0.05, 0.67),
        (0.89, 0.08, -0.83),
        (-0.33, 0.07, 0.51),
        (1.37, -0.22, 1.15),
        (-1.85, 0.31, -1.42),
        (2.73, 0.18, -2.11),
        (-3.41, -0.27, 2.64),
        (4.19, 0.44, 3.28),
        (-4.86, -0.35, -3.77),
    ] {
        let mut tf = base_orbit.to_transform();
        tf.position += Vec3::new(fx, fy, fz) * texel_m;
        poses.push(tf);
    }
    for &(dyaw, dpitch) in &[
        (-0.10f32, 0.0),
        (0.09, 0.0),
        (-0.06, -0.05),
        (0.07, 0.05),
        (-0.11, 0.04),
        (0.11, -0.04),
    ] {
        let mut orb = base_orbit;
        orb.yaw_rad += dyaw;
        orb.pitch_rad += dpitch;
        poses.push(orb.to_transform());
    }
    assert_eq!(poses.len(), 20);

    // Fixed world-space ground points (`z = 0`, `y = 0`) relative to geometric shadow edge `x_edge = -1.10`:
    // - Under `pcf_3x3 = false` (1-tap texel-snapped comparison, kernel half-width 0.5 texel), test tight
    //   `±1.6` shadow-texel near-edge points!
    // - Under `pcf_3x3 = true` (9-tap 3x3 hardware-bilinear PCF, kernel half-width 1.5 texels + 0.25 normal
    //   bias + 0.5 screen pixel), test `±2.8` shadow-texel near-edge points just outside the PCF penumbra!
    let x_edge = -1.10f32;
    let p_lit_far = Vec3::new(x_edge - 5.5 * ground_x_per_shadow_texel, 0.0, 0.0);
    let p_umbra_deep = Vec3::new(x_edge + 6.5 * ground_x_per_shadow_texel, 0.0, 0.0);

    for pcf_3x3 in [false, true] {
        let edge_offset_texels = if pcf_3x3 { 2.8 } else { 1.6 };
        let p_lit_near_edge = Vec3::new(
            x_edge - edge_offset_texels * ground_x_per_shadow_texel,
            0.0,
            0.0,
        );
        let p_umbra_near_edge = Vec3::new(
            x_edge + edge_offset_texels * ground_x_per_shadow_texel,
            0.0,
            0.0,
        );
        let mut cfg = shadow_cfg;
        cfg.config.pcf_3x3 = pcf_3x3;
        res.insert(cfg);

        let mut ref_pixels: Option<[[u8; 4]; 4]> = None;
        for (pose_idx, &pose_tf) in poses.iter().enumerate() {
            {
                let mut tr = world.get::<&mut Transform>(cam_entity).unwrap();
                *tr = pose_tf;
            }
            let (_st, s3d, _sb, rgba, _) =
                render_external(&mut renderer, &world, &res, vp_size, true);
            assert_eq!(s3d.shadow_passes, 2);

            let coords = [
                world_to_pixel(p_lit_far, &cam, &pose_tf, vp_size).expect("p_lit_far in view"),
                world_to_pixel(p_lit_near_edge, &cam, &pose_tf, vp_size)
                    .expect("p_lit_near_edge in view"),
                world_to_pixel(p_umbra_near_edge, &cam, &pose_tf, vp_size)
                    .expect("p_umbra_near_edge in view"),
                world_to_pixel(p_umbra_deep, &cam, &pose_tf, vp_size)
                    .expect("p_umbra_deep in view"),
            ];
            let observed = [
                pixel_at(&rgba, vp_size.x, coords[0].0, coords[0].1),
                pixel_at(&rgba, vp_size.x, coords[1].0, coords[1].1),
                pixel_at(&rgba, vp_size.x, coords[2].0, coords[2].1),
                pixel_at(&rgba, vp_size.x, coords[3].0, coords[3].1),
            ];

            assert!(
                luma_linear(observed[2]) < luma_linear(observed[1]) * 0.45,
                "pcf={pcf_3x3} pose={pose_idx}: near-edge umbra ({:.4}) must stay dark vs near-edge lit ({:.4})",
                luma_linear(observed[2]),
                luma_linear(observed[1])
            );

            if let Some(base) = ref_pixels {
                for (pi, name) in [
                    "p_lit_far",
                    "p_lit_near_edge",
                    "p_umbra_near_edge",
                    "p_umbra_deep",
                ]
                .into_iter()
                .enumerate()
                {
                    let diff = max_channel_abs_diff(base[pi], observed[pi]);
                    assert!(
                        diff <= 2,
                        "Shadow swimming detected on {name} (pcf_3x3={pcf_3x3}, pose={pose_idx}): base={:?} vs got={:?} (diff={diff})",
                        base[pi],
                        observed[pi]
                    );
                }
            } else {
                ref_pixels = Some(observed);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Disabled vs Absent Equivalence, Two-Frame 5-Digest 2D Round-Trip & M4 3-Panel Proof Strip
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m4_disabled_equivalence_2d_off_pin_round_trip_and_visual_proof_strip() {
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

        let out_size = UVec2::new(128, 72);
        let out_tex = renderer
            .gpu()
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gpu_3d_m4_2d_pin_out"),
                size: wgpu::Extent3d {
                    width: out_size.x,
                    height: out_size.y,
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
            size: out_size,
            format: wgpu::TextureFormat::Rgba8Unorm,
        });
        let stats = renderer.render_frame(&rw, &res_2d, &target);
        assert!(stats.rendered);
        assert_eq!(stats.sprites.drawn, 4);
        assert_eq!(renderer.mesh3d_stats(), RenderStats3d::default());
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
                    label: Some("gpu_3d_m4_frac_d2_out"),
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
        assert_eq!(renderer.mesh3d_stats(), RenderStats3d::default());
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

    // Pre-3D pure-2D baseline (canonical d=1 & fractional-camera d=2):
    let (pre_scene, pre_out) = run_2d_pass(&mut renderer);
    let (pre_d2_scene, pre_d2_int, pre_d2_filt) = run_2d_frac_d2_pass(&mut renderer);

    // Build the rich M4 showcase courtyard scene (`320x180` per panel -> `1928x360` 3-panel strip):
    // - Checker stone courtyard floor (`64x64` mipmapped PNG)
    // - Left PBR colonnade (`uv_sphere` + tall column + torus ring)
    // - Right StylizedBanded colonnade (`ADR-0007` 3-band wrapped toon shading + cast shadows)
    // - Central multi-node `.glb` pedestal + boom arm + single-mirror (`Cw`) & double-mirror (`Ccw`) banners
    // - Foreground `AlphaMode3d::Mask` latticed 4-window arch casting crisp sunlit window panes onto the stone
    // - Far Cascade-1 twin obelisks (`z = -12.5`) proving far-cascade shadow reach!
    let panel_logical = UVec2::new(320, 180);
    let vp_3d = viewport_for(panel_logical, Color::from_rgba8(18, 24, 38, 255));

    let mut assets_3d = AssetServer::new("");
    let mut checker_64 = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let major = ((x / 4) + (y / 4)).is_multiple_of(2);
            let fine = ((x + y) & 1) == 0;
            let c = match (major, fine) {
                (true, true) => [216, 208, 192, 255],
                (true, false) => [200, 192, 176, 255],
                (false, true) => [156, 162, 172, 255],
                (false, false) => [140, 146, 158, 255],
            };
            checker_64.extend_from_slice(&c);
        }
    }
    let floor_png = encode_rgba8_png(64, 64, &checker_64);

    let mut banner_16 = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u32 {
        for x in 0..16u32 {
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

    // 32x32 2x2-pane lattice cutout arch texture (`AlphaMode3d::Mask`)
    let mut lattice_rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32u32 {
        for x in 0..32u32 {
            let bar = !(4..28).contains(&x)
                || (14..18).contains(&x)
                || !(4..28).contains(&y)
                || (14..18).contains(&y);
            if bar {
                lattice_rgba.extend_from_slice(&[228, 174, 96, 255]);
            } else {
                lattice_rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    let lattice_tex = assets_3d.insert(ImageAsset {
        width: 32,
        height: 32,
        rgba8: lattice_rgba,
    });

    let floor_m = plane(Vec2::new(16.0, 24.0));
    let pedestal_m = cylinder(0.42, 0.60, 20);
    let arm_m = box_mesh(Vec3::new(2.1, 0.18, 0.22));
    let orb_m = uv_sphere(0.40, 24, 16);
    let ring_m = torus(0.56, 0.12, 24, 12);
    let banner_m = box_mesh(Vec3::new(0.75, 1.15, 0.14));

    let glb_meshes = [
        GlbMeshEntry::pbr(&floor_m, Color::WHITE, 0.80, Some(&floor_png)),
        GlbMeshEntry::pbr(
            &pedestal_m,
            Color::from_rgba8(214, 202, 184, 255),
            0.52,
            None,
        ),
        GlbMeshEntry::pbr(&arm_m, Color::from_rgba8(232, 162, 86, 255), 0.34, None),
        GlbMeshEntry::pbr(&orb_m, Color::from_rgba8(88, 204, 170, 255), 0.28, None),
        GlbMeshEntry::pbr(&ring_m, Color::from_rgba8(238, 196, 98, 255), 0.30, None),
        GlbMeshEntry::pbr(&banner_m, Color::WHITE, 0.45, Some(&banner_png)),
    ];
    let glb_nodes = [
        GlbNodeEntry::trs(
            "CourtyardFloor",
            Some(0),
            Transform::from_xyz(0.0, 0.0, -4.5),
            vec![],
        ),
        GlbNodeEntry::trs(
            "Pedestal",
            Some(1),
            Transform::from_xyz(0.0, 0.30, -0.4),
            vec![2],
        ),
        GlbNodeEntry::trs(
            "BoomArm",
            Some(2),
            Transform {
                position: Vec3::new(0.0, 0.56, 0.0),
                rotation: Quat::from_rotation_y(0.28),
                scale: Vec3::ONE,
            },
            vec![3, 4],
        ),
        GlbNodeEntry::trs(
            "JadeOrb",
            Some(3),
            Transform::from_xyz(1.05, 0.34, 0.0),
            vec![],
        ),
        GlbNodeEntry::trs(
            "GoldRing",
            Some(4),
            Transform {
                position: Vec3::new(-1.05, 0.38, 0.0),
                rotation: Quat::from_rotation_x(1.10),
                scale: Vec3::ONE,
            },
            vec![],
        ),
        GlbNodeEntry::trs(
            "SingleMirrorBannerCw",
            Some(5),
            Transform {
                position: Vec3::new(-2.15, 0.72, -1.8),
                rotation: Quat::from_rotation_y(0.20),
                scale: Vec3::new(-1.0, 1.0, 1.0),
            },
            vec![6],
        ),
        GlbNodeEntry::trs(
            "DoubleMirrorBannerCcw",
            Some(5),
            Transform {
                position: Vec3::new(-4.30, 0.0, 0.0),
                rotation: Quat::from_rotation_y(-0.40),
                scale: Vec3::new(-1.0, 1.0, 1.0),
            },
            vec![],
        ),
    ];
    let glb_bytes = encode_multi_node_glb(&glb_meshes, &glb_nodes, &[0, 1, 5]);
    let glb_scene =
        load_glb_from_bytes(&glb_bytes, &mut assets_3d).expect("decode M4 showcase .glb");

    let col_mesh = assets_3d.insert(cylinder(0.30, 1.85, 20));
    let sph_mesh = assets_3d.insert(uv_sphere(0.46, 24, 16));
    let lattice_mesh = assets_3d.insert(box_mesh(Vec3::new(1.30, 1.30, 0.08)));
    let obelisk_mesh = assets_3d.insert(box_mesh(Vec3::new(0.85, 3.10, 0.85)));

    let pbr_col_mat = assets_3d.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(224, 112, 90, 255),
        metallic: 0.10,
        roughness: 0.38,
        shading_model: ShadingModel3d::Pbr,
        ..StandardMaterial3d::default()
    });
    let sty_col_mat = assets_3d.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(92, 184, 232, 255),
        shading_model: ShadingModel3d::StylizedBanded {
            bands: 3,
            wrap: 0.16,
            rim_strength: 0.14,
        },
        ..StandardMaterial3d::default()
    });
    let lattice_mat = assets_3d.insert(StandardMaterial3d {
        base_color: Color::WHITE,
        base_color_texture: Some(lattice_tex),
        alpha_mode: AlphaMode3d::Mask(0.5),
        double_sided: true,
        shading_model: ShadingModel3d::Pbr,
        ..StandardMaterial3d::default()
    });
    let obelisk_mat = assets_3d.insert(StandardMaterial3d {
        base_color: Color::from_rgba8(216, 188, 128, 255),
        shading_model: ShadingModel3d::StylizedBanded {
            bands: 3,
            wrap: 0.12,
            rim_strength: 0.10,
        },
        ..StandardMaterial3d::default()
    });

    let mut world_3d = World::new();
    let orbit = OrbitFlyCameraController {
        target: Vec3::new(0.0, 0.55, -1.35),
        distance: 6.1,
        yaw_rad: -0.06,
        pitch_rad: -0.42,
    };
    world_3d.spawn((
        Camera3d {
            projection: Projection3d::Perspective {
                fov_y_radians: 43.0f32.to_radians(),
                near: 0.15,
                far: 55.0,
            },
            resolution: RenderResolution3d::PixelArtSceneTarget,
            sky_mode: SkyMode3d::ProceduralAtmosphere,
            exposure: 1.06,
            active: true,
            order: 0,
        },
        orbit.to_transform(),
    ));
    let showcase_sun = DirectionalLight::from_angles(34.0, 40.0)
        .with_color(Vec3::new(1.0, 0.94, 0.84))
        .with_intensity(1.28);
    let showcase_sky = SkyLight::new(Vec3::new(0.24, 0.38, 0.64), Vec3::new(0.15, 0.14, 0.13))
        .with_intensity(0.46);
    world_3d.spawn((showcase_sun,));
    spawn_gltf_scene(&mut world_3d, &glb_scene, Transform::IDENTITY);

    // Left PBR column + floating sphere
    world_3d.spawn((
        Transform::from_xyz(-1.45, 0.925, 0.35),
        Mesh3d::single(col_mesh.clone(), pbr_col_mat.clone()),
    ));
    world_3d.spawn((
        Transform::from_xyz(-0.55, 0.46, 0.85),
        Mesh3d::single(sph_mesh.clone(), pbr_col_mat),
    ));
    // Right StylizedBanded column + floating sphere + Masked Lattice Screen
    world_3d.spawn((
        Transform::from_xyz(1.55, 0.925, 0.35),
        Mesh3d::single(col_mesh, sty_col_mat.clone()),
    ));
    world_3d.spawn((
        Transform::from_xyz(0.55, 0.46, 0.85),
        Mesh3d::single(sph_mesh, sty_col_mat),
    ));
    world_3d.spawn((
        Transform {
            position: Vec3::new(2.25, 0.72, -0.55),
            rotation: Quat::from_rotation_y(-0.35),
            scale: Vec3::ONE,
        },
        Mesh3d::single(lattice_mesh, lattice_mat),
    ));
    // Far Cascade-1 twin obelisks (`z = -10.5`)
    world_3d.spawn((
        Transform::from_xyz(-1.8, 1.55, -10.2),
        Mesh3d::single(obelisk_mesh.clone(), obelisk_mat.clone()),
    ));
    world_3d.spawn((
        Transform::from_xyz(2.1, 1.55, -10.2),
        Mesh3d::single(obelisk_mesh, obelisk_mat),
    ));

    let mut res_3d = Resources::new();
    res_3d.insert(vp_3d);
    res_3d.insert(assets_3d);
    res_3d.insert(showcase_sky);
    res_3d.insert(LookSettings {
        quality: LookQuality::High,
        lighting: LightingSettings {
            enabled: true,
            exposure: 1.0,
            wrap: 0.14,
            sun_bands: 3,
            ..LightingSettings::default()
        },
        ..LookSettings::default()
    });
    res_3d.insert(LightReference::new(&showcase_sun, showcase_sky));

    // (a) Absent `DirectionalShadowSettings3d` baseline:
    let (_st_abs, s3d_abs, sb_absent, out_absent, has_3d_abs) =
        render_external(&mut renderer, &world_3d, &res_3d, panel_logical, true);
    assert!(has_3d_abs);
    assert_eq!(s3d_abs.shadow_passes, 0);
    assert_eq!(s3d_abs.shadow_caster_draws, 0);

    // Render Panel 2 (`1 Square Cascade, 3x3 PCF`, `512²` over `32 m`) & Panel 3 (`2 Texel-Snapped Cascades, 3x3 PCF`, `1024²` over `32 m`)
    // BEFORE testing `disabled()`, so the `2048x1024` shadow atlas is populated with real caster depths!
    res_3d.insert(
        DirectionalShadowSettings3d::one_cascade()
            .with_resolution(512)
            .with_max_distance(32.0),
    );
    let (_st_p2, s3d_p2, _sb_p2, panel_1c, _) =
        render_external(&mut renderer, &world_3d, &res_3d, panel_logical, true);
    assert_eq!(s3d_p2.shadow_passes, 1);
    assert!(s3d_p2.shadow_caster_draws >= 8);

    res_3d.insert(
        DirectionalShadowSettings3d::two_cascades()
            .with_resolution(1024)
            .with_max_distance(32.0),
    );
    let (_st_p3, s3d_p3, _sb_p3, panel_2c, _) =
        render_external(&mut renderer, &world_3d, &res_3d, panel_logical, true);
    assert_eq!(s3d_p3.shadow_passes, 2);
    assert!(s3d_p3.shadow_caster_draws >= 12);

    // (b) Now switch to `DirectionalShadowSettings3d::disabled()` (Panel 1: `Shadows Off`) and
    //     prove 100% byte-for-byte identity against absent `DirectionalShadowSettings3d`!
    res_3d.insert(DirectionalShadowSettings3d::disabled());
    let (_st_dis, s3d_dis, sb_disabled, panel_off, _) =
        render_external(&mut renderer, &world_3d, &res_3d, panel_logical, true);
    assert_eq!(s3d_dis.shadow_passes, 0);
    assert_eq!(s3d_dis.shadow_caster_draws, 0);
    assert_eq!(
        sb_absent, sb_disabled,
        "DirectionalShadowSettings3d::disabled() SceneTarget must match absent resource byte-for-byte"
    );
    assert_eq!(
        out_absent, panel_off,
        "DirectionalShadowSettings3d::disabled() output must match absent resource byte-for-byte"
    );

    assert_ne!(
        panel_off, panel_1c,
        "Shadows Off vs 1-Cascade panels must differ"
    );
    assert_ne!(
        panel_1c, panel_2c,
        "1-Cascade vs 2-Cascade panels must differ"
    );
    assert_ne!(
        panel_off, panel_2c,
        "Shadows Off vs 2-Cascade panels must differ"
    );

    if let Ok(strip_path) = std::env::var("M4_PROOF_PNG")
        && !strip_path.trim().is_empty()
    {
        // Stitch 3 panels (`320x180` each, integer-upscaled 2x -> `640x360` each with `4 px` divider)
        // into a crisp `1928x360` M4 comparison strip PNG:
        //   Panel 1 (Left):   Shadows Off (`v_k = 1.0`)
        //   Panel 2 (Center): 1 Stabilized Square Cascade (`512²` over `32 m`, `3x3` PCF)
        //   Panel 3 (Right):  2 Stabilized Texel-Snapped Cascades (`2x1024²` over `32 m`, `3x3` PCF)
        let panels = [&panel_off, &panel_1c, &panel_2c];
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
        std::fs::write(&strip_path, png_bytes).expect("write M4_PROOF_PNG");
        println!("[gpu_3d_m4] wrote M4 3-panel cascaded shadow proof strip to {strip_path}");
    }

    // (c) Round-trip back to BOTH pure-2D frames (canonical d=1 & fractional-camera d=2) on the
    //     SAME `Renderer` and assert exact byte-identity before vs after M4 3D shadow passes!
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
            "gpu_3d_m4 post-3D Frame 1 (canonical_d1) SceneTarget SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        assert_eq!(
            out_sha, EXPECTED_2D_OUTPUT_SHA256,
            "gpu_3d_m4 post-3D Frame 1 (canonical_d1) 128x72 composite SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        assert_eq!(
            d2_scene_sha, EXPECTED_2D_FRAC_D2_SCENE_SHA256,
            "gpu_3d_m4 post-3D Frame 2 (frac_d2) SceneTarget SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        assert_eq!(
            d2_out_sha, EXPECTED_2D_FRAC_D2_OUTPUT_SHA256,
            "gpu_3d_m4 post-3D Frame 2 (frac_d2) 256x144 shift=(1,2) output SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        assert_eq!(
            d2_filt_sha, EXPECTED_2D_FRAC_D2_FILT_OUTPUT_SHA256,
            "gpu_3d_m4 post-3D Frame 2 (frac_d2) 192x108 sharp-bilinear sub_texel_frac output SHA-256 mismatch on pinned driver backend={:?}",
            adapter_info.backend
        );
        println!(
            "[gpu_3d_m4] STRICT SHA-256 verified on pinned driver: frame=canonical_d1 backend={:?} name={:?} scene_sha256={scene_sha} output_sha256={out_sha}",
            adapter_info.backend, adapter_info.name
        );
        println!(
            "[gpu_3d_m4] STRICT SHA-256 verified on pinned driver: frame=frac_d2 backend={:?} name={:?} scene_sha256={d2_scene_sha} output_sha256={d2_out_sha} filt_output_sha256={d2_filt_sha}",
            adapter_info.backend, adapter_info.name
        );
    } else {
        println!(
            "{}",
            format_unpinned_2d_sha256_skip_banner(
                "gpu_3d_m4",
                &adapter_info,
                true,
                &scene_sha,
                &out_sha,
                "frame=canonical_d1 conformant invariants + M4->2D round-trip byte-identity verified",
            )
        );
        println!(
            "{}",
            format_unpinned_2d_frac_d2_sha256_skip_banner(
                "gpu_3d_m4",
                &adapter_info,
                true,
                (&d2_scene_sha, &d2_out_sha, &d2_filt_sha),
                "frame=frac_d2 conformant shift/sub_texel_frac invariants + M4->2D round-trip byte-identity verified",
            )
        );
    }
}
