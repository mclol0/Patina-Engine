//! Phase 2 3D Milestone `M5` GPU verification suite (`ADR-0010` §3.3, §4.1.2, §5.1, §6):
//!
//! 1. Shared local light extraction (`PointLight2d + Option<&LightHeight>` across `Screen`,
//!    `Ground`, default `16 px`, `PixelsPerMeter`, and `yup_meters_to_ground_light`, plus
//!    `SpotLight + Option<&LightHeight>` inner/penumbra/outer cone cutoffs) and `g * light_band`
//!    parity across `ShadingModel3d::Pbr` and `ShadingModel3d::StylizedBanded` (`g = 0` exact
//!    off-pin, discrete `b_j` band-step plateaus, identical radial cutoff).
//! 2. `48 -> 40 -> 32` (`MAX_LOCAL_LIGHTS_3D`) [`Frustum3d`] sphere culling and deterministic
//!    nearest-camera + ascending `Entity::to_bits()` budget cap (`RenderStats3d::local_lights` &
//!    `culled_local_lights`), real `wgpu::Limits::downlevel_webgl2_defaults()` device pin
//!    (`on_uncaptured_error == 0`), and hostile/NaN/inverted-cone local-light input grid.
//! 3. MikkTSpace tangent-space normal-map lighting directionality (`+T` vs flat vs `-T`),
//!    `normal_scale = 0.0` collapse to untextured geometric normal, mirrored `scale = (-1, 1, 1)`
//!    `FrontFace::Cw` world-direction relief parity, and `double_sided: true` back-face bitangent
//!    `face_sign` parity.
//! 4. HDR emissive (`emissive * emissive_intensity` + `emissive_texture`) driving `PostBloom`
//!    Kawase halos (`bloom.enabled = true` vs `false`) with explicit negative assertion proving
//!    `0` 2D `PostLights` screen-space disc bleed at `Camera2d (0, 0)` and `0` 2D `PostFog`
//!    screen-plane bleed when `PointLight2d` and `FogSettings` exist in `World` / `Resources`.
//! 5. `STRICT` pinned `M5` 3D golden (`EXPECTED_3D_M5_VULKAN_SHA256` & `EXPECTED_3D_M5_GL_SHA256`),
//!    3-panel `M5` visual progression strip (`M5_PROOF_PNG`), 2D (`PostLights` + `PostBloom` +
//!    `PostFog`) -> 3D (`M5`) -> 2D post-stack recovery pin, and 5-digest two-frame canonical /
//!    `frac_d2` 2D off-pin round-trip byte-identity.
#![cfg(all(not(target_arch = "wasm32"), feature = "mesh3d"))]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use engine_assets::{AssetServer, ImageAsset};
use engine_core::world_space::{self, PixelsPerMeter};
use engine_core::{
    Color, RenderLayer, Resources, ScalingMode, Transform, ViewportConfig, Visibility, World,
};
use engine_mesh::{
    BoundingSphere3d, Camera3d, Frustum3d, Mesh3d, MeshAsset, Projection3d, SkyMode3d,
    StandardMaterial3d, Vertex3d, box_mesh, cylinder, plane, srgb_channel_to_linear, torus,
    uv_sphere,
};
use engine_render::lighting::{LightHeight, LightReference, LightingSettings, SpotLight};
use engine_render::mesh3d::{
    DirectionalShadowSettings3d, ExtractedScene3d, MAX_LOCAL_LIGHTS_3D, Mesh3dFrameStats,
    RenderStats3d, extract_mesh3d, yup_meters_to_ground_light,
};
use engine_render::{
    BloomSettings, DirectionalLight, ExternalTarget, FogSettings, GpuContext, LightSettings,
    LookQuality, LookSettings, PointLight2d, RenderFrameStats, RenderTarget, Renderer, SkyLight,
    Sprite, extract_lighting, extract_look, extract_sprites, extract_view_zoom, read_texture_rgba8,
    wgpu,
};
use glam::{Quat, UVec2, Vec2, Vec3};

mod common;

use common::{
    EXPECTED_2D_FRAC_D2_FILT_OUTPUT_SHA256, EXPECTED_2D_FRAC_D2_OUTPUT_SHA256,
    EXPECTED_2D_FRAC_D2_SCENE_SHA256, EXPECTED_2D_OUTPUT_SHA256, EXPECTED_2D_SCENE_SHA256,
    EXPECTED_3D_M5_GL_SHA256, EXPECTED_3D_M5_VULKAN_SHA256, FRAC_D2_EXPECTED_SHIFT,
    FRAC_D2_FILT_OUTPUT_SIZE, FRAC_D2_INT_OUTPUT_SIZE, assert_conformant_canonical_2d_frame,
    assert_conformant_fractional_density2_2d_frame, build_canonical_2d_fixture,
    build_fractional_density2_2d_fixture, format_unpinned_2d_frac_d2_sha256_skip_banner,
    format_unpinned_2d_sha256_skip_banner, format_unpinned_3d_m5_sha256_skip_banner, gpu,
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

fn render_external_fmt(
    renderer: &mut Renderer,
    world: &World,
    res: &Resources,
    out_size: UVec2,
    out_format: wgpu::TextureFormat,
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
            label: Some("gpu_3d_m5_out"),
            size: wgpu::Extent3d {
                width: out_size.x,
                height: out_size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: out_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
    let target = RenderTarget::External(ExternalTarget {
        view: out_tex.create_view(&wgpu::TextureViewDescriptor::default()),
        size: out_size,
        format: out_format,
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

fn render_external(
    renderer: &mut Renderer,
    world: &World,
    res: &Resources,
    out_size: UVec2,
    run_mesh3d_extract: bool,
) -> (RenderFrameStats, RenderStats3d, Vec<u8>, Vec<u8>, bool) {
    render_external_fmt(
        renderer,
        world,
        res,
        out_size,
        OUT_FORMAT,
        run_mesh3d_extract,
    )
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
        .max(a[3].abs_diff(b[3]))
}

fn transform_looking_at(eye: Vec3, target: Vec3, up: Vec3) -> Transform {
    let f = (target - eye).normalize();
    let r = f.cross(up).normalize();
    let u = r.cross(f);
    let rot = Quat::from_mat3(&glam::Mat3::from_cols(r, u, -f)).normalize();
    Transform {
        position: eye,
        rotation: rot,
        scale: Vec3::ONE,
    }
}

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
    if !(-0.995..=0.995).contains(&ndc.x)
        || !(-0.995..=0.995).contains(&ndc.y)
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
    Some((px, py))
}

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
    MeshAsset::from_triangles(verts, vec![0, 1, 2, 0, 2, 3], Some("PlusZQuad".into()))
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
// 1. PointLight2d + LightHeight (`Screen`/`Ground`/Default 16px/`PixelsPerMeter`) &
//    SpotLight Cone + `g * light_band` Parity Across `Pbr` & `StylizedBanded`
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m5_point_and_spot_light_height_ppm_and_g_light_band_parity() {
    let gpu = gpu();
    let vp_size = UVec2::new(240, 240);
    let vp = viewport_for(vp_size, Color::BLACK);
    let mut renderer = Renderer::new(gpu, None, &vp);

    // Top-down orthographic camera looking straight down `-Y` onto `y = 0` (`vertical_size = 10.0 m`,
    // `1:1` aspect -> `x in [-5, +5]`, `z in [-5, +5]`) so pixel probes map linearly to `(x, 0, z)`.
    let cam = Camera3d {
        projection: Projection3d::Orthographic {
            vertical_size: 10.0,
            near: 0.1,
            far: 30.0,
        },
        sky_mode: SkyMode3d::SolidColor(Color::BLACK),
        exposure: 1.0,
        ..Camera3d::default()
    };
    let cam_tf = transform_looking_at(Vec3::new(0.0, 10.0, 0.0), Vec3::ZERO, Vec3::NEG_Z);

    let mut assets = AssetServer::new("");
    let floor_h = assets.insert(plane(Vec2::new(12.0, 12.0)));
    // Use `bands = 1` for StylizedBanded so `Band_1(wrap(N·L)) == 1.0` wherever `N·L > 0`,
    // isolating `g * light_band(|P_j - P|, r_j, b_j)` discrete radial band plateaus directly!
    let mat_sty = assets.insert(StandardMaterial3d::stylized_banded(
        Color::WHITE,
        1,
        0.0,
        0.0,
    ));
    let mat_pbr = assets.insert(StandardMaterial3d::pbr(Color::WHITE, 0.85));

    // --- Part A: `g = 0` off-pin, `g = 0.5 -> 1.0` monotonicity, and `b_j = 2` radial band plateaus ---
    for (is_stylized, floor_mat) in [(true, mat_sty.clone()), (false, mat_pbr.clone())] {
        let mut world_no_lights = World::new();
        world_no_lights.spawn((cam.clone(), cam_tf));
        world_no_lights.spawn((
            Transform::IDENTITY,
            Mesh3d::single(floor_h.clone(), floor_mat.clone()),
        ));

        let mut res = Resources::new();
        res.insert(vp.clone());
        res.insert(assets);
        res.insert(PixelsPerMeter::DEFAULT); // 32 px/m
        res.insert(LookSettings {
            quality: LookQuality::High,
            lights: LightSettings {
                enabled: false,
                intensity: 1.0,
            },
            ..LookSettings::default()
        });
        let (_, s3d_empty, _, rgba_empty, _) =
            render_external(&mut renderer, &world_no_lights, &res, vp_size, true);
        assert_eq!(s3d_empty.local_lights, 0);

        // Spawn overhead `PointLight2d` at `(0.0, 1.0, 0.0)` m (`radius = 4.0 m = 128 px`, `bands = 2`)
        // using `yup_meters_to_ground_light`:
        let mut world = World::new();
        world.spawn((cam.clone(), cam_tf));
        world.spawn((
            Transform::IDENTITY,
            Mesh3d::single(floor_h.clone(), floor_mat),
        ));
        let (pt_tf, pt_lh) =
            yup_meters_to_ground_light(Vec3::new(0.0, 1.0, 0.0), PixelsPerMeter::DEFAULT);
        world.spawn((
            pt_tf,
            pt_lh,
            PointLight2d::new(Color::WHITE, 4.0 * 32.0)
                .with_intensity(0.80)
                .with_bands(2),
        ));

        // 1. `g = 0.0` MUST match the zero-local-light frame byte-for-bit (`0 LSB` difference)!
        res.insert(LookSettings {
            quality: LookQuality::High,
            lights: LightSettings {
                enabled: false,
                intensity: 0.0,
            },
            ..LookSettings::default()
        });
        let (_, s3d_g0, _, rgba_g0, _) =
            render_external(&mut renderer, &world, &res, vp_size, true);
        assert_eq!(s3d_g0.local_lights, 1);
        assert_eq!(
            rgba_g0, rgba_empty,
            "g = 0.0 must produce exact 0-LSB parity with no local lights (stylized={is_stylized})"
        );

        // 2. `g = 0.5` vs `g = 1.0` radial reach & `b_j = 2` step parity:
        res.insert(LookSettings {
            quality: LookQuality::High,
            lights: LightSettings {
                enabled: false,
                intensity: 0.5,
            },
            ..LookSettings::default()
        });
        let (_, _, _, rgba_g05, _) = render_external(&mut renderer, &world, &res, vp_size, true);

        res.insert(LookSettings {
            quality: LookQuality::High,
            lights: LightSettings {
                enabled: false,
                intensity: 1.0,
            },
            ..LookSettings::default()
        });
        let (_, _, _, rgba_g1, _) = render_external(&mut renderer, &world, &res, vp_size, true);

        // With light at `(0, 1, 0)` and `r = 4.0 m`, `dist = sqrt(x^2 + 1)`:
        // - Band 1 (`dist < 2.0 m` -> `|x| < 1.732 m`): probe `x = 0.35` and `x = 1.35` (`light_band = 1.0`)
        // - Band 2 (`2.0 m < dist < 4.0 m` -> `1.732 < |x| < 3.873 m`): probe `x = 2.20` and `x = 3.20` (`light_band = 0.5`)
        // - Outside (`dist > 4.0 m` -> `|x| > 3.873 m`): probe `x = 4.35` (`light_band = 0.0`)
        let p_b1_near = world_to_pixel(Vec3::new(0.35, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
        let p_b1_far = world_to_pixel(Vec3::new(1.35, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
        let p_b2_near = world_to_pixel(Vec3::new(2.20, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
        let p_b2_far = world_to_pixel(Vec3::new(3.20, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
        let p_out = world_to_pixel(Vec3::new(4.35, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();

        let px_out = pixel_at(&rgba_g1, vp_size.x, p_out.0, p_out.1);
        assert_eq!(
            px_out,
            [0, 0, 0, 255],
            "Beyond radius r=4.0m must receive exact zero local light (stylized={is_stylized})"
        );

        let l_g05 = luma_linear(pixel_at(&rgba_g05, vp_size.x, p_b1_near.0, p_b1_near.1));
        let l_b1_near = luma_linear(pixel_at(&rgba_g1, vp_size.x, p_b1_near.0, p_b1_near.1));
        let l_b1_far = luma_linear(pixel_at(&rgba_g1, vp_size.x, p_b1_far.0, p_b1_far.1));
        let l_b2_near = luma_linear(pixel_at(&rgba_g1, vp_size.x, p_b2_near.0, p_b2_near.1));
        let l_b2_far = luma_linear(pixel_at(&rgba_g1, vp_size.x, p_b2_far.0, p_b2_far.1));

        assert!(
            l_g05 > 0.15 && l_b1_near > l_g05 + 0.15,
            "Global lamp scale g must scale intensity monotonically (g=0.5 -> {l_g05:.4}, g=1.0 -> {l_b1_near:.4})"
        );
        assert!(
            l_b1_far > l_b2_near + 0.06 && l_b2_far > 0.04,
            "Band 1 -> Band 2 step and Band 2 interior reach must hold (stylized={is_stylized}): b1_far={l_b1_far:.4}, b2_near={l_b2_near:.4}, b2_far={l_b2_far:.4}"
        );
        if is_stylized {
            // Exact flat ADR-0007 quantized plateaus within Band 1 and within Band 2!
            let diff_b1 = max_channel_abs_diff(
                pixel_at(&rgba_g1, vp_size.x, p_b1_near.0, p_b1_near.1),
                pixel_at(&rgba_g1, vp_size.x, p_b1_far.0, p_b1_far.1),
            );
            let diff_b2 = max_channel_abs_diff(
                pixel_at(&rgba_g1, vp_size.x, p_b2_near.0, p_b2_near.1),
                pixel_at(&rgba_g1, vp_size.x, p_b2_far.0, p_b2_far.1),
            );
            assert!(
                diff_b1 <= 1 && diff_b2 <= 1,
                "StylizedBanded must hold flat quantized radial plateaus (diff_b1={diff_b1}, diff_b2={diff_b2})"
            );
        }
        assets = res.remove::<AssetServer>().unwrap();
    }

    // --- Part B: `LightHeight::screen` vs `LightHeight::ground` vs default `16 px` + `PixelsPerMeter(16)` + `SpotLight` cone ---
    {
        let ppm16 = PixelsPerMeter::new(16).unwrap();
        let mut world = World::new();
        world.spawn((cam.clone(), cam_tf));
        world.spawn((
            Transform::IDENTITY,
            Mesh3d::single(floor_h, mat_sty.clone()),
        ));

        // 1) `LightHeight::screen(16.0)` at plane `(-3.0 * 16, -2.5 * 16 - 16)` ->
        //    `from_plane((-48, -56), 16) = (-48, -40, 16)` px -> `(-3.0, 1.0, -2.5)` m!
        world.spawn((
            Transform::from_xyz(-48.0, -56.0, 0.0),
            LightHeight::screen(16.0),
            PointLight2d::new(Color::from_rgba8(255, 80, 80, 255), 1.4 * 16.0).with_intensity(0.9),
        ));

        // 2) Default `LightHeight` omitted (`default_point_height = 16.0` `Screen` anchor) at
        //    plane `(+3.0 * 16, -2.5 * 16 - 16) = (+48, -56)` -> `(+3.0, 1.0, -2.5)` m!
        world.spawn((
            Transform::from_xyz(48.0, -56.0, 0.0),
            PointLight2d::new(Color::from_rgba8(80, 255, 100, 255), 1.4 * 16.0).with_intensity(0.9),
        ));

        // 3) `SpotLight` at `(0.0, 2.0, +2.0)` m (`LightHeight::ground(32.0)` overriding `spot.height = 0.0`!)
        //    pointing straight down `-Y` (`xyh = (0, 0, -1)`), `inner_deg = 14°`, `outer_deg = 28°`:
        //    At height `2.0 m`:
        //    - Inner cone radius on `y = 0` is `2.0 * tan(14°) = 0.4987 m`
        //    - Mid penumbra at `21°` is `2.0 * tan(21°) = 0.7677 m`
        //    - Outer cone cutoff on `y = 0` is `2.0 * tan(28°) = 1.0634 m`
        let mut spot = SpotLight::new(
            Color::from_rgba8(90, 180, 255, 255),
            4.5 * 16.0,
            world_space::yup_to_xyh(Vec3::NEG_Y),
        );
        spot.inner_deg = 14.0;
        spot.outer_deg = 28.0;
        spot.intensity = 1.1;
        world.spawn((
            Transform::from_xyz(0.0, 2.0 * 16.0, 0.0),
            LightHeight::ground(2.0 * 16.0),
            spot,
        ));

        // 4) Hidden `SpotLight` right at `(0, 1, 0)` MUST be completely ignored (`0` light):
        let mut hidden_spot = SpotLight::new(
            Color::WHITE,
            4.5 * 16.0,
            world_space::yup_to_xyh(Vec3::NEG_Y),
        );
        hidden_spot.intensity = 5.0;
        world.spawn((
            Transform::from_xyz(0.0, 0.0, 0.0),
            LightHeight::ground(16.0),
            Visibility::HIDDEN,
            hidden_spot,
        ));

        // 5) Distinct `LightHeight::screen(24.0)` vs `LightHeight::ground(24.0)` Z-offset at the
        //    SAME `plane = (-48.0, 0.0)` (`ppm = 16`):
        //    - `ground(24)` -> `(-48, 0, 24)` px -> `(-3.0, 1.5, 0.0)` m!
        //    - `screen(24)` -> `(-48, 24, 24)` px -> `(-3.0, 1.5, +1.5)` m (`+1.5 m` `+Z_yup`!)
        //    Use `SpotLight` without `LightHeight` (`spot.height = 24.0` -> `Screen` fallback -> `+1.5 m` Z!)
        //    at `plane = (+48.0, 0.0)` -> `(+3.0, 1.5, +1.5)` m!
        let mut spot_screen_fb = SpotLight::new(
            Color::from_rgba8(255, 220, 60, 255),
            3.0 * 16.0,
            world_space::yup_to_xyh(Vec3::NEG_Y),
        );
        spot_screen_fb.height = 24.0;
        spot_screen_fb.inner_deg = 12.0;
        spot_screen_fb.outer_deg = 20.0;
        spot_screen_fb.intensity = 1.0;
        world.spawn((Transform::from_xyz(48.0, 0.0, 0.0), spot_screen_fb));

        let mut res = Resources::new();
        res.insert(vp.clone());
        res.insert(assets);
        res.insert(ppm16);
        res.insert(LookSettings::default());

        let (_, s3d, _, rgba, _) = render_external(&mut renderer, &world, &res, vp_size, true);
        let mut assets = res.remove::<AssetServer>().unwrap();
        assert_eq!(s3d.local_lights, 4);

        let p_hidden_center =
            world_to_pixel(Vec3::new(0.0, 0.0, -0.5), &cam, &cam_tf, vp_size).unwrap();
        assert_eq!(
            pixel_at(&rgba, vp_size.x, p_hidden_center.0, p_hidden_center.1),
            [0, 0, 0, 255],
            "Visibility::HIDDEN SpotLight must contribute 0"
        );

        // `spot.height = 24` fallback (`Screen` anchor) at `plane = (+48, 0)` must land at `(+3.0, 0, +1.5)` m
        // while `(+3.0, 0, 0.0)` m (`Ground` anchor without `+24 px` Z shift) lies outside the `20°` cone (`1.5 * tan(20°) = 0.546 m < 1.5 m`)!
        let p_spot_fb_hit =
            world_to_pixel(Vec3::new(3.0, 0.0, 1.5), &cam, &cam_tf, vp_size).unwrap();
        let p_spot_fb_unshifted =
            world_to_pixel(Vec3::new(3.0, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
        let px_fb_hit = pixel_at(&rgba, vp_size.x, p_spot_fb_hit.0, p_spot_fb_hit.1);
        let px_fb_unshifted = pixel_at(
            &rgba,
            vp_size.x,
            p_spot_fb_unshifted.0,
            p_spot_fb_unshifted.1,
        );
        assert!(
            px_fb_hit[0] > 170 && px_fb_hit[1] > 150,
            "SpotLight without LightHeight must fall back to LightHeight::screen(spot.height) at (+3.0, 0, +1.5): got {px_fb_hit:?}"
        );
        assert_eq!(
            px_fb_unshifted,
            [0, 0, 0, 255],
            "Unshifted (+3.0, 0, 0.0) must stay dark, proving Screen vs Ground +Z offset in Y-up"
        );

        let p_screen_center =
            world_to_pixel(Vec3::new(-3.0, 0.0, -2.5), &cam, &cam_tf, vp_size).unwrap();
        let p_default_center =
            world_to_pixel(Vec3::new(3.0, 0.0, -2.5), &cam, &cam_tf, vp_size).unwrap();
        let px_screen = pixel_at(&rgba, vp_size.x, p_screen_center.0, p_screen_center.1);
        let px_default = pixel_at(&rgba, vp_size.x, p_default_center.0, p_default_center.1);
        assert!(
            px_screen[0] > 150 && px_screen[1] < 90,
            "Screen-anchored PointLight2d + PixelsPerMeter(16) missed (-3.0, 0, -2.5): {px_screen:?}"
        );
        assert!(
            px_default[1] > 150 && px_default[0] < 90,
            "Default 16px Screen-anchored PointLight2d missed (+3.0, 0, -2.5): {px_default:?}"
        );

        let p_spot_inner =
            world_to_pixel(Vec3::new(0.20, 0.0, 2.0), &cam, &cam_tf, vp_size).unwrap();
        let p_spot_mid = world_to_pixel(Vec3::new(0.77, 0.0, 2.0), &cam, &cam_tf, vp_size).unwrap();
        let p_spot_out = world_to_pixel(Vec3::new(1.35, 0.0, 2.0), &cam, &cam_tf, vp_size).unwrap();
        let l_inner = luma_linear(pixel_at(&rgba, vp_size.x, p_spot_inner.0, p_spot_inner.1));
        let l_mid = luma_linear(pixel_at(&rgba, vp_size.x, p_spot_mid.0, p_spot_mid.1));
        let px_spot_out = pixel_at(&rgba, vp_size.x, p_spot_out.0, p_spot_out.1);
        assert!(
            l_inner > l_mid + 0.10 && l_mid > 0.05,
            "SpotLight Hermite cone falloff failed: inner={l_inner:.4}, mid={l_mid:.4}"
        );
        assert_eq!(
            px_spot_out,
            [0, 0, 0, 255],
            "Outside SpotLight outer_deg (1.35 m > 1.063 m, still inside radius=4.5 m) must contribute 0"
        );

        // --- Part C (#2169 Item 3): Exact Mid-Penumbra (`t_cone ≈ 0.24`) Hermite `smoothstep` Numeric Pin ---
        // On `StylizedBanded { bands: 1, wrap: 0.0, rim_strength: 0.0 }` with `SpotLight` (`Color::WHITE`,
        // `intensity = 1.0`, `bands = 1`, `radius = 12.0 m`) at `(0, 4, 0)` pointing `-Y`,
        // `cos_outer = 0.80` (`36.869898°`) and `cos_inner = 0.96` (`16.260205°`):
        // Probe near `t_cone ≈ 0.25` (`cos_theta = 0.84` -> `x = sqrt((4.0 / 0.84)^2 - 16.0) = 2.583745 m`)
        // and evaluate the exact analytic `t_px` at the sampled pixel center `(px + 0.5, py + 0.5)`:
        // - `light_band == 1.0` and `Band_1(N·l) == 1.0`, so `out_linear == cone_j` directly!
        // - True Hermite `t_px^2 * (3 - 2*t_px)` (`~0.143` linear, `~105` sRGB byte) matches within
        //   `0.006` linear luma, whereas a linear-cone mutant (`t_px ≈ 0.238`, `~134` sRGB byte)
        //   diverges by `> 0.09` linear luma (`~29` sRGB bytes)!
        {
            let f_pen = assets.insert(plane(Vec2::new(10.0, 10.0)));
            let mut pen_world = World::new();
            pen_world.spawn((cam.clone(), cam_tf));
            pen_world.spawn((Transform::IDENTITY, Mesh3d::single(f_pen, mat_sty.clone())));
            let mut pen_spot = SpotLight::new(
                Color::WHITE,
                12.0 * 32.0,
                world_space::yup_to_xyh(Vec3::NEG_Y),
            );
            pen_spot.inner_deg = 0.96f32.acos().to_degrees();
            pen_spot.outer_deg = 0.80f32.acos().to_degrees();
            pen_spot.intensity = 1.0;
            pen_spot.bands = 1;
            let (pen_tf, pen_lh) =
                yup_meters_to_ground_light(Vec3::new(0.0, 4.0, 0.0), PixelsPerMeter::DEFAULT);
            pen_world.spawn((pen_tf, pen_lh, pen_spot));

            let mut pen_res = Resources::new();
            pen_res.insert(vp.clone());
            pen_res.insert(assets);
            pen_res.insert(LookSettings {
                quality: LookQuality::High,
                lights: LightSettings {
                    enabled: false,
                    intensity: 1.0,
                },
                ..LookSettings::default()
            });
            let (_, _, _, rgba_pen, _) =
                render_external(&mut renderer, &pen_world, &pen_res, vp_size, true);
            assets = pen_res.remove::<AssetServer>().unwrap();

            let x_t25 = ((4.0f32 / 0.84f32).powi(2) - 16.0f32).sqrt();
            let p_t25 = world_to_pixel(Vec3::new(x_t25, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
            let ray_px = cam.screen_to_ray(
                &cam_tf,
                Vec2::new(p_t25.0 as f32 + 0.5, p_t25.1 as f32 + 0.5),
                vp_size.as_vec2(),
            );
            let hit_px = ray_px.origin - ray_px.direction * (ray_px.origin.y / ray_px.direction.y);
            let from_light = (hit_px - Vec3::new(0.0, 4.0, 0.0)).normalize();
            let cos_px = from_light.dot(Vec3::NEG_Y);
            let t_px = ((cos_px - 0.80) / (0.96 - 0.80)).clamp(0.0, 1.0);
            assert!(
                (0.22..=0.28).contains(&t_px),
                "Expected pixel-center penumbra probe near t=0.25, got t_px={t_px:.4}"
            );
            let expected_hermite = t_px * t_px * (3.0 - 2.0 * t_px);
            let px_t25 = pixel_at(&rgba_pen, vp_size.x, p_t25.0, p_t25.1);
            let l_t25 = luma_linear(px_t25);
            assert!(
                (l_t25 - expected_hermite).abs() < 0.008 && px_t25[0] < 118,
                "SpotLight mid-penumbra t_px={t_px:.4} must evaluate unbanded Hermite smoothstep {expected_hermite:.4} (<< linear {t_px:.4}): got px={px_t25:?} luma={l_t25:.4}"
            );
        }

        // --- Part D (#2169 Item 6, Mutant `m15`): Glossy vs Matte `Pbr` Local-Light GGX Specular Pin ---
        // Dark dielectric (`18/255` sRGB -> `~0.006` linear albedo) at mirror reflection angle
        // (`eye = (0, 2, 2)`, `light = (0, 2, -2)` -> `H = +Y == N` at `(0, 0, 0)`):
        // Glossy (`roughness = 0.15`) MUST beat matte (`roughness = 0.90`) by `> 0.12` linear luma!
        {
            let spec_cam = Camera3d {
                projection: Projection3d::Perspective {
                    fov_y_radians: 40.0f32.to_radians(),
                    near: 0.2,
                    far: 20.0,
                },
                sky_mode: SkyMode3d::SolidColor(Color::BLACK),
                exposure: 1.0,
                ..Camera3d::default()
            };
            let spec_cam_tf = transform_looking_at(Vec3::new(0.0, 2.0, 2.0), Vec3::ZERO, Vec3::Y);
            let dark_albedo = Color::from_rgba8(18, 18, 18, 255);
            let f_spec = assets.insert(plane(Vec2::new(6.0, 6.0)));
            let m_glossy = assets.insert(StandardMaterial3d::pbr(dark_albedo, 0.15));
            let m_matte = assets.insert(StandardMaterial3d::pbr(dark_albedo, 0.90));

            let eval_spec = |renderer: &mut Renderer,
                             assets_in: AssetServer,
                             mat_h: engine_assets::Handle<StandardMaterial3d>|
             -> (f32, AssetServer) {
                let mut w = World::new();
                w.spawn((spec_cam.clone(), spec_cam_tf));
                w.spawn((Transform::IDENTITY, Mesh3d::single(f_spec.clone(), mat_h)));
                let (ltf, llh) =
                    yup_meters_to_ground_light(Vec3::new(0.0, 2.0, -2.0), PixelsPerMeter::DEFAULT);
                w.spawn((
                    ltf,
                    llh,
                    PointLight2d::new(Color::WHITE, 6.0 * 32.0).with_intensity(1.6),
                ));
                let mut r = Resources::new();
                r.insert(vp.clone());
                r.insert(assets_in);
                r.insert(LookSettings::default());
                let (_, _, _, out_rgba, _) = render_external(renderer, &w, &r, vp_size, true);
                let p_mirror =
                    world_to_pixel(Vec3::ZERO, &spec_cam, &spec_cam_tf, vp_size).unwrap();
                let lum = luma_linear(pixel_at(&out_rgba, vp_size.x, p_mirror.0, p_mirror.1));
                (lum, r.remove::<AssetServer>().unwrap())
            };

            let (l_glossy, assets) = eval_spec(&mut renderer, assets, m_glossy);
            let (l_matte, _assets) = eval_spec(&mut renderer, assets, m_matte);
            assert!(
                l_glossy > l_matte + 0.12,
                "Pbr local PointLight2d must evaluate Cook-Torrance GGX specular (m15 kill): glossy={l_glossy:.4} vs matte={l_matte:.4}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 2. `48 -> 40 -> 32` (`MAX_LOCAL_LIGHTS_3D`) Frustum Culling, Deterministic Cap,
//    Real `downlevel_webgl2_defaults()` Device Pin, & Hostile/NaN Local-Light Grid
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m5_frustum_culling_40_to_32_deterministic_cap_webgl2_limits_and_hostile_grid() {
    let base_gpu = gpu();

    // Request a real `wgpu::Limits::downlevel_webgl2_defaults()` GPU device (`max_texture_dimension_2d = 2048`,
    // `max_uniform_buffer_binding_size = 16384`) and track uncaptured validation errors fail-closed!
    let (device_2048, queue_2048) =
        pollster::block_on(base_gpu.adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("gpu_3d_m5_webgl2_downlevel_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults(),
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        }))
        .expect("downlevel_webgl2_defaults device creation must succeed");
    assert_eq!(
        device_2048.limits().max_texture_dimension_2d,
        2_048,
        "Expected WebGL2 downlevel 2048 texture limit"
    );

    let uncaptured_errors = Arc::new(AtomicUsize::new(0));
    let err_counter = Arc::clone(&uncaptured_errors);
    device_2048.on_uncaptured_error(Arc::new(move |err| {
        eprintln!("[gpu_3d_m5_webgl2_downlevel] uncaptured wgpu error: {err}");
        err_counter.fetch_add(1, Ordering::SeqCst);
    }));

    let webgl2_gpu = GpuContext {
        instance: base_gpu.instance,
        adapter: base_gpu.adapter,
        device: device_2048,
        queue: queue_2048,
    };
    let vp_size = UVec2::new(240, 160);
    let vp = viewport_for(vp_size, Color::BLACK);
    let mut renderer = Renderer::new(webgl2_gpu, None, &vp);

    let cam = Camera3d {
        projection: Projection3d::Perspective {
            fov_y_radians: 50.0f32.to_radians(),
            near: 0.2,
            far: 30.0,
        },
        sky_mode: SkyMode3d::SolidColor(Color::BLACK),
        exposure: 1.0,
        ..Camera3d::default()
    };
    let cam_tf = transform_looking_at(Vec3::new(0.0, 4.0, 2.0), Vec3::new(0.0, 0.0, -7.0), Vec3::Y);

    let build_capped_world = || -> (World, Resources) {
        let mut assets = AssetServer::new("");
        let floor_h = assets.insert(plane(Vec2::new(16.0, 26.0)));
        let floor_mat = assets.insert(StandardMaterial3d::pbr(Color::WHITE, 0.80));

        let mut world = World::new();
        world.spawn((cam.clone(), cam_tf));
        world.spawn((
            Transform::from_xyz(0.0, 0.0, -9.0),
            Mesh3d::single(floor_h, floor_mat),
        ));

        // 1) Spawn `8` out-of-frustum local lights far behind the camera (`z = +12.0..+19.0 m`, `r = 0.8 m`):
        for k in 0..8 {
            let (tf, lh) = yup_meters_to_ground_light(
                Vec3::new(0.0, 1.0, 12.0 + k as f32),
                PixelsPerMeter::DEFAULT,
            );
            world.spawn((
                tf,
                lh,
                PointLight2d::new(Color::WHITE, 0.8 * 32.0).with_intensity(1.0),
            ));
        }

        // 2) Spawn `31` nearest in-frustum lights (`z in [-1.5, -5.5]`, closer to camera `(0, 4, 2)`
        //    than the tie-break pair at `z = -8.5`):
        for k in 0..31 {
            let col = (k % 6) as f32 - 2.5;
            let row = (k / 6) as f32;
            let pos = Vec3::new(col * 0.45, 0.75, -1.5 - row * 0.65);
            let (tf, lh) = yup_meters_to_ground_light(pos, PixelsPerMeter::DEFAULT);
            world.spawn((
                tf,
                lh,
                PointLight2d::new(Color::from_rgba8(120, 120, 120, 255), 0.40 * 32.0)
                    .with_intensity(0.25),
            ));
        }

        // 3) Spawn an EXACT equidistant tie-break pair for slot #32 (`index 31`):
        //    Camera is at `x = 0.0`, so `(-2.2, 0.85, -8.5)` and `(+2.2, 0.85, -8.5)` have bit-identical
        //    `dist_sq = 2.2^2 + (0.85 - 4.0)^2 + (-8.5 - 2.0)^2`!
        //    - Spawn RED (`x = -2.2`) FIRST (lower `Entity::to_bits()`) -> MUST win slot #32!
        //    - Spawn BLUE (`x = +2.2`) SECOND (higher `Entity::to_bits()`) -> MUST be dropped (#33)!
        let (tf_red, lh_red) =
            yup_meters_to_ground_light(Vec3::new(-2.2, 0.85, -8.5), PixelsPerMeter::DEFAULT);
        world.spawn((
            tf_red,
            lh_red,
            PointLight2d::new(Color::from_rgba8(255, 40, 40, 255), 1.60 * 32.0).with_intensity(1.6),
        ));
        let (tf_blue, lh_blue) =
            yup_meters_to_ground_light(Vec3::new(2.2, 0.85, -8.5), PixelsPerMeter::DEFAULT);
        world.spawn((
            tf_blue,
            lh_blue,
            PointLight2d::new(Color::from_rgba8(40, 90, 255, 255), 1.60 * 32.0).with_intensity(1.6),
        ));

        // 4) Spawn `7` even farther in-frustum lights (`z = -12.0..-15.0`, `31 + 2 + 7 = 40` in-frustum):
        for k in 0..7 {
            let (tf, lh) = yup_meters_to_ground_light(
                Vec3::new((k as f32 - 3.0) * 0.5, 0.9, -12.0 - k as f32 * 0.4),
                PixelsPerMeter::DEFAULT,
            );
            world.spawn((
                tf,
                lh,
                PointLight2d::new(Color::WHITE, 0.6 * 32.0).with_intensity(0.5),
            ));
        }

        let mut res = Resources::new();
        res.insert(vp.clone());
        res.insert(assets);
        res.insert(LookSettings::default());
        (world, res)
    };

    let (world1, res1) = build_capped_world();
    let (_, s3d_1, _, rgba_1, _) = render_external(&mut renderer, &world1, &res1, vp_size, true);
    assert_eq!(s3d_1.culled_local_lights, 8);
    assert_eq!(s3d_1.capped_local_lights, 8);
    assert_eq!(s3d_1.local_lights, MAX_LOCAL_LIGHTS_3D as u32);

    let p_red = world_to_pixel(Vec3::new(-2.2, 0.0, -8.5), &cam, &cam_tf, vp_size).unwrap();
    let p_blue = world_to_pixel(Vec3::new(2.2, 0.0, -8.5), &cam, &cam_tf, vp_size).unwrap();
    let px_red = pixel_at(&rgba_1, vp_size.x, p_red.0, p_red.1);
    let px_blue = pixel_at(&rgba_1, vp_size.x, p_blue.0, p_blue.1);
    assert!(
        px_red[0] > 140 && px_red[2] < 60,
        "Lower Entity::to_bits() RED tie-break light must win slot #32, got {px_red:?}"
    );
    assert_eq!(
        px_blue,
        [0, 0, 0, 255],
        "Higher Entity::to_bits() BLUE tie-break light (#33) must be deterministically capped out"
    );

    // Second independent World render must match byte-for-bit:
    let (world2, res2) = build_capped_world();
    let (_, s3d_2, _, rgba_2, _) = render_external(&mut renderer, &world2, &res2, vp_size, true);
    assert_eq!(s3d_2, s3d_1);
    assert_eq!(rgba_2, rgba_1);

    // --- Hostile / Degenerate Local-Light Input Grid (`0` panics, `0` NaN pixels, `0` uncaptured errors) ---
    {
        let (mut world_deg, res_deg) = build_capped_world();
        // Hidden light (must be ignored even if closest to camera!):
        let (tf_hid, lh_hid) =
            yup_meters_to_ground_light(Vec3::new(0.0, 0.5, 0.0), PixelsPerMeter::DEFAULT);
        world_deg.spawn((
            tf_hid,
            lh_hid,
            Visibility::HIDDEN,
            PointLight2d::new(Color::WHITE, 64.0).with_intensity(5.0),
        ));
        // Hostile NaN / Inf / negative / zero PointLight2d & LightHeight combinations:
        for (rad, inten, h_val, col) in [
            (f32::NAN, 1.0, 16.0, Color::WHITE),
            (64.0, f32::NAN, 16.0, Color::WHITE),
            (64.0, 1.0, f32::NAN, Color::WHITE),
            (64.0, 1.0, 16.0, Color::rgba(f32::NAN, 1.0, 1.0, 1.0)),
            (f32::INFINITY, 1.0, 16.0, Color::WHITE),
            (-32.0, 1.0, 16.0, Color::WHITE),
            (32.0, 0.0, 16.0, Color::WHITE),
        ] {
            world_deg.spawn((
                Transform::IDENTITY,
                LightHeight::ground(h_val),
                PointLight2d {
                    color: col,
                    intensity: inten,
                    radius: rad,
                    bands: 0,
                },
            ));
        }
        // Hostile SpotLight combinations (zero direction, NaN direction, NaN/zero/negative outer_deg):
        for (dir, inner_d, outer_d) in [
            (Vec3::ZERO, 15.0, 30.0),
            (Vec3::splat(f32::NAN), 15.0, 30.0),
            (Vec3::NEG_Z, f32::NAN, 30.0),
            (Vec3::NEG_Z, 15.0, f32::NAN),
            (Vec3::NEG_Z, 15.0, 0.0),
            (Vec3::NEG_Z, 15.0, -20.0),
        ] {
            let mut s = SpotLight::new(Color::WHITE, 64.0, dir);
            s.inner_deg = inner_d;
            s.outer_deg = outer_d;
            world_deg.spawn((Transform::IDENTITY, s));
        }
        // Inverted `inner_deg = 55° > outer_deg = 22°` valid SpotLight at `(2.2, 1.5, -8.5)` pointing
        // straight down `-Y`: must sanitize without panicking (`cos_inner == cos_outer = cos 22°`)!
        let (tf_inv, lh_inv) =
            yup_meters_to_ground_light(Vec3::new(2.2, 1.5, -8.5), PixelsPerMeter::DEFAULT);
        let mut inv_spot = SpotLight::new(
            Color::from_rgba8(60, 255, 140, 255),
            3.0 * 32.0,
            world_space::yup_to_xyh(Vec3::NEG_Y),
        );
        inv_spot.inner_deg = 55.0;
        inv_spot.outer_deg = 22.0;
        inv_spot.intensity = 1.8;
        // Clear existing lights first on a small clean world to test the inverted spot light directly:
        let mut inv_world = World::new();
        inv_world.spawn((cam.clone(), cam_tf));
        let mut inv_assets = AssetServer::new("");
        let f_h = inv_assets.insert(plane(Vec2::new(16.0, 26.0)));
        let f_m = inv_assets.insert(StandardMaterial3d::pbr(Color::WHITE, 0.80));
        inv_world.spawn((
            Transform::from_xyz(0.0, 0.0, -9.0),
            Mesh3d::single(f_h, f_m),
        ));
        inv_world.spawn((tf_inv, lh_inv, inv_spot));

        // Render hostile world: all invalid lights skipped cleanly -> identical to `rgba_1`!
        let (_, s3d_deg, _, rgba_deg, _) =
            render_external(&mut renderer, &world_deg, &res_deg, vp_size, true);
        assert_eq!(s3d_deg.local_lights, 32);
        assert_eq!(rgba_deg, rgba_1);

        // Render inverted-cone world: step cone illuminates `(2.2, 0, -8.5)` and is `0` outside `22°`!
        let mut inv_res = Resources::new();
        inv_res.insert(vp.clone());
        inv_res.insert(inv_assets);
        inv_res.insert(LookSettings::default());
        let (_, s3d_inv, _, rgba_inv, _) =
            render_external(&mut renderer, &inv_world, &inv_res, vp_size, true);
        assert_eq!(s3d_inv.local_lights, 1);
        assert_eq!(s3d_inv.capped_local_lights, 0);
        let px_inv_center = pixel_at(&rgba_inv, vp_size.x, p_blue.0, p_blue.1);
        assert!(
            px_inv_center[1] > 140,
            "Inverted inner_deg > outer_deg SpotLight must clamp cleanly to step cone, got {px_inv_center:?}"
        );
    }

    // --- #2169 Item 4: Far-From-Origin Cap-Ranking Pin Killing `m04d` (`Entity::to_bits()`) & `m21` (dist-to-origin) ---
    {
        let far_cam = Camera3d {
            projection: Projection3d::Perspective {
                fov_y_radians: 54.0f32.to_radians(),
                near: 0.2,
                far: 45.0,
            },
            sky_mode: SkyMode3d::SolidColor(Color::BLACK),
            exposure: 1.0,
            ..Camera3d::default()
        };
        let far_cam_tf = transform_looking_at(
            Vec3::new(120.0, 6.0, 85.0),
            Vec3::new(120.0, 0.0, 65.0),
            Vec3::Y,
        );
        let mut far_assets = AssetServer::new("");
        let f_h = far_assets.insert(plane(Vec2::new(26.0, 30.0)));
        let f_m = far_assets.insert(StandardMaterial3d::pbr(Color::WHITE, 0.80));
        let mut far_world = World::new();
        far_world.spawn((far_cam.clone(), far_cam_tf));
        far_world.spawn((
            Transform::from_xyz(120.0, 0.0, 70.0),
            Mesh3d::single(f_h, f_m),
        ));

        // Spawn Light #0 FIRST (lowest `Entity::to_bits()`!) at `(120.0, 1.0, 64.0)`:
        // - Farther from camera `(120, 6, 85)`: `dist_cam = 21.59 m`
        // - CLOSER to world origin `(0, 0, 0)`: `dist_origin = 136.00 m`
        let (tf0, lh0) =
            yup_meters_to_ground_light(Vec3::new(120.0, 1.0, 64.0), PixelsPerMeter::DEFAULT);
        far_world.spawn((
            tf0,
            lh0,
            PointLight2d::new(Color::from_rgba8(255, 40, 40, 255), 2.0 * 32.0).with_intensity(2.0),
        ));

        // Spawn 32 nearer-to-camera lights (`dist_cam <= 13.23 m < 21.59 m`) that are all
        // FARTHER from world origin `(0, 0, 0)` (`dist_origin >= 138.38 m > 136.00 m`):
        for idx in 0..32 {
            let col = (idx % 8) as f32 * 0.7 - 2.45; // x in [117.55..122.45]
            let row = (idx / 8) as f32 * 0.7; // z in [73.0..75.1]
            let pos = Vec3::new(120.0 + col, 1.0, 73.0 + row);
            let (ltf, llh) = yup_meters_to_ground_light(pos, PixelsPerMeter::DEFAULT);
            far_world.spawn((
                ltf,
                llh,
                PointLight2d::new(Color::from_rgba8(0, 240, 40, 255), 2.0 * 32.0)
                    .with_intensity(0.35),
            ));
        }

        let mut far_res = Resources::new();
        far_res.insert(vp.clone());
        far_res.insert(far_assets);
        far_res.insert(LookSettings::default());
        let (_, s3d_far, _, rgba_far, _) =
            render_external(&mut renderer, &far_world, &far_res, vp_size, true);
        assert_eq!(s3d_far.local_lights, 32);
        assert_eq!(s3d_far.culled_local_lights, 0);
        assert_eq!(s3d_far.capped_local_lights, 1);

        let p_light0 =
            world_to_pixel(Vec3::new(120.0, 0.0, 64.0), &far_cam, &far_cam_tf, vp_size).unwrap();
        let p_near_cluster =
            world_to_pixel(Vec3::new(120.0, 0.0, 74.0), &far_cam, &far_cam_tf, vp_size).unwrap();
        let px_light0 = pixel_at(&rgba_far, vp_size.x, p_light0.0, p_light0.1);
        let px_cluster = pixel_at(&rgba_far, vp_size.x, p_near_cluster.0, p_near_cluster.1);
        assert_eq!(
            px_light0,
            [0, 0, 0, 255],
            "Far-from-camera Light #0 (lowest Entity::to_bits(), closest to world origin) must be capped out (m04d/m21 kill), got {px_light0:?}"
        );
        assert!(
            px_cluster[1] > 120 && px_cluster[1] > px_cluster[0] + 100,
            "Nearer-to-camera Lights #1..#32 must illuminate (120, 0, 74), got {px_cluster:?}"
        );
    }

    // --- #2169 Item 5: Behind-Camera Sphere-Reach Pin Killing Centre-Only Culling Mutant `m04e` ---
    {
        let sph_cam = Camera3d {
            projection: Projection3d::Perspective {
                fov_y_radians: 50.0f32.to_radians(),
                near: 0.2,
                far: 30.0,
            },
            sky_mode: SkyMode3d::SolidColor(Color::BLACK),
            exposure: 1.0,
            ..Camera3d::default()
        };
        let sph_cam_tf =
            transform_looking_at(Vec3::new(0.0, 4.0, 2.0), Vec3::new(0.0, 0.0, -3.0), Vec3::Y);
        let behind_center = Vec3::new(0.0, 4.2, 3.2);
        let behind_radius = 7.5f32;
        let frustum = Frustum3d::from_view_proj(
            sph_cam.view_proj(&sph_cam_tf, vp_size.x as f32 / vp_size.y as f32),
        );
        assert!(
            !frustum.intersects_sphere(BoundingSphere3d {
                center: behind_center,
                radius: 0.0,
            }),
            "Light centre must lie strictly outside frustum so centre-only m04e culls it"
        );
        assert!(
            frustum.intersects_sphere(BoundingSphere3d {
                center: behind_center,
                radius: behind_radius,
            }),
            "Light sphere (r=7.5m) must intersect frustum"
        );

        let mut sph_assets = AssetServer::new("");
        let f_h = sph_assets.insert(plane(Vec2::new(12.0, 12.0)));
        let f_m = sph_assets.insert(StandardMaterial3d::pbr(Color::WHITE, 0.80));
        let mut sph_world = World::new();
        sph_world.spawn((sph_cam.clone(), sph_cam_tf));
        sph_world.spawn((
            Transform::from_xyz(0.0, 0.0, -2.0),
            Mesh3d::single(f_h, f_m),
        ));
        let (btf, blh) = yup_meters_to_ground_light(behind_center, PixelsPerMeter::DEFAULT);
        sph_world.spawn((
            btf,
            blh,
            PointLight2d::new(Color::from_rgba8(255, 200, 90, 255), behind_radius * 32.0)
                .with_intensity(2.2),
        ));

        let mut sph_res = Resources::new();
        sph_res.insert(vp);
        sph_res.insert(sph_assets);
        sph_res.insert(LookSettings::default());
        let (_, s3d_sph, _, rgba_sph, _) =
            render_external(&mut renderer, &sph_world, &sph_res, vp_size, true);
        assert_eq!(s3d_sph.local_lights, 1);
        assert_eq!(s3d_sph.culled_local_lights, 0);
        assert_eq!(s3d_sph.capped_local_lights, 0);
        let p_vis_floor =
            world_to_pixel(Vec3::new(0.0, 0.0, -2.0), &sph_cam, &sph_cam_tf, vp_size).unwrap();
        let px_vis_floor = pixel_at(&rgba_sph, vp_size.x, p_vis_floor.0, p_vis_floor.1);
        assert!(
            px_vis_floor[0] > 80 && luma_linear(px_vis_floor) > 0.05,
            "Behind-camera light whose 7.5m sphere reaches visible floor must not be centre-culled (m04e kill): got {px_vis_floor:?}"
        );
    }

    let _ = renderer
        .gpu()
        .device
        .poll(wgpu::PollType::wait_indefinitely());
    assert_eq!(
        uncaptured_errors.load(Ordering::SeqCst),
        0,
        "Expected 0 uncaptured WebGL2 downlevel validation errors"
    );
}

// ---------------------------------------------------------------------------
// 3. MikkTSpace Tangent-Space Normal Maps: Directionality, `normal_scale = 0`,
//    Mirrored `FrontFace::Cw` Relief Parity, & Double-Sided Back-Face `face_sign`
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m5_mikktspace_normal_map_directionality_scale_zero_and_mirrored_cw_parity() {
    let gpu = gpu();
    let vp_size = UVec2::new(240, 120);
    let vp = viewport_for(vp_size, Color::BLACK);
    let mut renderer = Renderer::new(gpu, None, &vp);

    let mut assets = AssetServer::new("");
    let flat_nm = assets.insert(ImageAsset::solid(16, 16, [128, 128, 255, 255]));
    let tilt_east_nm = assets.insert(ImageAsset::solid(16, 16, [224, 128, 186, 255])); // +T (+X)
    let tilt_west_nm = assets.insert(ImageAsset::solid(16, 16, [32, 128, 186, 255])); // -T (-X)
    let tilt_up_nm = assets.insert(ImageAsset::solid(16, 16, [128, 224, 186, 255])); // +B (+Y)

    let quad_h = assets.insert(single_sided_plus_z_quad(0.55, 0.55));
    let cam = Camera3d {
        projection: Projection3d::Orthographic {
            vertical_size: 2.4,
            near: 0.1,
            far: 20.0,
        },
        sky_mode: SkyMode3d::SolidColor(Color::BLACK),
        exposure: 1.0,
        ..Camera3d::default()
    };
    let cam_tf = Transform::from_xyz(0.0, 0.0, 5.0);

    // --- Part A: `+T` (East) vs Flat vs `-T` (West) directionality & `normal_scale = 0.0` collapse ---
    for is_stylized in [false, true] {
        let mk_mat = |nm: Option<engine_assets::Handle<ImageAsset>>, scale: f32| {
            let mut m = if is_stylized {
                StandardMaterial3d::stylized_banded(Color::WHITE, 5, 0.15, 0.0)
            } else {
                StandardMaterial3d::pbr(Color::WHITE, 0.65)
            };
            if let Some(tex) = nm {
                m = m.with_normal_map(tex, scale);
            }
            m
        };
        let m_untex = assets.insert(mk_mat(None, 1.0));
        let m_flat = assets.insert(mk_mat(Some(flat_nm.clone()), 1.0));
        let m_east = assets.insert(mk_mat(Some(tilt_east_nm.clone()), 1.0));
        let m_west = assets.insert(mk_mat(Some(tilt_west_nm.clone()), 1.0));
        let m_east_zero = assets.insert(mk_mat(Some(tilt_east_nm.clone()), 0.0));

        // Light from East-Front (`+X, +Z` in Y-up -> `(X=+0.86, Y=+0.51, H=0)` in XYH):
        let east_sun = DirectionalLight::new(Vec3::new(0.86, 0.51, 0.0))
            .with_intensity(1.1)
            .with_shadows(false);

        let mut world = World::new();
        world.spawn((cam.clone(), cam_tf));
        world.spawn((east_sun,));
        let xs = [-1.8f32, -0.9, 0.0, 0.9, 1.8];
        let mats = [m_east, m_flat, m_west, m_east_zero, m_untex];
        for (&x, mh) in xs.iter().zip(mats) {
            world.spawn((
                Transform::from_xyz(x, 0.0, 0.0),
                Mesh3d::single(quad_h.clone(), mh),
            ));
        }

        let mut res = Resources::new();
        res.insert(vp.clone());
        res.insert(assets);

        let (_, _, _, rgba, _) = render_external(&mut renderer, &world, &res, vp_size, true);
        assets = res.remove::<AssetServer>().unwrap();
        let probe = |x: f32| {
            let (px, py) = world_to_pixel(Vec3::new(x, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
            pixel_at(&rgba, vp_size.x, px, py)
        };
        let px_east = probe(-1.8);
        let px_flat = probe(-0.9);
        let px_west = probe(0.0);
        let px_zero = probe(0.9);
        let px_untex = probe(1.8);

        assert!(
            luma_linear(px_east) > luma_linear(px_flat) + 0.12
                && luma_linear(px_flat) > luma_linear(px_west) + 0.12,
            "Normal-map +T vs flat vs -T directionality failed (stylized={is_stylized}): east={px_east:?}, flat={px_flat:?}, west={px_west:?}"
        );
        assert!(
            max_channel_abs_diff(px_zero, px_untex) <= 1,
            "normal_scale = 0.0 must collapse to untextured geometric normal (stylized={is_stylized}): zero={px_zero:?} vs untex={px_untex:?}"
        );
    }

    // --- Part B (#2169 Item 1, Mutant `m07d`): Mirrored `FrontFace::Cw` & Khronos glTF 2.0 `doubleSided` Back-Face (`n_back == -n_front`) ---
    {
        let mut local_assets = assets;
        let mat_ccw_cw_up = local_assets.insert(
            StandardMaterial3d::pbr(Color::WHITE, 0.60).with_normal_map(tilt_up_nm.clone(), 1.0),
        );
        let mut back_m_up =
            StandardMaterial3d::pbr(Color::WHITE, 0.60).with_normal_map(tilt_up_nm, 1.0);
        back_m_up.double_sided = true;
        let mat_back_up = local_assets.insert(back_m_up);

        let mat_ccw_cw_east = local_assets.insert(
            StandardMaterial3d::pbr(Color::WHITE, 0.60).with_normal_map(tilt_east_nm.clone(), 1.0),
        );
        let mut back_m_east =
            StandardMaterial3d::pbr(Color::WHITE, 0.60).with_normal_map(tilt_east_nm, 1.0);
        back_m_east.double_sided = true;
        let mat_back_east = local_assets.insert(back_m_east);

        let mut res = Resources::new();
        res.insert(vp);
        res.insert(local_assets);

        let mut eval_light = |light_yup: Vec3,
                              mat_front: engine_assets::Handle<StandardMaterial3d>,
                              mat_back: engine_assets::Handle<StandardMaterial3d>|
         -> ([u8; 4], [u8; 4], [u8; 4]) {
            let sun = DirectionalLight::new(world_space::yup_to_xyh(light_yup))
                .with_intensity(1.1)
                .with_shadows(false);
            let mut world = World::new();
            world.spawn((cam.clone(), cam_tf));
            world.spawn((sun,));
            // 1) Unmirrored `FrontFace::Ccw` (`x = -1.4`):
            world.spawn((
                Transform::from_xyz(-1.4, 0.0, 0.0),
                Mesh3d::single(quad_h.clone(), mat_front.clone()),
            ));
            // 2) Mirrored `scale = (-1, 1, 1)` `FrontFace::Cw` (`x = 0.0`):
            world.spawn((
                Transform {
                    position: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::new(-1.0, 1.0, 1.0),
                },
                Mesh3d::single(quad_h.clone(), mat_front),
            ));
            // 3) Double-sided back-facing `rotation = R_y(180°)` (`!front_facing`, `x = +1.4`):
            world.spawn((
                Transform {
                    position: Vec3::new(1.4, 0.0, 0.0),
                    rotation: Quat::from_rotation_y(std::f32::consts::PI),
                    scale: Vec3::ONE,
                },
                Mesh3d::single(quad_h.clone(), mat_back),
            ));

            let (_, _, _, rgba, _) = render_external(&mut renderer, &world, &res, vp_size, true);
            let p0 = world_to_pixel(Vec3::new(-1.4, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
            let p1 = world_to_pixel(Vec3::ZERO, &cam, &cam_tf, vp_size).unwrap();
            let p2 = world_to_pixel(Vec3::new(1.4, 0.0, 0.0), &cam, &cam_tf, vp_size).unwrap();
            (
                pixel_at(&rgba, vp_size.x, p0.0, p0.1),
                pixel_at(&rgba, vp_size.x, p1.0, p1.1),
                pixel_at(&rgba, vp_size.x, p2.0, p2.1),
            )
        };

        let (ccw_up, cw_up, back_up) = eval_light(
            Vec3::new(0.0, 0.84, 0.54).normalize(),
            mat_ccw_cw_up.clone(),
            mat_back_up.clone(),
        );
        let (ccw_dn, cw_dn, back_dn) = eval_light(
            Vec3::new(0.0, -0.84, 0.54).normalize(),
            mat_ccw_cw_up,
            mat_back_up,
        );

        assert!(
            max_channel_abs_diff(ccw_up, cw_up) <= 1 && max_channel_abs_diff(ccw_dn, cw_dn) <= 1,
            "Mirrored FrontFace::Cw quad must preserve exact world +Y bitangent relief: ccw_up={ccw_up:?} vs cw_up={cw_up:?}"
        );
        assert!(
            luma_linear(cw_up) > luma_linear(cw_dn) + 0.15,
            "Mirrored FrontFace::Cw +Y normal tilt must brighten under upper light ({cw_up:?} vs {cw_dn:?})"
        );
        // Khronos glTF 2.0 `doubleSided` (`n_back == -n_front`): on `R_y(180°)`, front face `B_front = +Y`
        // (`n_front` tilted `+Y, -Z`), so `n_back = -n_front` tilts `-Y, +Z` (brighter under lower `-Y` light)!
        assert!(
            luma_linear(back_dn) > luma_linear(back_up) + 0.15,
            "glTF 2.0 doubleSided back-face (!front_facing) +B normal must satisfy n_back == -n_front (-Y tilt, m07d kill): back_dn={back_dn:?} vs back_up={back_up:?}"
        );

        // Pin `+T` (`X`-tilted) on `R_y(180°)` back-face as well so flipping either `T` or `B` alone fails:
        // On `R_y(180°)`, `T_front = -X` (`n_front` tilted `-X, -Z`), so `n_back = -n_front` tilts `+X, +Z` (East)!
        let (ccw_east, cw_east, back_east) = eval_light(
            Vec3::new(0.84, 0.0, 0.54).normalize(),
            mat_ccw_cw_east.clone(),
            mat_back_east.clone(),
        );
        let (ccw_west, cw_west, back_west) = eval_light(
            Vec3::new(-0.84, 0.0, 0.54).normalize(),
            mat_ccw_cw_east,
            mat_back_east,
        );
        assert!(
            luma_linear(ccw_east) > luma_linear(ccw_west) + 0.15
                && luma_linear(cw_west) > luma_linear(cw_east) + 0.15,
            "+T front-face relief must point +X on unmirrored Ccw and -X on X-mirrored Cw"
        );
        assert!(
            luma_linear(back_east) > luma_linear(back_west) + 0.15,
            "glTF 2.0 doubleSided back-face (!front_facing) +T normal must satisfy T_back == -T_front (+X tilt on R_y(180°)): back_east={back_east:?} vs back_west={back_west:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Emissive + `emissive_texture` Driving `PostBloom` Halo & Explicit Negative
//    Pin Proving `0` 2D `PostLights` Disc Bleed & `0` 2D `PostFog` Plane Bleed
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m5_emissive_post_bloom_halo_and_zero_2d_post_lights_or_post_fog_bleed() {
    let gpu = gpu();
    let logical_size = UVec2::new(160, 90);
    let out_size = UVec2::new(320, 180); // 2x upscale so PostTarget runs at 320x180
    let vp = viewport_for(logical_size, Color::BLACK);
    let mut renderer = Renderer::new(gpu, None, &vp);

    let mut assets = AssetServer::new("");
    // 16x16 `emissive_texture` with bright warm-white core and dark outer border:
    let mut em_rgba = vec![0u8; 16 * 16 * 4];
    for y in 0..16u32 {
        for x in 0..16u32 {
            let core = (3..13).contains(&x) && (3..13).contains(&y);
            let c = if core {
                [255, 240, 200, 255]
            } else {
                [12, 10, 8, 255]
            };
            let off = ((y * 16 + x) * 4) as usize;
            em_rgba[off..off + 4].copy_from_slice(&c);
        }
    }
    let em_tex = assets.insert(ImageAsset {
        width: 16,
        height: 16,
        rgba8: em_rgba,
    });

    let beacon_mesh = assets.insert(single_sided_plus_z_quad(0.32, 0.32));
    let beacon_mat = assets.insert(
        StandardMaterial3d::pbr(Color::BLACK, 0.9).with_emissive_texture(
            em_tex,
            Color::from_rgba8(255, 236, 190, 255),
            4.5,
        ),
    );

    let cam = Camera3d {
        projection: Projection3d::Orthographic {
            vertical_size: 3.6,
            near: 0.1,
            far: 20.0,
        },
        sky_mode: SkyMode3d::SolidColor(Color::BLACK),
        exposure: 1.0,
        ..Camera3d::default()
    };
    let cam_tf = Transform::from_xyz(0.0, 0.0, 5.0);

    let mut world = World::new();
    world.spawn((cam.clone(), cam_tf));
    // Place the 3D emissive quad on the RIGHT side (`x = +1.45, y = 0.0, z = 0.0`) so the screen
    // centre `(160, 90)` (`Camera2d::default()` origin `(0, 0)`!) is completely empty dark space!
    world.spawn((
        Transform::from_xyz(1.45, 0.0, 0.0),
        Mesh3d::single(beacon_mesh, beacon_mat),
    ));

    // Spawn a high-intensity 2D-origin `PointLight2d` right at `(X = 0, Y = 0)` (`Camera2d` centre!)
    // elevated to `H = 4096 px` (`128 m` in 3D Y-up, far above its `3.5 m` 3D reach so it contributes
    // `0` in 3D, whereas 2D `PostLights` ignores `LightHeight` and would paint a huge `112 px` magenta
    // disc straight across the screen centre `(160, 90)` if Route A2 failed to suppress `PostLights`!):
    world.spawn((
        Transform::from_xyz(0.0, 0.0, 0.0),
        LightHeight::ground(4_096.0),
        PointLight2d::new(Color::from_rgba8(255, 30, 255, 255), 112.0).with_intensity(2.5),
    ));

    let mk_look = |bloom_enabled: bool| LookSettings {
        quality: LookQuality::High,
        // Explicitly enable BOTH 2D `lights` AND 2D `fog` (`opacity = 0.65` neon green!) in
        // `LookSettings` to prove Route A2 suppresses both while running `PostBloom`!
        lights: LightSettings {
            enabled: true,
            intensity: 1.0,
        },
        fog: FogSettings {
            enabled: true,
            color: Color::from_rgba8(30, 255, 90, 255),
            opacity: 0.65,
            ..FogSettings::default()
        },
        bloom: BloomSettings {
            enabled: bloom_enabled,
            threshold: 0.55,
            intensity: 0.85,
            levels: 3,
            ..BloomSettings::default()
        },
        ..LookSettings::default()
    };

    let mut res = Resources::new();
    res.insert(vp);
    res.insert(assets);

    res.insert(mk_look(false));
    let (_, _, _, out_bloom_off, _) = render_external(&mut renderer, &world, &res, out_size, true);

    res.insert(mk_look(true));
    let (_, _, _, out_bloom_on, _) = render_external(&mut renderer, &world, &res, out_size, true);

    // 1) Negative bleed assertions at `Camera2d (0, 0)` screen centre `(160, 90)` and corner `(16, 16)`:
    for &(px, py, label) in &[
        (160u32, 90u32, "Camera2d(0,0)_screen_center"),
        (16u32, 16u32, "far_top_left_corner"),
    ] {
        assert_eq!(
            pixel_at(&out_bloom_off, out_size.x, px, py),
            [0, 0, 0, 255],
            "{label} (bloom off) had 2D PostLights/PostFog bleed!"
        );
        assert_eq!(
            pixel_at(&out_bloom_on, out_size.x, px, py),
            [0, 0, 0, 255],
            "{label} (bloom on) had 2D PostLights/PostFog bleed!"
        );
    }

    // 2) Positive `emissive_texture` + `PostBloom` halo assertion around the `x = +1.45` beacon:
    let p_core = world_to_pixel(Vec3::new(1.45, 0.0, 0.0), &cam, &cam_tf, out_size).unwrap();
    // `0.32 m` half-width at `3.6 m` vertical (`180 px` -> `50 px/m`) spans `±16 px`;
    // `x = 1.45 - 0.44 = 1.01 m` sits `6 px` outside the quad's West geometric edge!
    let p_halo = world_to_pixel(Vec3::new(1.01, 0.0, 0.0), &cam, &cam_tf, out_size).unwrap();

    let l_core_off = luma_linear(pixel_at(&out_bloom_off, out_size.x, p_core.0, p_core.1));
    let l_core_on = luma_linear(pixel_at(&out_bloom_on, out_size.x, p_core.0, p_core.1));
    let px_halo_off = pixel_at(&out_bloom_off, out_size.x, p_halo.0, p_halo.1);
    let px_halo_on = pixel_at(&out_bloom_on, out_size.x, p_halo.0, p_halo.1);

    assert!(
        l_core_off > 0.75 && l_core_on > 0.75,
        "Emissive core must saturate brightly: off={l_core_off:.4}, on={l_core_on:.4}"
    );
    assert_eq!(
        px_halo_off,
        [0, 0, 0, 255],
        "6 px outside emissive quad silhouette must be exact black when PostBloom is off"
    );
    assert!(
        px_halo_on[0] >= 12 && luma_linear(px_halo_on) > 0.003,
        "PostBloom must produce soft Kawase glow halo (>= 12 sRGB LSB) outside 3D emissive silhouette, got {px_halo_on:?}"
    );

    // 3) #2169 Item 2: Global lamp scale `g` (`LookSettings::lights.intensity`) MUST scale 3D
    //    emissive (`e_3d = emissive_linear * g`) across `Pbr`, `StylizedBanded`, AND `unlit: true`
    //    (`g = 0.0` turns off 3D emissive & `PostBloom`, matching `emissive_intensity = 0.0`!):
    {
        let mut look_g0 = mk_look(true);
        look_g0.lights.intensity = 0.0;
        res.insert(look_g0);
        let (_, _, _, out_pbr_g0, _) = render_external(&mut renderer, &world, &res, out_size, true);
        assert_eq!(
            pixel_at(&out_pbr_g0, out_size.x, p_core.0, p_core.1),
            [0, 0, 0, 255],
            "g = 0.0 must extinguish Pbr 3D emissive core"
        );
        assert_eq!(
            pixel_at(&out_pbr_g0, out_size.x, p_halo.0, p_halo.1),
            [0, 0, 0, 255],
            "g = 0.0 must extinguish Pbr 3D emissive PostBloom halo"
        );
    }

    // 4) #2169 Item 2 + Item 7 (`m10` `emissive_texture`-ignored & `m22` linear-upload kills):
    //    Test a `24x24` 3-zone `emissive_texture`:
    //    - `[255, 255, 255]` core (`x, y in 8..16`),
    //    - `[128, 128, 128]` sRGB mid-ring (`x, y in 4..20` outside core),
    //    - `[0, 0, 0]` dark outer border (`0..4` and `20..24`),
    //    on `base_color = Color::BLACK`, `emissive = Color::WHITE`, `bloom.enabled = false`:
    //    - Quad A (`x = -1.20`, `emissive_intensity = 1.0`, `Pbr`): core `>= 240`, black border `<= 2` (kills `m10`!).
    //    - Quad B (`x = +0.10`, `emissive_intensity = 0.5`, `StylizedBanded`): mid-ring `[128,128,128]` sRGB
    //      decodes via `Rgba8UnormSrgb` to `0.21586 * 0.5 = 0.10793` linear -> `92..93` sRGB output byte
    //      (`89..=97`, `<< 137` raw linear-upload byte, killing `m22`!), and black border `<= 2` (kills `m10`!).
    //    - Quad C (`x = +1.40`, `emissive_intensity = 0.5`, `unlit: true`): same `89..=97` mid-ring sRGB byte &
    //      `<= 2` border, AND both Quad B (`StylizedBanded`) and Quad C (`unlit`) extinguish to `[0, 0, 0, 255]` at `g = 0.0`!
    {
        let mut assets = res.remove::<AssetServer>().unwrap();
        let mut zone_rgba = vec![0u8; 24 * 24 * 4];
        for y in 0..24u32 {
            for x in 0..24u32 {
                let c = if (8..16).contains(&x) && (8..16).contains(&y) {
                    [255, 255, 255, 255]
                } else if (4..20).contains(&x) && (4..20).contains(&y) {
                    [128, 128, 128, 255]
                } else {
                    [0, 0, 0, 255]
                };
                let off = ((y * 24 + x) * 4) as usize;
                zone_rgba[off..off + 4].copy_from_slice(&c);
            }
        }
        let zone_tex = assets.insert(ImageAsset {
            width: 24,
            height: 24,
            rgba8: zone_rgba,
        });
        let z_quad = assets.insert(single_sided_plus_z_quad(0.60, 0.60));
        let mat_a = assets.insert(
            StandardMaterial3d::pbr(Color::BLACK, 0.9).with_emissive_texture(
                zone_tex.clone(),
                Color::WHITE,
                1.0,
            ),
        );
        let mat_b =
            assets.insert(
                StandardMaterial3d::stylized_banded(Color::BLACK, 3, 0.0, 0.0)
                    .with_emissive_texture(zone_tex.clone(), Color::WHITE, 0.5),
            );
        let mut unlit_m = StandardMaterial3d::pbr(Color::BLACK, 0.9).with_emissive_texture(
            zone_tex,
            Color::WHITE,
            0.5,
        );
        unlit_m.unlit = true;
        let mat_c = assets.insert(unlit_m);

        let mut z_world = World::new();
        z_world.spawn((cam.clone(), cam_tf));
        z_world.spawn((
            Transform::from_xyz(-1.20, 0.0, 0.0),
            Mesh3d::single(z_quad.clone(), mat_a),
        ));
        z_world.spawn((
            Transform::from_xyz(0.10, 0.0, 0.0),
            Mesh3d::single(z_quad.clone(), mat_b),
        ));
        z_world.spawn((
            Transform::from_xyz(1.40, 0.0, 0.0),
            Mesh3d::single(z_quad, mat_c),
        ));

        let mut z_res = Resources::new();
        z_res.insert(viewport_for(logical_size, Color::BLACK));
        z_res.insert(assets);

        let mut look_g1 = mk_look(false);
        look_g1.lights.intensity = 1.0;
        z_res.insert(look_g1);
        let (_, _, _, out_z1, _) = render_external(&mut renderer, &z_world, &z_res, out_size, true);

        let sample_z = |rgba: &[u8], xw: f32| -> [u8; 4] {
            let (px, py) =
                world_to_pixel(Vec3::new(xw, 0.0, 0.0), &cam, &cam_tf, out_size).unwrap();
            pixel_at(rgba, out_size.x, px, py)
        };

        let px_a_core = sample_z(&out_z1, -1.20);
        let px_a_border = sample_z(&out_z1, -1.20 - 0.50);
        assert!(
            px_a_core[0] >= 240 && px_a_border[0] <= 2,
            "3-zone emissive_texture Pbr core/border failed (m10 kill): core={px_a_core:?}, border={px_a_border:?}"
        );

        for (label, x_center) in [("StylizedBanded", 0.10f32), ("unlit", 1.40f32)] {
            let px_mid = sample_z(&out_z1, x_center - 0.30);
            let px_border = sample_z(&out_z1, x_center - 0.50);
            assert!(
                px_border[0] <= 2,
                "3-zone emissive_texture {label} black border must stay <= 2 (m10 kill), got {px_border:?}"
            );
            assert!(
                (89..=97).contains(&px_mid[0]),
                "3-zone emissive_texture {label} [128,128,128] @ intensity=0.5 must decode sRGB -> 93±4 (<< 137 linear upload, m22 kill), got {px_mid:?}"
            );
        }

        let mut look_g0 = mk_look(false);
        look_g0.lights.intensity = 0.0;
        z_res.insert(look_g0);
        let (_, _, _, out_z0, _) = render_external(&mut renderer, &z_world, &z_res, out_size, true);
        for (label, x_center) in [
            ("Pbr", -1.20f32),
            ("StylizedBanded", 0.10f32),
            ("unlit", 1.40f32),
        ] {
            assert_eq!(
                sample_z(&out_z0, x_center),
                [0, 0, 0, 255],
                "g = 0.0 must extinguish {label} 3D emissive core to exact black"
            );
        }

        // #2175 #2 / #2176 #2 (`g = 0.5` emissive linear-scaling pin killing quadratic `e * g * g`!):
        // Standalone untextured `unlit: true` quad (`base_color: Color::BLACK`, `emissive: Color::WHITE`,
        // `emissive_intensity: 0.5`) at `LookSettings::lights.intensity = 0.5` (`bloom.enabled = false`):
        // True linear `e_3d = emissive_linear * g = 0.5 * 0.5 = 0.25` -> `137 ± 3` sRGB byte,
        // whereas quadratic `e * g * g = 0.125` gives `~99` sRGB byte and unscaled `e = 0.5` gives `~188`!
        let mut g05_assets = z_res.remove::<AssetServer>().unwrap();
        let g05_quad = g05_assets.insert(single_sided_plus_z_quad(0.60, 0.60));
        let g05_mat = g05_assets.insert(StandardMaterial3d {
            base_color: Color::BLACK,
            emissive: Color::WHITE,
            emissive_intensity: 0.5,
            unlit: true,
            ..StandardMaterial3d::default()
        });
        let mut g05_world = World::new();
        g05_world.spawn((cam.clone(), cam_tf));
        g05_world.spawn((Transform::IDENTITY, Mesh3d::single(g05_quad, g05_mat)));
        let mut g05_res = Resources::new();
        g05_res.insert(viewport_for(logical_size, Color::BLACK));
        g05_res.insert(g05_assets);
        let mut look_g05 = mk_look(false);
        look_g05.lights.intensity = 0.5;
        g05_res.insert(look_g05);
        let (_, _, _, out_g05, _) =
            render_external(&mut renderer, &g05_world, &g05_res, out_size, true);
        let (px0, py0) = world_to_pixel(Vec3::ZERO, &cam, &cam_tf, out_size).unwrap();
        let px_g05 = pixel_at(&out_g05, out_size.x, px0, py0);
        assert!(
            (134..=140).contains(&px_g05[0])
                && (134..=140).contains(&px_g05[1])
                && (134..=140).contains(&px_g05[2])
                && (luma_linear(px_g05) - 0.25).abs() < 0.015,
            "g = 0.5 * emissive_intensity = 0.5 must yield linear 0.25 -> sRGB 137±3 (vs ~99 for e*g*g): got {px_g05:?} luma={:.4}",
            luma_linear(px_g05)
        );
    }
}

// ---------------------------------------------------------------------------
// 5. `STRICT` Pinned `M5` Golden, 3-Panel Visual Proof Strip (`M5_PROOF_PNG`),
//    2D Post-Stack (`PostLights`+`PostBloom`+`PostFog`) Recovery, & 5-Digest 2D Off-Pin
// ---------------------------------------------------------------------------

fn build_m5_golden_courtyard() -> (ViewportConfig, World, Resources, Camera3d, Transform, UVec2) {
    let vp_size = UVec2::new(320, 180);
    let vp = viewport_for(vp_size, Color::from_rgba8(14, 18, 28, 255));

    let mut assets = AssetServer::new("");

    // 1. Procedural ashlar plaza stone albedo + tangent-space bevelled mortar normal map (`64x64`):
    let mut plaza_rgba = vec![0u8; 64 * 64 * 4];
    let mut plaza_nm = vec![0u8; 64 * 64 * 4];
    for y in 0..64u32 {
        for x in 0..64u32 {
            let tx = x % 8;
            let ty = y % 8;
            let checker = ((x / 8) + (y / 8)) % 2 == 0;
            let mortar = tx == 0 || ty == 0;
            let c = if mortar {
                [98, 94, 88, 255]
            } else if checker {
                [182, 174, 160, 255]
            } else {
                [148, 142, 132, 255]
            };
            let nx: f32 = if tx == 1 {
                -0.55
            } else if tx == 7 {
                0.55
            } else {
                0.0
            };
            let ny: f32 = if ty == 1 {
                0.55
            } else if ty == 7 {
                -0.55
            } else {
                0.0
            };
            let nz = (1.0f32 - nx * nx - ny * ny).max(0.2).sqrt();
            let enc = [
                ((nx * 0.5 + 0.5) * 255.0).round() as u8,
                ((ny * 0.5 + 0.5) * 255.0).round() as u8,
                ((nz * 0.5 + 0.5) * 255.0).round() as u8,
                255,
            ];
            let i = ((y * 64 + x) * 4) as usize;
            plaza_rgba[i..i + 4].copy_from_slice(&c);
            plaza_nm[i..i + 4].copy_from_slice(&enc);
        }
    }
    let plaza_tex = assets.insert(ImageAsset {
        width: 64,
        height: 64,
        rgba8: plaza_rgba,
    });
    let plaza_normal_tex = assets.insert(ImageAsset {
        width: 64,
        height: 64,
        rgba8: plaza_nm,
    });

    // 2. Fluted vertical stone relief normal map (`32x32`) for PBR & mirrored StylizedBanded wings:
    let mut flute_nm = vec![0u8; 32 * 32 * 4];
    for y in 0..32u32 {
        for x in 0..32u32 {
            let phase = (x % 8) as f32 / 8.0 * std::f32::consts::TAU;
            let nx = 0.60 * phase.sin();
            let ny = 0.12 * ((y % 8) as f32 / 8.0 * std::f32::consts::TAU).cos();
            let nz = (1.0 - nx * nx - ny * ny).max(0.2).sqrt();
            let i = ((y * 32 + x) * 4) as usize;
            flute_nm[i..i + 4].copy_from_slice(&[
                ((nx * 0.5 + 0.5) * 255.0).round() as u8,
                ((ny * 0.5 + 0.5) * 255.0).round() as u8,
                ((nz * 0.5 + 0.5) * 255.0).round() as u8,
                255,
            ]);
        }
    }
    let flute_normal_tex = assets.insert(ImageAsset {
        width: 32,
        height: 32,
        rgba8: flute_nm,
    });

    // 3. Emissive lantern radial core texture (`16x16`):
    let mut lantern_em = vec![0u8; 16 * 16 * 4];
    for y in 0..16u32 {
        for x in 0..16u32 {
            let dx = (x as f32 + 0.5 - 8.0) / 8.0;
            let dy = (y as f32 + 0.5 - 8.0) / 8.0;
            let w = (1.0 - (dx * dx + dy * dy).sqrt()).clamp(0.15, 1.0);
            let i = ((y * 16 + x) * 4) as usize;
            lantern_em[i..i + 4].copy_from_slice(&[
                (255.0 * w) as u8,
                (224.0 * w) as u8,
                (148.0 * w) as u8,
                255,
            ]);
        }
    }
    let lantern_em_tex = assets.insert(ImageAsset {
        width: 16,
        height: 16,
        rgba8: lantern_em,
    });

    let floor_mesh = assets.insert(plane(Vec2::new(12.0, 9.0)));
    let plinth_mesh = assets.insert(box_mesh(Vec3::new(1.35, 0.42, 1.35)));
    let column_mesh = assets.insert(cylinder(0.24, 1.85, 20));
    let sphere_mesh = assets.insert(uv_sphere(0.56, 28, 18));
    let arch_mesh = assets.insert(torus(0.95, 0.20, 28, 14));
    let fin_mesh = assets.insert(box_mesh(Vec3::new(0.30, 1.10, 0.72)));
    let shrine_mesh = assets.insert(box_mesh(Vec3::new(1.05, 0.88, 0.18)));
    let lantern_mesh = assets.insert(uv_sphere(0.17, 16, 12));

    let mut floor_mat_asset =
        StandardMaterial3d::pbr(Color::WHITE, 0.74).with_normal_map(plaza_normal_tex, 0.90);
    floor_mat_asset.base_color_texture = Some(plaza_tex);
    floor_mat_asset.uv_scale = Vec2::splat(3.5);
    let floor_mat = assets.insert(floor_mat_asset);

    let stone_col = Color::from_rgba8(208, 194, 176, 255);
    let copper_col = Color::from_rgba8(224, 148, 90, 255);
    let azure_col = Color::from_rgba8(112, 164, 206, 255);

    let pbr_stone = assets.insert(
        StandardMaterial3d::pbr(stone_col, 0.52).with_normal_map(flute_normal_tex.clone(), 0.85),
    );
    let sty_stone = assets.insert(
        StandardMaterial3d::stylized_banded(stone_col, 3, 0.40, 0.20)
            .with_normal_map(flute_normal_tex, 0.85),
    );
    let pbr_orb = assets.insert(StandardMaterial3d::metal(copper_col, 0.38, 0.24));
    let sty_orb = assets.insert(StandardMaterial3d::stylized_banded(
        copper_col, 4, 0.35, 0.38,
    ));
    let pbr_arch = assets.insert(StandardMaterial3d::pbr(azure_col, 0.40));
    let sty_arch = assets.insert(StandardMaterial3d::stylized_banded(
        azure_col, 3, 0.38, 0.28,
    ));
    let dark_shrine_mat = assets.insert(StandardMaterial3d::pbr(
        Color::from_rgba8(20, 22, 30, 255),
        0.92,
    ));
    let lantern_core_mat =
        assets.insert(
            StandardMaterial3d::pbr(Color::from_rgba8(60, 44, 24, 255), 0.40)
                .with_emissive_texture(lantern_em_tex, Color::from_rgba8(255, 232, 172, 255), 4.2),
        );

    // Dusk/golden-low sun so directional shadows AND warm local courtyard lanterns both pop crisply:
    let sun = DirectionalLight::from_angles(118.0, 26.0)
        .with_color(Vec3::new(1.0, 0.72, 0.46))
        .with_intensity(0.62);
    let sky = SkyLight::new(Vec3::new(0.14, 0.20, 0.38), Vec3::new(0.08, 0.07, 0.08))
        .with_intensity(0.42);
    let ref_sun = DirectionalLight::from_angles(135.0, 48.0).with_intensity(0.95);
    let light_ref = LightReference::new(&ref_sun, sky);

    let cam = Camera3d {
        projection: Projection3d::Perspective {
            fov_y_radians: 44.0f32.to_radians(),
            near: 0.1,
            far: 60.0,
        },
        sky_mode: SkyMode3d::ProceduralAtmosphere,
        exposure: 1.05,
        ..Camera3d::default()
    };
    let cam_tf = transform_looking_at(
        Vec3::new(0.0, 3.05, 6.00),
        Vec3::new(0.0, 0.85, 0.0),
        Vec3::Y,
    );

    let mut world = World::new();
    world.spawn((cam.clone(), cam_tf));
    world.spawn((sun,));
    let mut floor_m3d = Mesh3d::single(floor_mesh, floor_mat);
    floor_m3d.cast_shadows = false;
    world.spawn((Transform::IDENTITY, floor_m3d));

    for (arch_x, arch_mat) in [(-0.95f32, pbr_arch), (0.95f32, sty_arch)] {
        world.spawn((
            Transform {
                position: Vec3::new(arch_x, 1.32, -1.35),
                rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                scale: Vec3::splat(0.72),
            },
            Mesh3d::single(arch_mesh.clone(), arch_mat),
        ));
    }

    for (side_x, stone, orb, mirror) in [
        (-1.75f32, pbr_stone, pbr_orb, false),
        (1.75f32, sty_stone, sty_orb, true),
    ] {
        world.spawn((
            Transform::from_xyz(side_x, 0.21, 0.15),
            Mesh3d::single(plinth_mesh.clone(), stone.clone()),
        ));
        world.spawn((
            Transform::from_xyz(side_x, 0.98, 0.15),
            Mesh3d::single(sphere_mesh.clone(), orb),
        ));
        world.spawn((
            Transform::from_xyz(side_x * 1.38, 0.925, -0.95),
            Mesh3d::single(column_mesh.clone(), stone.clone()),
        ));
        world.spawn((
            Transform {
                position: Vec3::new(side_x * 0.56, 0.55, 0.82),
                rotation: Quat::from_rotation_y(if mirror { -0.35 } else { 0.35 }),
                scale: if mirror {
                    Vec3::new(-1.0, 1.0, 1.0)
                } else {
                    Vec3::ONE
                },
            },
            Mesh3d::single(fin_mesh.clone(), stone),
        ));
    }

    // Dark basalt rear beacon shrine + 5 glowing emissive lantern cores (`cast_shadows = false`):
    let mut shrine_m3d = Mesh3d::single(shrine_mesh, dark_shrine_mat);
    shrine_m3d.cast_shadows = false;
    world.spawn((Transform::from_xyz(0.0, 2.22, -1.72), shrine_m3d));

    for lantern_pos in [
        Vec3::new(0.0, 2.22, -1.52),
        Vec3::new(-2.35, 0.44, 1.45),
        Vec3::new(2.35, 0.44, 1.45),
        Vec3::new(-1.40, 0.42, -1.50),
        Vec3::new(1.40, 0.42, -1.50),
    ] {
        let mut core_m3d = Mesh3d::single(lantern_mesh.clone(), lantern_core_mat.clone());
        core_m3d.cast_shadows = false;
        world.spawn((
            Transform::from_xyz(lantern_pos.x, lantern_pos.y, lantern_pos.z),
            core_m3d,
        ));
    }

    // 4 warm `PointLight2d + LightHeight` lanterns + 1 central overhead `SpotLight`:
    for (pos, radius_m, intensity) in [
        (Vec3::new(-2.35, 0.44, 1.45), 1.85f32, 1.55f32),
        (Vec3::new(2.35, 0.44, 1.45), 1.85f32, 1.55f32),
        (Vec3::new(-1.40, 0.42, -1.50), 1.75f32, 1.35f32),
        (Vec3::new(1.40, 0.42, -1.50), 1.75f32, 1.35f32),
    ] {
        let (tf, lh) = yup_meters_to_ground_light(pos, PixelsPerMeter::DEFAULT);
        world.spawn((
            tf,
            lh,
            PointLight2d::new(
                Color::from_rgba8(255, 178, 84, 255),
                radius_m * PixelsPerMeter::DEFAULT.as_f32(),
            )
            .with_intensity(intensity)
            .with_bands(4),
        ));
    }
    let (spot_tf, spot_lh) =
        yup_meters_to_ground_light(Vec3::new(0.0, 2.05, 0.10), PixelsPerMeter::DEFAULT);
    let mut center_spot = SpotLight::new(
        Color::from_rgba8(255, 216, 136, 255),
        2.80 * PixelsPerMeter::DEFAULT.as_f32(),
        world_space::yup_to_xyh(Vec3::NEG_Y),
    );
    center_spot.inner_deg = 15.0;
    center_spot.outer_deg = 30.0;
    center_spot.intensity = 1.40;
    center_spot.bands = 4;
    world.spawn((spot_tf, spot_lh, center_spot));

    let mut res = Resources::new();
    res.insert(vp.clone());
    res.insert(assets);
    res.insert(sky);
    res.insert(light_ref);
    res.insert(
        DirectionalShadowSettings3d::two_cascades()
            .with_resolution(512)
            .with_max_distance(22.0),
    );
    (vp, world, res, cam, cam_tf, vp_size)
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn gpu_m5_strict_golden_visual_proof_strip_and_2d_post_stack_round_trip() {
    let (gpu, adapter_info) = gpu_with_info();
    let enforce_pinned_sha = resolve_pinned_sha256_policy_from_env(&adapter_info);

    let (vp_3d, world_3d, mut res_3d, cam_3d, cam_tf_3d, size_3d) = build_m5_golden_courtyard();
    let mut renderer = Renderer::new(gpu, None, &vp_3d);

    // 0) Pre-3D 2D Post-Stack (`PostLights` + `PostBloom` + `PostFog`) baseline on the SAME `Renderer`:
    let build_2d_post_fixture = |post_on: bool| -> (World, Resources, UVec2) {
        let out_2d = UVec2::new(128, 72);
        let (vp_2d, mut w_2d, mut r_2d) = build_canonical_2d_fixture();
        let mut assets = r_2d.remove::<AssetServer>().unwrap();
        let beacon_2d = assets.insert(ImageAsset::solid(6, 6, [255, 250, 230, 255]));
        w_2d.spawn((
            Sprite::new(beacon_2d),
            Transform::from_xy(10.0, 8.0),
            RenderLayer::ACTORS,
        ));
        w_2d.spawn((
            Transform::from_xy(32.0, 18.0),
            PointLight2d::new(Color::from_rgba8(255, 190, 90, 255), 22.0).with_intensity(0.75),
        ));
        r_2d.insert(assets);
        r_2d.insert(vp_2d);
        r_2d.insert(LookSettings {
            quality: LookQuality::High,
            lights: LightSettings {
                enabled: post_on,
                intensity: 1.0,
            },
            bloom: BloomSettings {
                enabled: post_on,
                threshold: 0.72,
                intensity: 0.45,
                levels: 2,
                ..BloomSettings::default()
            },
            fog: FogSettings {
                enabled: post_on,
                color: Color::from_rgba8(160, 190, 220, 255),
                opacity: 0.25,
                ..FogSettings::default()
            },
            ..LookSettings::default()
        });
        (w_2d, r_2d, out_2d)
    };
    let (w2d_plain, r2d_plain, out_2d_sz) = build_2d_post_fixture(false);
    let (_, _, _, out_2d_plain_pre, has_3d_plain) =
        render_external(&mut renderer, &w2d_plain, &r2d_plain, out_2d_sz, true);
    assert!(!has_3d_plain);

    let (w2d_post, r2d_post, _) = build_2d_post_fixture(true);
    let (_, _, _, out_2d_post_pre, has_3d_post_pre) =
        render_external(&mut renderer, &w2d_post, &r2d_post, out_2d_sz, true);
    assert!(!has_3d_post_pre);
    assert_ne!(
        out_2d_post_pre, out_2d_plain_pre,
        "2D PostLights + PostBloom + PostFog must visibly affect pure-2D frames"
    );
    let pre_2d_post_sha = sha256_hex(&out_2d_post_pre);

    // 1) Render all 3 `M5` progression panels (`320x180` each):
    let mk_m5_look = |lamp_scale: f32, bloom_enabled: bool| LookSettings {
        quality: LookQuality::High,
        lighting: LightingSettings {
            enabled: true,
            ..LightingSettings::default()
        },
        // Keep 2D `lights.enabled = true` and `fog.enabled = true` so the golden itself verifies
        // Route A2 suppresses 2D `PostLights` discs & 2D `PostFog` plane bleed!
        lights: LightSettings {
            enabled: true,
            intensity: lamp_scale,
        },
        fog: FogSettings {
            enabled: true,
            color: Color::from_rgba8(80, 240, 120, 255),
            opacity: 0.45,
            ..FogSettings::default()
        },
        bloom: BloomSettings {
            enabled: bloom_enabled,
            threshold: 0.72,
            intensity: 0.75,
            levels: 3,
            ..BloomSettings::default()
        },
        ..LookSettings::default()
    };

    // Panel 1: Sun + Shadows + Normal Maps Only (`g = 0.0`, `Bloom Off`)
    res_3d.insert(mk_m5_look(0.0, false));
    let (_, s3d_p1, _, rgba_p1, _) =
        render_external(&mut renderer, &world_3d, &res_3d, size_3d, true);
    assert_eq!(s3d_p1.local_lights, 5);
    assert_eq!(s3d_p1.shadow_passes, 2);

    // Panel 2: + Local `PointLight2d`/`SpotLight` Lamps (`g = 1.0`, `Bloom Off`)
    res_3d.insert(mk_m5_look(1.0, false));
    let (_, s3d_p2, _, rgba_p2, _) =
        render_external(&mut renderer, &world_3d, &res_3d, size_3d, true);
    assert_eq!(s3d_p2.local_lights, 5);

    // Panel 3 (`STRICT` `M5` Golden): + Emissive `PostBloom` (`g = 1.0`, `Bloom On`)
    res_3d.insert(mk_m5_look(1.0, true));
    let (_, s3d_p3, _, rgba_p3, _) =
        render_external(&mut renderer, &world_3d, &res_3d, size_3d, true);
    assert_eq!(s3d_p3.local_lights, 5);
    assert_eq!(s3d_p3.shadow_passes, 2);

    // Verify Panel 1 -> Panel 2 local-lamp illumination across left PBR, center SpotLight, & right StylizedBanded:
    for (probe_pos, label) in [
        (Vec3::new(-2.35, 0.0, 1.72), "left_pbr_lantern_pool"),
        (Vec3::new(0.0, 0.0, 0.10), "center_spotlight_pool"),
        (Vec3::new(2.35, 0.0, 1.72), "right_stylized_lantern_pool"),
    ] {
        let (px, py) = world_to_pixel(probe_pos, &cam_3d, &cam_tf_3d, size_3d).unwrap();
        let l1 = luma_linear(pixel_at(&rgba_p1, size_3d.x, px, py));
        let l2 = luma_linear(pixel_at(&rgba_p2, size_3d.x, px, py));
        assert!(
            l2 > l1 + 0.05,
            "{label} must brighten when local lamps activate (p1={l1:.4} -> p2={l2:.4})"
        );
    }

    // Verify Panel 2 -> Panel 3 Kawase `PostBloom` halo on the dark basalt shrine flanking `(0, 2.22, -1.52)`:
    let p_shrine_halo =
        world_to_pixel(Vec3::new(-0.26, 2.22, -1.62), &cam_3d, &cam_tf_3d, size_3d).unwrap();
    let px_halo_p2 = pixel_at(&rgba_p2, size_3d.x, p_shrine_halo.0, p_shrine_halo.1);
    let px_halo_p3 = pixel_at(&rgba_p3, size_3d.x, p_shrine_halo.0, p_shrine_halo.1);
    let l_halo_p2 = luma_linear(px_halo_p2);
    let l_halo_p3 = luma_linear(px_halo_p3);
    assert!(
        px_halo_p3[0] >= px_halo_p2[0].saturating_add(8) && l_halo_p3 > l_halo_p2 + 0.002,
        "Dark basalt shrine halo must brighten under emissive PostBloom (p2={px_halo_p2:?}/{l_halo_p2:.4} -> p3={px_halo_p3:?}/{l_halo_p3:.4})"
    );

    if let Ok(strip_path) = std::env::var("M5_PROOF_PNG")
        && !strip_path.trim().is_empty()
    {
        // Render 3 native `640x360` (`2x` upscale of `320x180` SceneTarget -> crisp native-res
        // `PostBloom` on `PostTarget`) panels separated by `4 px` `[12, 15, 22, 255]` dividers
        // (`1928x360`, matching `M3_PROOF_PNG` & `M4_PROOF_PNG`):
        let strip_panel_sz = UVec2::new(640, 360);
        res_3d.insert(mk_m5_look(0.0, false));
        let (_, _, _, sp1, _) =
            render_external(&mut renderer, &world_3d, &res_3d, strip_panel_sz, true);
        res_3d.insert(mk_m5_look(1.0, false));
        let (_, _, _, sp2, _) =
            render_external(&mut renderer, &world_3d, &res_3d, strip_panel_sz, true);
        res_3d.insert(mk_m5_look(1.0, true));
        let (_, _, _, sp3, _) =
            render_external(&mut renderer, &world_3d, &res_3d, strip_panel_sz, true);

        let panels = [&sp1, &sp2, &sp3];
        let (pw, ph, gap) = (640usize, 360usize, 4usize);
        let total_w = pw * 3 + gap * 2;
        let mut strip = vec![0u8; total_w * ph * 4];
        for px in strip.as_chunks_mut::<4>().0 {
            *px = [12, 15, 22, 255];
        }
        for (pi, panel) in panels.iter().enumerate() {
            let x_off = pi * (pw + gap);
            for y in 0..ph {
                let src_start = y * pw * 4;
                let dst_start = (y * total_w + x_off) * 4;
                strip[dst_start..dst_start + pw * 4]
                    .copy_from_slice(&panel[src_start..src_start + pw * 4]);
            }
        }
        let png = encode_rgba8_png(total_w as u32, ph as u32, &strip);
        let backend_tag = match adapter_info.backend {
            wgpu::Backend::Vulkan => "vulkan",
            wgpu::Backend::Gl => "gl",
            other => panic!("unexpected GPU backend {other:?}"),
        };
        std::fs::write(&strip_path, &png).expect("write M5_PROOF_PNG");
        println!(
            "[gpu_3d_m5] wrote 3-panel M5 proof strip {} (backend={}, {}x{}, {} bytes)",
            strip_path,
            backend_tag,
            total_w,
            ph,
            png.len()
        );
    }

    let m5_sha = sha256_hex(&rgba_p3);
    let expected_m5_sha = match adapter_info.backend {
        wgpu::Backend::Gl => EXPECTED_3D_M5_GL_SHA256,
        _ => EXPECTED_3D_M5_VULKAN_SHA256,
    };
    if enforce_pinned_sha {
        assert_eq!(
            m5_sha, expected_m5_sha,
            "M5 3D golden SHA-256 drifted on {:?}: got {m5_sha}, expected {expected_m5_sha}",
            adapter_info.backend
        );
        println!(
            "[gpu_3d_m5] STRICT 3D M5 golden SHA-256 verified on pinned driver: backend={:?} name={:?} m5_3d_output_sha256={}",
            adapter_info.backend, adapter_info.name, m5_sha
        );
    } else {
        println!(
            "{}",
            format_unpinned_3d_m5_sha256_skip_banner(
                "gpu_3d_m5",
                &adapter_info,
                &m5_sha,
                "M5 local-light, normal-map & emissive PostBloom invariants verified",
            )
        );
    }

    // 2) Post-3D 2D Post-Stack (`PostLights` + `PostBloom` + `PostFog`) byte-identical recovery:
    let (_, s3d_after_post2d, _, out_2d_post_after, has_3d_post_after) =
        render_external(&mut renderer, &w2d_post, &r2d_post, out_2d_sz, true);
    assert!(!has_3d_post_after);
    assert_eq!(s3d_after_post2d, RenderStats3d::default());
    assert!(!renderer.has_resident_shadow_atlas_3d());
    assert!(renderer.shadow_bind_group_uses_fallback_3d());
    assert_eq!(
        sha256_hex(&out_2d_post_after),
        pre_2d_post_sha,
        "2D PostLights + PostBloom + PostFog output must recover bit-identically after M5 3D frames"
    );

    // 3) Full 5-digest two-frame (`canonical_d1` + `frac_d2`) 2D off-pin round-trip byte-identity:
    {
        let (vp1, w1, mut r1) = build_canonical_2d_fixture();
        r1.insert(vp1);
        let (_, s3d_2d1, scene1, out1, has3d_1) = render_external_fmt(
            &mut renderer,
            &w1,
            &r1,
            UVec2::new(128, 72),
            wgpu::TextureFormat::Rgba8Unorm,
            true,
        );
        assert!(!has3d_1);
        assert_eq!(s3d_2d1, RenderStats3d::default());
        assert_conformant_canonical_2d_frame(&scene1, &out1);
        let s1_sha = sha256_hex(&scene1);
        let o1_sha = sha256_hex(&out1);
        if enforce_pinned_sha {
            assert_eq!(s1_sha, EXPECTED_2D_SCENE_SHA256);
            assert_eq!(o1_sha, EXPECTED_2D_OUTPUT_SHA256);
            println!(
                "[gpu_3d_m5] STRICT SHA-256 verified on pinned driver: frame=canonical_d1 backend={:?} name={:?} scene_sha256={} output_sha256={}",
                adapter_info.backend, adapter_info.name, s1_sha, o1_sha
            );
        } else {
            println!(
                "{}",
                format_unpinned_2d_sha256_skip_banner(
                    "gpu_3d_m5",
                    &adapter_info,
                    true,
                    &s1_sha,
                    &o1_sha,
                    "2D canonical round-trip invariants verified",
                )
            );
        }

        let (vp2, w2, mut r2) = build_fractional_density2_2d_fixture();
        r2.insert(vp2);
        let (st_int, _, scene2, int_out2, has3d_2) = render_external_fmt(
            &mut renderer,
            &w2,
            &r2,
            FRAC_D2_INT_OUTPUT_SIZE,
            wgpu::TextureFormat::Rgba8Unorm,
            true,
        );
        assert!(!has3d_2);
        assert_eq!(st_int.shift, FRAC_D2_EXPECTED_SHIFT);
        let (_, _, _, filt_out2, _) = render_external_fmt(
            &mut renderer,
            &w2,
            &r2,
            FRAC_D2_FILT_OUTPUT_SIZE,
            wgpu::TextureFormat::Rgba8Unorm,
            true,
        );
        assert_conformant_fractional_density2_2d_frame(&scene2, &int_out2, &filt_out2);
        let s2_sha = sha256_hex(&scene2);
        let io2_sha = sha256_hex(&int_out2);
        let fo2_sha = sha256_hex(&filt_out2);
        if enforce_pinned_sha {
            assert_eq!(s2_sha, EXPECTED_2D_FRAC_D2_SCENE_SHA256);
            assert_eq!(io2_sha, EXPECTED_2D_FRAC_D2_OUTPUT_SHA256);
            assert_eq!(fo2_sha, EXPECTED_2D_FRAC_D2_FILT_OUTPUT_SHA256);
            println!(
                "[gpu_3d_m5] STRICT SHA-256 verified on pinned driver: frame=frac_d2 backend={:?} name={:?} scene_sha256={} output_sha256={} filt_output_sha256={}",
                adapter_info.backend, adapter_info.name, s2_sha, io2_sha, fo2_sha
            );
        } else {
            println!(
                "{}",
                format_unpinned_2d_frac_d2_sha256_skip_banner(
                    "gpu_3d_m5",
                    &adapter_info,
                    true,
                    (&s2_sha, &io2_sha, &fo2_sha),
                    "2D frac_d2 round-trip invariants verified",
                )
            );
        }
    }
}
