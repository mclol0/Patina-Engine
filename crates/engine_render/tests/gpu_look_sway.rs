//! GPU readback test for foliage sway whole-texel row shear (`T-135` M4).
#![cfg(not(target_arch = "wasm32"))]

use engine_assets::{AssetServer, ImageAsset};
use engine_core::{Color, Resources, ScalingMode, Transform, ViewportConfig, World};
use engine_render::{
    Camera2d, ExternalTarget, ExtractedLook, FrameGlobals, GpuContext, LookQuality, LookSettings,
    RenderSettings, RenderTarget, Renderer, Sprite, SpriteSway, WindSettings, extract_sprites,
    read_texture_rgba8, sway_row_shift_texels,
};
use glam::{UVec2, Vec2};

type Rgba = [u8; 4];

const LOGICAL: UVec2 = UVec2::new(64, 36);
const CAMERA: Vec2 = Vec2::new(32.0, 18.0);
const CLEAR: Rgba = [10, 20, 30, 255];

fn src_color(c: u32, r: u32) -> Rgba {
    [(40 + 50 * c) as u8, (30 + 25 * r) as u8, 200, 255]
}

fn striped_image(w: u32, h: u32) -> ImageAsset {
    let mut rgba8 = Vec::with_capacity((w * h * 4) as usize);
    for r in 0..h {
        for c in 0..w {
            rgba8.extend_from_slice(&src_color(c, r));
        }
    }
    ImageAsset {
        width: w,
        height: h,
        rgba8,
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn sway_shears_whole_texel_rows_and_pins_the_foot() {
    let gpu = pollster::block_on(GpuContext::new_headless(&RenderSettings::default()))
        .expect("a GPU adapter is required for ENGINE_GPU_TESTS");
    let info = gpu.adapter.get_info();
    eprintln!("gpu_look_sway on {:?}: {}", info.backend, info.name);

    let vp = ViewportConfig {
        internal_size: LOGICAL,
        scaling_mode: ScalingMode::Letterbox,
        clear_color: Color::from_rgba8(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]),
        ..ViewportConfig::default()
    };

    let mut assets = AssetServer::new("");
    let img4 = assets.insert(striped_image(4, 8));
    let img5 = assets.insert(striped_image(5, 8));

    let mut world = World::new();
    world.spawn((Camera2d::new(CAMERA),));
    // A: 4x8 at (10, 20) amp 1
    world.spawn((
        Sprite::new(img4.clone()).with_pivot(Vec2::new(2.0, 8.0)),
        Transform::from_xy(10.0, 20.0),
        SpriteSway::new(1.0),
    ));
    // B: 4x8 at (24, 20) amp 2
    world.spawn((
        Sprite::new(img4.clone()).with_pivot(Vec2::new(2.0, 8.0)),
        Transform::from_xy(24.0, 20.0),
        SpriteSway::new(2.0),
    ));
    // C: 4x8 at (38, 20) no sway
    world.spawn((
        Sprite::new(img4).with_pivot(Vec2::new(2.0, 8.0)),
        Transform::from_xy(38.0, 20.0),
    ));
    // D: 5x8 at (52, 20) pivot (2.5, 8), flip_x, amp 1
    let mut spr_d = Sprite::new(img5).with_pivot(Vec2::new(2.5, 8.0));
    spr_d.flip_x = true;
    world.spawn((spr_d, Transform::from_xy(52.0, 20.0), SpriteSway::new(1.0)));

    let mut res = Resources::new();
    res.insert(assets);
    res.insert(vp.clone());

    let mut renderer = Renderer::new(gpu, None, &vp);
    let out_tex = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("test_sway_output"),
            size: wgpu::Extent3d {
                width: LOGICAL.x,
                height: LOGICAL.y,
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
        size: LOGICAL,
        format: wgpu::TextureFormat::Rgba8Unorm,
    });

    for sign in [1i32, -1] {
        let mut render_world = Resources::new();
        render_world.insert(ExtractedLook {
            settings: LookSettings {
                quality: LookQuality::Low,
                wind: WindSettings {
                    enabled: true,
                    frequency: 1.0,
                    spatial_frequency: 0.0,
                },
                ..LookSettings::default()
            },
            globals: FrameGlobals {
                time: sign as f32 * std::f32::consts::FRAC_PI_2,
                ..FrameGlobals::default()
            },
            reduced_motion: false,
        });
        extract_sprites(&world, &res, &mut render_world);

        let stats = renderer.render_frame(&render_world, &res, &target);
        assert_eq!(stats.sprites.batches, 2, "sway must never split a batch");

        let width = LOGICAL.x + 2;
        let height = LOGICAL.y + 2;
        let mut expected = vec![CLEAR; (width * height) as usize];
        let specs = [
            (8i32, 4u32, sign, false), // A: ox=8, amp=1
            (22, 4, 2 * sign, false),  // B: ox=22, amp=2
            (36, 4, 0, false),         // C: ox=36, no sway
            (50, 5, sign, true),       // D: ox=50, amp=1, flip_x
        ];
        for (ox, w, d, flip) in specs {
            for r in 0..8u32 {
                let k = sway_row_shift_texels(r, 8, d);
                for c in 0..w {
                    let src_c = if flip { w - 1 - c } else { c };
                    let x = (1 + ox + k + c as i32) as u32;
                    let y = 13 + r;
                    expected[(y * width + x) as usize] = src_color(src_c, r);
                }
            }
        }

        let actual = read_texture_rgba8(renderer.gpu(), renderer.scene_target().color_texture())
            .expect("scene readback");
        for (i, (got, want)) in actual.as_chunks::<4>().0.iter().zip(&expected).enumerate() {
            let (x, y) = (i as u32 % width, i as u32 / width);
            assert_eq!(got, want, "sign={sign} texel ({x}, {y})");
        }
    }
}
