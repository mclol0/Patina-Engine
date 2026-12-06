//! GPU pins for the camera rig adapter (ADR-0009, "Off is byte-identical"): with the
//! `CameraRigPlugin` and no rig, full frames equal the frames of an `App` without the plugin;
//! a hard-lock rig on a static target renders exactly the manual camera; and a camera that
//! zooms in, zooms out and drops its `CameraZoom` draws every unzoomed frame byte-identical to
//! a camera that never zoomed (the zoom render path, T-137 P1b-1).
//!
//! Frames come from headless `App`s (no platform or render plugin; the extract systems are
//! registered by hand) and are read back from an `Rgba8UnormSrgb` output with the look stack on.
#![cfg(not(target_arch = "wasm32"))]

use engine_assets::{AssetServer, ImageAsset};
use engine_camera::{BoundsTransition, CameraCommand, CameraRigConfig};
use engine_core::web_time::Duration;
use engine_core::{
    App, AppConfig, Color, Entity, PreviousTransform, RenderLayer, ScalingMode, Stage, Time,
    Transform, ViewportConfig, World,
};
use engine_render::{
    BloomSettings, Camera2d, CameraCommandQueue, CameraFollow, CameraRigComponent, CameraRigPlugin,
    CameraZoom, ExternalTarget, GpuContext, GradeSettings, LookSettings, RenderSettings,
    RenderTarget, Renderer, ShadowCaster, ShadowSettings, Sprite, SpriteSway, VignetteSettings,
    WindSettings, extract_lighting, extract_look, extract_sprites, extract_view_zoom,
    grade_lut_identity, read_texture_rgba8,
};
use glam::{UVec2, Vec2};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn gpu() -> GpuContext {
    let gpu = pollster::block_on(GpuContext::new_headless(&RenderSettings::default()))
        .expect("a GPU adapter is required for ENGINE_GPU_TESTS");
    let info = gpu.adapter.get_info();
    eprintln!("gpu_camera_off on {:?}: {}", info.backend, info.name);
    gpu
}

fn viewport(density: u32) -> ViewportConfig {
    ViewportConfig {
        internal_size: UVec2::new(640, 360),
        scaling_mode: ScalingMode::Letterbox,
        scene_density: density,
        clear_color: Color::from_rgba8(12, 16, 24, 255),
        ..ViewportConfig::default()
    }
}

/// Marks the walker the game camera follows.
struct Walker;

fn checker(w: u32, h: u32, a: [u8; 4], b: [u8; 4]) -> ImageAsset {
    let mut rgba8 = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba8.extend_from_slice(if (x / 4 + y / 4) % 2 == 0 { &a } else { &b });
        }
    }
    ImageAsset {
        width: w,
        height: h,
        rgba8,
    }
}

/// The same entities in the same order for every app: ground, casters, a swaying sprite and
/// the walker (with `CameraFollow` when `follow`), then the camera.
fn build_app(density: u32, follow: bool, camera: Camera2d, rig: Option<CameraRigConfig>) -> App {
    let mut app = App::new(AppConfig {
        viewport: viewport(density),
        ..AppConfig::default()
    });
    let mut assets = AssetServer::new("");
    let ground = assets.insert(checker(1100, 700, [96, 140, 70, 255], [80, 120, 60, 255]));
    let tree = assets.insert(checker(18, 30, [40, 90, 50, 255], [60, 110, 70, 255]));
    let walker = assets.insert(ImageAsset::solid(14, 22, [230, 220, 250, 255]));
    let lut = assets.insert(grade_lut_identity(17));
    let world = &mut app.world;
    world.spawn((
        Sprite::new(ground),
        Transform::from_xy(-20.0, -20.0),
        RenderLayer::GROUND,
    ));
    for (i, (x, y)) in [
        (120.0, 140.0),
        (310.0, 200.0),
        (520.0, 260.0),
        (700.0, 420.0),
    ]
    .into_iter()
    .enumerate()
    {
        let e = world.spawn((
            Sprite::new(tree.clone()).with_pivot(Vec2::new(9.0, 29.0)),
            Transform::from_xy(x, y),
            RenderLayer::ACTORS,
            ShadowCaster::new(0.35),
        ));
        if i == 1 {
            world.insert_one(e, SpriteSway::new(1.5)).unwrap();
        }
    }
    let t = Transform::from_xy(300.0, 220.0);
    let w = world.spawn((
        Sprite::new(walker).with_pivot(Vec2::new(7.0, 21.0)),
        t,
        PreviousTransform(t),
        RenderLayer::ACTORS,
        ShadowCaster::new(0.3),
        Walker,
    ));
    if follow {
        world.insert_one(w, CameraFollow::default()).unwrap();
    }
    let cam = world.spawn((camera,));
    if let Some(cfg) = rig {
        world.insert_one(cam, CameraRigComponent::new(cfg)).unwrap();
    }
    app.insert_resource(LookSettings {
        shadows: ShadowSettings {
            enabled: true,
            ..ShadowSettings::default()
        },
        grade: GradeSettings {
            enabled: true,
            lut: Some(lut),
            ..GradeSettings::default()
        },
        bloom: BloomSettings {
            enabled: true,
            threshold: 0.8,
            intensity: 0.4,
            ..BloomSettings::default()
        },
        vignette: VignetteSettings {
            enabled: true,
            color: Color::from_rgba8(16, 22, 34, 255),
            edge_opacity: 0.25,
            width: 40.0,
        },
        wind: WindSettings {
            enabled: true,
            ..WindSettings::default()
        },
        ..LookSettings::default()
    });
    app.insert_resource(assets);
    app.add_extract_system(extract_look);
    app.add_extract_system(extract_lighting);
    app.add_extract_system(extract_sprites);
    app
}

fn render(renderer: &mut Renderer, app: &App, size: UVec2) -> Vec<u8> {
    render_with_stats(renderer, app, size).1
}

fn render_with_stats(
    renderer: &mut Renderer,
    app: &App,
    size: UVec2,
) -> (engine_render::RenderFrameStats, Vec<u8>) {
    let tex = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("gpu_camera_off_output"),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
    let target = RenderTarget::External(ExternalTarget {
        view: tex.create_view(&wgpu::TextureViewDescriptor::default()),
        size,
        format: FORMAT,
    });
    let stats = renderer.render_frame(&app.render_world, &app.resources, &target);
    assert!(stats.rendered);
    (
        stats,
        read_texture_rgba8(renderer.gpu(), &tex).expect("readback"),
    )
}

fn assert_same(a: &[u8], b: &[u8], width: u32, label: &str) {
    assert_eq!(a.len(), b.len(), "{label}");
    if let Some(i) = a.chunks(4).zip(b.chunks(4)).position(|(x, y)| x != y) {
        let (x, y) = (i as u32 % width, i as u32 / width);
        panic!("{label}: first differing pixel ({x}, {y})");
    }
}

/// A game camera written in `Update`, following the walker with a fractional offset (so the
/// sub-pixel composite shift is exercised where an exact texel upscale exists).
fn game_camera(world: &mut World, _: &mut engine_core::Resources) {
    let target = world
        .query::<(Entity, &Transform, &Walker)>()
        .iter()
        .min_by_key(|(e, _, _)| e.to_bits().get())
        .map(|(_, t, _)| t.position.truncate());
    if let Some(p) = target {
        for c in world.query_mut::<&mut Camera2d>() {
            c.position = p + Vec2::new(0.25, -16.5);
        }
    }
}

fn walk(world: &mut World, res: &mut engine_core::Resources) {
    let tick = res.get::<Time>().map_or(0, Time::fixed_tick_count) as f32;
    for (t, _) in world.query_mut::<(&mut Transform, &Walker)>() {
        t.position.x = 300.0 + tick * 1.5;
        t.position.y = 220.0 + tick * 0.75;
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn camera_rig_absent_is_byte_identical_readback() {
    let mut renderer = Renderer::new(gpu(), None, &viewport(1));
    for (size, density) in [
        (UVec2::new(1280, 720), 1),
        (UVec2::new(1280, 720), 2),
        (UVec2::new(1920, 1080), 2),
    ] {
        let mut apps: Vec<App> = [false, true]
            .into_iter()
            .map(|plugin| {
                let mut app = build_app(
                    density,
                    plugin,
                    Camera2d::new(Vec2::new(300.0, 200.0)),
                    None,
                );
                app.add_system(Stage::FixedUpdate, walk);
                app.add_system(Stage::Update, game_camera);
                if plugin {
                    app.add_plugin(CameraRigPlugin);
                }
                app
            })
            .collect();
        for frame in 0..4 {
            let dt = Duration::from_millis([16, 7, 25, 11][frame]);
            for app in &mut apps {
                app.tick_frame_with_dt(dt);
            }
            let plain = render(&mut renderer, &apps[0], size);
            let with = render(&mut renderer, &apps[1], size);
            assert_same(
                &with,
                &plain,
                size.x,
                &format!("{size} D {density} frame {frame}"),
            );
            assert!(plain.chunks(4).any(|p| p != &plain[..4]), "a real frame");
        }
    }
}

/// Sets the camera's `CameraZoom` (`None` removes the component).
fn set_camera_zoom(app: &mut App, steps: Option<u32>) {
    let cam = app
        .world
        .query::<(Entity, &Camera2d)>()
        .iter()
        .map(|(e, _)| e)
        .next()
        .expect("camera");
    match steps {
        Some(steps) => {
            let zoom = CameraZoom {
                steps,
                max_ratio_milli: None,
            };
            if let Ok(mut z) = app.world.get::<&mut CameraZoom>(cam) {
                *z = zoom;
            } else {
                app.world.insert_one(cam, zoom).unwrap();
            }
        }
        None => {
            let _ = app.world.remove_one::<CameraZoom>(cam);
        }
    }
}

/// The zoom render path leaves no trace: one app's camera zooms in (1 then 2 steps), back to 0
/// and then loses its `CameraZoom`, while another app never zooms. Rendered by the same
/// renderer (so its scene-size cache switches slots between the two every frame), with the look
/// stack on, every unzoomed frame of the first app equals the second's byte for byte, and the
/// zoomed frames differ.
#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn camera_zoom_round_trip_is_byte_identical() {
    let mut renderer = Renderer::new(gpu(), None, &viewport(1));
    for (size, density) in [(UVec2::new(1280, 720), 1), (UVec2::new(1920, 1080), 2)] {
        let mut apps: Vec<App> = (0..2)
            .map(|_| {
                let mut app =
                    build_app(density, false, Camera2d::new(Vec2::new(300.0, 200.0)), None);
                app.add_extract_system(extract_view_zoom);
                app.add_system(Stage::FixedUpdate, walk);
                app.add_system(Stage::Update, game_camera);
                app
            })
            .collect();
        for (frame, zoom) in [None, Some(1), Some(2), Some(0), None, None]
            .into_iter()
            .enumerate()
        {
            set_camera_zoom(&mut apps[1], zoom);
            let dt = Duration::from_millis([16, 7, 25, 11, 16, 9][frame]);
            for app in &mut apps {
                app.tick_frame_with_dt(dt);
            }
            let (_, plain) = render_with_stats(&mut renderer, &apps[0], size);
            let (stats, zoomed) = render_with_stats(&mut renderer, &apps[1], size);
            let label = format!("{size} D {density} frame {frame} zoom {zoom:?}");
            let steps = zoom.unwrap_or(0);
            assert_eq!(stats.zoom_steps, steps, "{label}");
            if steps == 0 {
                assert_same(&zoomed, &plain, size.x, &label);
            } else {
                assert_ne!(zoomed, plain, "{label}");
            }
        }
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn camera_rig_hard_lock_frame_equals_manual_camera() {
    let mut renderer = Renderer::new(gpu(), None, &viewport(1));
    let map = (Vec2::ZERO, Vec2::new(1000.0, 600.0));
    for density in [1u32, 2] {
        // The walker stands still near the bottom-right corner of the map.
        let mut rig_app = build_app(
            density,
            true,
            Camera2d::new(Vec2::ZERO),
            Some(CameraRigConfig::hard_lock()),
        );
        rig_app.add_plugin(CameraRigPlugin);
        for (t, _) in rig_app.world.query_mut::<(&mut Transform, &Walker)>() {
            t.position = glam::Vec3::new(980.3, 590.7, 0.0);
        }
        if let Some(q) = rig_app.resources.get_mut::<CameraCommandQueue>() {
            q.push(CameraCommand::SetBounds {
                rect: Some(map),
                transition: BoundsTransition::Cut,
            });
        }
        // round(clamp(target)): x in [320, 680], y in [180, 420].
        let manual = Camera2d::new(Vec2::new(680.0, 420.0));
        let mut manual_app = build_app(density, false, manual, None);
        for (t, _) in manual_app.world.query_mut::<(&mut Transform, &Walker)>() {
            t.position = glam::Vec3::new(980.3, 590.7, 0.0);
        }
        for _ in 0..3 {
            let dt = Duration::from_secs_f64(1.0 / 60.0);
            rig_app.tick_frame_with_dt(dt);
            manual_app.tick_frame_with_dt(dt);
        }
        let mut q = rig_app.world.query::<&Camera2d>();
        assert_eq!(q.iter().next().unwrap().position, manual.position);
        drop(q);
        let size = UVec2::new(1280, 720);
        let a = render(&mut renderer, &rig_app, size);
        let b = render(&mut renderer, &manual_app, size);
        assert_same(&a, &b, size.x, &format!("hard lock D {density}"));
    }
}
