//! GPU readback tests: render known sprites and check exact pixels.
//!
//! Ignored by default because CI may have no GPU. Run with:
//! `ENGINE_GPU_TESTS=1 cargo test -p engine_render --test gpu_readback`
//! (add `WGPU_BACKEND=gl` to exercise the GL / WebGL2-style path on desktop).
#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;

use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::{Color, RenderLayer, Resources, ScalingMode, ViewportConfig};
use engine_render::{
    CompositePass, CompositeUniform, ExternalTarget, ExtractedCamera, ExtractedSprite,
    ExtractedSprites, ExtractedView, GpuContext, OutputPlan, RenderSettings, Renderer, SceneTarget,
    SceneView, SpriteBatcher, SpriteRect, SpriteSortKey, composite_sharp_bilinear_sample,
    composite_source_texel, encode_world_2d_pass, read_texture_rgba8, sub_pixel_shift,
};
use glam::{IVec2, Mat2, UVec2, Vec2, Vec3};

type Rgba = [u8; 4];

const CLEAR: Rgba = [10, 20, 30, 255];
const R: Rgba = [255, 0, 0, 255];
const G: Rgba = [0, 255, 0, 255];
const B: Rgba = [0, 0, 255, 255];
const W: Rgba = [255, 255, 255, 255];
const T: Rgba = [0, 0, 0, 0];
const Y: Rgba = [255, 255, 0, 255];
const MAGENTA: Rgba = [255, 0, 255, 255];
const CYAN: Rgba = [0, 255, 255, 255];
const ORANGE: Rgba = [255, 128, 0, 255];

/// The 640x360 art frame (ENGINE_REQUESTS #25).
const LOGICAL: UVec2 = UVec2::new(640, 360);
/// Camera centre (320.5, 180.25): view top-left = (0.5, 0.25) texels -> origin (0, 0),
/// frac (0.5, 0.25).
const CAMERA: Vec2 = Vec2::new(320.5, 180.25);

fn gpu() -> GpuContext {
    let gpu = pollster::block_on(GpuContext::new_headless(&RenderSettings::default()))
        .expect("a GPU adapter is required for ENGINE_GPU_TESTS");
    let info = gpu.adapter.get_info();
    eprintln!("gpu_readback on {:?}: {}", info.backend, info.name);
    gpu
}

fn image(width: u32, height: u32, texels: &[Rgba]) -> ImageAsset {
    ImageAsset {
        width,
        height,
        rgba8: texels.iter().flatten().copied().collect(),
    }
}

fn sprite(
    image: &Handle<ImageAsset>,
    x: f32,
    y: f32,
    layer: RenderLayer,
    id: u64,
) -> ExtractedSprite {
    ExtractedSprite {
        image: image.clone(),
        source_rect: None,
        flip_x: false,
        flip_y: false,
        tint: Color::WHITE,
        pivot: Vec2::ZERO,
        palette: None,
        translation: Vec3::new(x, y, 0.0),
        linear: Mat2::IDENTITY,
        sort_key: SpriteSortKey::new(layer, None, y),
        stable_id: id,
    }
}

fn viewport() -> ViewportConfig {
    ViewportConfig {
        internal_size: LOGICAL,
        scaling_mode: ScalingMode::Letterbox,
        clear_color: Color::from_rgba8(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]),
        ..ViewportConfig::default()
    }
}

/// Test scene and the exact scene-target pixels it must produce.
fn scene(assets: &mut AssetServer) -> (Vec<ExtractedSprite>, HashMap<(u32, u32), Rgba>) {
    let atlas = assets.insert(image(3, 2, &[R, G, B, W, T, Y]));
    let white = assets.insert(image(2, 2, &[W; 4]));
    let magenta = assets.insert(image(2, 2, &[MAGENTA; 4]));
    let cyan = assets.insert(image(2, 2, &[CYAN; 4]));
    let green = assets.insert(image(1, 1, &[G]));

    // World (x, y) lands on target texel (x + 1, y + 1).
    let whole = sprite(&atlas, 1.0, 1.0, RenderLayer::ACTORS, 1);
    let mut flipped = sprite(&atlas, 9.0, 1.0, RenderLayer::ACTORS, 2);
    flipped.source_rect = Some(SpriteRect::new(1, 0, 2, 2)); // G B / T Y
    flipped.flip_x = true; // pivot (0,0) mirrors to (2,0): covers world x 7..9
    let mut orange = sprite(&white, 1.0, 5.0, RenderLayer::ACTORS, 3);
    orange.tint = Color::from_rgba8(255, 128, 0, 255);
    // Foot y 4 < 5: drawn below the orange sprite.
    let magenta_behind = sprite(&magenta, 2.0, 4.0, RenderLayer::ACTORS, 4);
    let cyan_overhead = sprite(&cyan, 8.0, 5.0, RenderLayer::OVERHEAD, 5); // layer beats y
    let magenta_low_layer = sprite(&magenta, 9.0, 6.0, RenderLayer::ACTORS, 6);
    let in_margin = sprite(&green, -1.0, 0.0, RenderLayer::ACTORS, 7); // target texel (0, 1)
    let off_screen = sprite(&green, 1000.0, 1000.0, RenderLayer::ACTORS, 8);

    // Deliberately NOT in draw order.
    let sprites = vec![
        orange,
        magenta_behind,
        cyan_overhead,
        magenta_low_layer,
        flipped,
        whole,
        in_margin,
        off_screen,
    ];

    let mut expected = HashMap::new();
    let mut put = |x: u32, y: u32, c: Rgba| {
        expected.insert((x, y), c);
    };
    put(2, 2, R);
    put(3, 2, G);
    put(4, 2, B);
    put(2, 3, W);
    put(4, 3, Y); // (3, 3) is transparent -> clear
    put(8, 2, B);
    put(9, 2, G);
    put(8, 3, Y); // (9, 3) is transparent -> clear
    for (x, y) in [(3, 5), (4, 5), (4, 6)] {
        put(x, y, MAGENTA);
    }
    for (x, y) in [(2, 6), (3, 6), (2, 7), (3, 7)] {
        put(x, y, ORANGE); // (3, 6) overlaps magenta: orange wins (larger foot y)
    }
    for (x, y) in [(10, 7), (11, 7), (10, 8), (11, 8)] {
        put(x, y, MAGENTA);
    }
    for (x, y) in [(9, 6), (10, 6), (9, 7), (10, 7)] {
        put(x, y, CYAN); // (10, 7) overlaps magenta: overhead layer wins
    }
    put(0, 1, G);
    (sprites, expected)
}

fn pixel(data: &[u8], width: u32, x: u32, y: u32) -> Rgba {
    let i = ((y * width + x) * 4) as usize;
    [data[i], data[i + 1], data[i + 2], data[i + 3]]
}

fn render_scene(gpu: &GpuContext) -> (SceneTarget, Vec<u8>, HashMap<(u32, u32), Rgba>) {
    let mut assets = AssetServer::new("");
    let (sprites, expected) = scene(&mut assets);
    let target = SceneTarget::new(&gpu.device, LOGICAL);
    let mut batcher = SpriteBatcher::new(gpu);
    let view = SceneView::new(CAMERA, 1, LOGICAL);
    assert_eq!(view.snap.texel_origin, IVec2::ZERO);

    let stats = batcher.prepare(gpu, &view, &sprites, &assets);
    assert_eq!(stats.submitted, 8);
    assert_eq!(stats.drawn, 7);
    assert_eq!(stats.culled, 1);
    // green | atlas x2 (merged) | magenta | white | magenta | cyan
    assert_eq!(stats.batches, 6);

    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    let draws = encode_world_2d_pass(&mut encoder, &target, &batcher, viewport().clear_color);
    assert_eq!(draws, 6);
    gpu.queue.submit(std::iter::once(encoder.finish()));
    let data = read_texture_rgba8(gpu, target.color_texture()).unwrap();
    (target, data, expected)
}

fn expected_composite(
    scene: &[u8],
    scene_width: u32,
    plan: &OutputPlan,
    shift: IVec2,
    bgra: bool,
) -> Vec<u8> {
    let size = plan.layout.surface_size;
    let mut out = Vec::with_capacity((size.x * size.y * 4) as usize);
    for y in 0..size.y as i32 {
        for x in 0..size.x as i32 {
            let mut c = match composite_source_texel(&plan.layout, shift, IVec2::new(x, y)) {
                Some(t) => pixel(scene, scene_width, t.x as u32, t.y as u32),
                None => CLEAR,
            };
            c[3] = 255;
            if bgra {
                c.swap(0, 2);
            }
            out.extend_from_slice(&c);
        }
    }
    out
}

fn output_texture(gpu: &GpuContext, size: UVec2, format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test_output"),
        size: wgpu::Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn assert_same(actual: &[u8], expected: &[u8], width: u32, label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}");
    for (i, (a, e)) in actual.chunks(4).zip(expected.chunks(4)).enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        assert_eq!(a, e, "{label}: pixel ({x}, {y})");
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn sprites_render_exact_pixels_into_scene_target() {
    let gpu = gpu();
    let (target, data, expected) = render_scene(&gpu);
    let size = target.size();
    assert_eq!(size, UVec2::new(642, 362));
    for y in 0..size.y {
        for x in 0..size.x {
            let want = expected.get(&(x, y)).copied().unwrap_or(CLEAR);
            assert_eq!(pixel(&data, size.x, x, y), want, "scene texel ({x}, {y})");
        }
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn composite_upscales_with_shift_bars_and_exact_srgb_output() {
    let gpu = gpu();
    let (target, scene, _) = render_scene(&gpu);
    // 1930x1090 -> x3 (1920x1080) with 5 px bars on every side.
    let out_size = UVec2::new(1930, 1090);
    for format in [
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Bgra8UnormSrgb,
    ] {
        let plan = OutputPlan::new(&viewport(), out_size, format, gpu.max_texture_dimension());
        assert_eq!(plan.layout.scale, 3);
        assert_eq!(plan.layout.dst_origin, IVec2::new(5, 5));
        let view = SceneView::new(CAMERA, 1, plan.layout.logical_size);
        let shift = sub_pixel_shift(view.snap.frac, plan.layout.scale);
        assert_eq!(shift, IVec2::new(2, 1));

        let output = output_texture(&gpu, out_size, format);
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let mut pass = CompositePass::new(&gpu.device, format);
        let clear = viewport().clear_color;
        let uniform = CompositeUniform::new(&plan.layout, shift, plan.srgb_output, clear);
        pass.prepare(
            &gpu.device,
            &gpu.queue,
            &target,
            &uniform,
            plan.clear_color(clear),
        );
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        pass.encode(&mut encoder, &output_view);
        gpu.queue.submit(std::iter::once(encoder.finish()));

        let actual = read_texture_rgba8(&gpu, &output).unwrap();
        let bgra = matches!(
            format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let expected = expected_composite(&scene, target.size().x, &plan, shift, bgra);
        assert_same(&actual, &expected, out_size.x, &format!("{format:?}"));
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn renderer_draws_into_external_srgb_target_sized_by_the_target() {
    let gpu = gpu();
    // Reference scene pixels from the building blocks.
    let (_, scene_pixels, _) = render_scene(&gpu);

    let mut assets = AssetServer::new("");
    let (sprites, _) = scene(&mut assets);
    let mut res = Resources::new();
    res.insert(assets);
    let mut render_world = Resources::new();
    render_world.insert(ExtractedSprites { sprites });
    render_world.insert(ExtractedView {
        camera: ExtractedCamera {
            position: CAMERA,
            zoom: 1,
        },
        viewport: viewport(),
    });

    let mut renderer = Renderer::new(gpu, None, &viewport());
    // An editor-style sRGB viewport texture: the x4 scale comes from its size, not a window.
    let size = UVec2::new(2570, 1450);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let texture = output_texture(renderer.gpu(), size, format);
    let target = ExternalTarget {
        view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
        size,
        format,
    };
    let stats = renderer.render_to_external(&render_world, &res, &target);
    assert!(stats.rendered);
    assert_eq!((stats.scale, stats.output_size), (4, size));
    assert_eq!(stats.sprites.drawn, 7);

    let plan = OutputPlan::new(
        &viewport(),
        size,
        format,
        renderer.gpu().max_texture_dimension(),
    );
    assert!(plan.srgb_output);
    let shift = IVec2::new(2, 1); // round(0.5 * 4), round(0.25 * 4)
    assert_eq!(stats.shift, shift);
    let actual = read_texture_rgba8(renderer.gpu(), &texture).unwrap();
    let expected = expected_composite(&scene_pixels, LOGICAL.x + 2, &plan, shift, false);
    assert_same(&actual, &expected, size.x, "external Rgba8UnormSrgb");
    let ui = renderer.ui_target().unwrap();
    assert_eq!((ui.scale, ui.logical_size), (4, UVec2::new(642, 362)));
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn composite_sharp_bilinear_960x540_and_capped_expand_1600x900() {
    let gpu = gpu();
    let cfg = ViewportConfig {
        internal_size: LOGICAL,
        scaling_mode: ScalingMode::Expand,
        min_view_size: Some(UVec2::new(568, 320)),
        max_view_size: Some(UVec2::new(880, 400)),
        sharp_upscale_below_scale: Some(2),
        clear_color: Color::from_rgba8(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]),
        ..ViewportConfig::default()
    };

    // Build a crisp vertical 2-colour seam at world x = 0..1 (red) and x = 1..2 (green).
    let mut assets = AssetServer::new("");
    let seam = assets.insert(image(2, 2, &[R, G, R, G]));
    let sprites = vec![sprite(&seam, 0.0, 0.0, RenderLayer::ACTORS, 1)];
    let mut res = Resources::new();
    res.insert(assets);
    let mut render_world = Resources::new();
    render_world.insert(ExtractedSprites { sprites });
    render_world.insert(ExtractedView {
        camera: ExtractedCamera {
            position: LOGICAL.as_vec2() * 0.5,
            zoom: 1,
        },
        viewport: cfg.clone(),
    });

    let mut renderer = Renderer::new(gpu, None, &cfg);

    // 1) 960x540 small browser window: 1.5x sharp-bilinear fill with UI scale = 1 (960x540).
    let small_size = UVec2::new(960, 540);
    for format in [
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ] {
        let texture = output_texture(renderer.gpu(), small_size, format);
        let target = ExternalTarget {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            size: small_size,
            format,
        };
        let stats = renderer.render_to_external(&render_world, &res, &target);
        assert!(stats.rendered);
        assert_eq!((stats.scale, stats.output_size), (1, small_size));
        let ui = renderer.ui_target().unwrap();
        assert_eq!((ui.scale, ui.logical_size), (1, small_size));

        let plan = OutputPlan::new(&cfg, small_size, format, 8192);
        assert!(plan.layout.is_fractional_upscale());
        assert_eq!(plan.layout.dst_origin, IVec2::ZERO);
        assert_eq!(plan.layout.dst_size, small_size);
        let (_, _, f0) = composite_sharp_bilinear_sample(&plan.layout, Vec2::ZERO, IVec2::ZERO)
            .expect("inside aperture");
        let (_, _, f1) =
            composite_sharp_bilinear_sample(&plan.layout, Vec2::ZERO, IVec2::new(1, 0))
                .expect("inside aperture");
        let (_, _, f2) =
            composite_sharp_bilinear_sample(&plan.layout, Vec2::ZERO, IVec2::new(2, 0))
                .expect("inside aperture");
        assert!((f0.x - 1.0).abs() < 1e-5);
        assert!((f1.x - 0.5).abs() < 1e-5);
        assert!(f2.x.abs() < 1e-5);

        let actual = read_texture_rgba8(renderer.gpu(), &texture).unwrap();
        // Pixel 0 is pure red, pixel 2 is pure green, pixel 1 is the anti-aliased 50/50 seam,
        // and the bottom-right corner (959, 539) is pure scene CLEAR (no unrendered border).
        assert_eq!(pixel(&actual, small_size.x, 0, 0), R, "{format:?} px 0");
        assert_eq!(pixel(&actual, small_size.x, 2, 0), G, "{format:?} px 2");
        let mid = pixel(&actual, small_size.x, 1, 0);
        assert!(
            mid[0] > 170 && mid[1] > 170 && mid[2] == 0,
            "{format:?} seam px 1 should blend R+G in linear light, got {mid:?}"
        );
        assert_eq!(
            pixel(&actual, small_size.x, 959, 539),
            CLEAR,
            "{format:?} bottom-right fills aperture"
        );
    }

    // 2) 1600x900: 2x capped Expand (800x400 -> 1600x800 with 50 px top/bottom clear bars), UI scale = 2 (800x450).
    let wide_size = UVec2::new(1600, 900);
    let texture = output_texture(
        renderer.gpu(),
        wide_size,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );
    let target = ExternalTarget {
        view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
        size: wide_size,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
    };
    let stats = renderer.render_to_external(&render_world, &res, &target);
    assert_eq!((stats.scale, stats.output_size), (2, wide_size));
    let ui = renderer.ui_target().unwrap();
    assert_eq!((ui.scale, ui.logical_size), (2, UVec2::new(800, 450)));
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn scene_density_2x_renders_hd_sprites_1_to_1_at_1280x720_and_downsamples_at_960x540() {
    let gpu = gpu();
    let cfg = ViewportConfig {
        internal_size: LOGICAL,
        scaling_mode: ScalingMode::Expand,
        min_view_size: Some(UVec2::new(568, 320)),
        max_view_size: Some(UVec2::new(880, 400)),
        sharp_upscale_below_scale: Some(2),
        scene_density: 2,
        clear_color: Color::from_rgba8(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]),
        ..ViewportConfig::default()
    };

    // A 2x2 HD sprite drawn with linear scale 0.5 covers 1x1 logical world unit = exact 2x2
    // physical pixels at 1280x720 (`1:1` native HD texels!).
    let mut assets = AssetServer::new("");
    let hd_quad = assets.insert(image(2, 2, &[R, G, B, Y]));
    let mut hd_sprite = sprite(&hd_quad, 0.0, 0.0, RenderLayer::ACTORS, 1);
    hd_sprite.linear = glam::Mat2::from_diagonal(Vec2::splat(0.5));
    // Also place a 1x1 sprite at bottom-right logical corner (639, 359) to prove 960x540 downsample
    // covers the entire 640x360 logical frame without cropping.
    const MAGENTA: Rgba = [255, 0, 255, 255];
    let corner_img = assets.insert(image(1, 1, &[MAGENTA]));
    let corner_sprite = sprite(&corner_img, 639.0, 359.0, RenderLayer::ACTORS, 2);

    let mut res = Resources::new();
    res.insert(assets);
    let mut render_world = Resources::new();
    render_world.insert(ExtractedSprites {
        sprites: vec![hd_sprite, corner_sprite],
    });
    render_world.insert(ExtractedView {
        camera: ExtractedCamera {
            position: LOGICAL.as_vec2() * 0.5,
            zoom: 1,
        },
        viewport: cfg.clone(),
    });

    let mut renderer = Renderer::new(gpu, None, &cfg);

    // 1) Exact 1280x720: 1:1 native HD texels (pixel (0,0)=R, (1,0)=G, (0,1)=B, (1,1)=Y), while UI
    // stays at crisp 2x (640x360).
    let hd_size = UVec2::new(1280, 720);
    let tex_720 = output_texture(renderer.gpu(), hd_size, wgpu::TextureFormat::Rgba8UnormSrgb);
    let target_720 = ExternalTarget {
        view: tex_720.create_view(&wgpu::TextureViewDescriptor::default()),
        size: hd_size,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
    };
    let stats_720 = renderer.render_to_external(&render_world, &res, &target_720);
    assert!(stats_720.rendered);
    assert_eq!((stats_720.scale, stats_720.output_size), (2, hd_size));
    let ui_720 = renderer.ui_target().unwrap();
    assert_eq!((ui_720.scale, ui_720.logical_size), (2, LOGICAL));

    let px_720 = read_texture_rgba8(renderer.gpu(), &tex_720).unwrap();
    assert_eq!(pixel(&px_720, hd_size.x, 0, 0), R);
    assert_eq!(pixel(&px_720, hd_size.x, 1, 0), G);
    assert_eq!(pixel(&px_720, hd_size.x, 0, 1), B);
    assert_eq!(pixel(&px_720, hd_size.x, 1, 1), Y);
    assert_eq!(pixel(&px_720, hd_size.x, 1279, 719), MAGENTA);

    // 2) Graceful reduced 960x540 viewport: full 1280x720 scene downsampled into 960x540 (bottom-right
    // corner sprite at logical (639, 359) lands on physical (959, 539), UI stays 1x 960x540).
    let small_size = UVec2::new(960, 540);
    let tex_540 = output_texture(
        renderer.gpu(),
        small_size,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );
    let target_540 = ExternalTarget {
        view: tex_540.create_view(&wgpu::TextureViewDescriptor::default()),
        size: small_size,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
    };
    let stats_540 = renderer.render_to_external(&render_world, &res, &target_540);
    assert!(stats_540.rendered);
    assert_eq!((stats_540.scale, stats_540.output_size), (1, small_size));
    let ui_540 = renderer.ui_target().unwrap();
    assert_eq!((ui_540.scale, ui_540.logical_size), (1, small_size));

    let px_540 = read_texture_rgba8(renderer.gpu(), &tex_540).unwrap();
    assert_eq!(pixel(&px_540, small_size.x, 959, 539), MAGENTA);
}
