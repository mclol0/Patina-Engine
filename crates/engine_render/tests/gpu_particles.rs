//! Production GPU path: sprite-atlas UVs, bounded instanced bursts, analytic motion, the
//! three lifetime keys and both blend modes. Internal scene pixels at a 1:1 logical viewport.
#![cfg(not(target_family = "wasm"))]
mod common;

use engine_assets::{AssetServer, ImageAsset};
use engine_core::{Color, Resources, Transform, ViewportConfig, World};
use engine_render::{
    Camera2d, ExternalTarget, RenderTarget, Renderer, SpriteRect, extract_sprites,
    particles::{
        ParticleBlend, ParticleEmitter2d, ParticleStyle, extract_particles, step_particles,
    },
    read_texture_rgba8,
};
use glam::{UVec2, Vec2, Vec3};
use std::sync::Arc;

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn instanced_burst_blends_and_curves_follow_the_fixed_clock() {
    let logical = UVec2::splat(32);
    let viewport = ViewportConfig {
        internal_size: logical,
        clear_color: Color::BLACK,
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &viewport);
    let output = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("particles_readback"),
            size: wgpu::Extent3d {
                width: logical.x,
                height: logical.y,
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
        view: output.create_view(&Default::default()),
        size: logical,
        format: output.format(),
    });
    let mut server = AssetServer::new("");
    let image = server.insert(ImageAsset {
        width: 2,
        height: 1,
        rgba8: vec![0, 255, 0, 255, 255, 255, 255, 255],
    });
    let mut world = World::new();
    world.spawn((Camera2d::new(Vec2::splat(16.0)),));
    let mut alpha = ParticleStyle::new(image.clone(), Vec2::splat(4.0));
    alpha.frame = Some(SpriteRect::new(1, 0, 1, 1));
    alpha.colors = [Color::from_rgba8(255, 0, 0, 128); 3];
    let mut a = ParticleEmitter2d::new(Arc::new(alpha.clone()), 1);
    a.burst(2);
    world.spawn((a, Transform::from_xy(8.0, 8.0)));
    let mut add = alpha.clone();
    add.blend = ParticleBlend::Additive;
    add.colors = [Color::from_rgba8(0, 0, 255, 128); 3];
    add.layer = 1;
    let mut b = ParticleEmitter2d::new(Arc::new(add), 2);
    b.burst(1);
    world.spawn((b, Transform::from_xy(8.0, 8.0)));
    alpha.colors = [Color::WHITE, Color::rgb(0.0, 1.0, 0.0), Color::TRANSPARENT];
    alpha.sizes = [Vec2::splat(2.0), Vec2::splat(4.0), Vec2::ZERO];
    let mut moving = ParticleEmitter2d::new(Arc::new(alpha), 3);
    moving.lifetime_ticks = [4; 2];
    moving.motion.velocity = Vec3::new(60.0, 0.0, 60.0);
    moving.burst(1);
    world.spawn((moving, Transform::from_xy(20.0, 16.0)));
    let mut res = Resources::new();
    res.insert(server);
    res.insert(viewport);
    let mut render_world = Resources::new();
    let mut draw = |res: &Resources, world: &World| {
        extract_sprites(world, res, &mut render_world);
        extract_particles(world, res, &mut render_world);
        let stats = renderer.render_frame(&render_world, res, &target);
        (
            stats.draw_calls,
            read_texture_rgba8(renderer.gpu(), &output).unwrap(),
        )
    };
    let (base, empty) = draw(&res, &world);
    let pixel = |pixels: &[u8], x: usize, y: usize| -> [u8; 4] {
        pixels[4 * (y * 32 + x)..4 * (y * 32 + x + 1)]
            .try_into()
            .unwrap()
    };
    assert_eq!(pixel(&empty, 8, 8), [0, 0, 0, 255]);
    step_particles(&mut world, &mut res);
    let (draws, first) = draw(&res, &world);
    assert_eq!(
        draws,
        base + 2,
        "three alpha quads and one additive quad share two instanced draws"
    );
    let blended = pixel(&first, 8, 8);
    assert!(
        blended[0].abs_diff(192) <= 1
            && blended[1] == 0
            && blended[2].abs_diff(128) <= 1
            && blended[3] == 255,
        "{blended:?}"
    );
    assert_eq!(pixel(&first, 20, 16), [255; 4]);
    for _ in 0..2 {
        step_particles(&mut world, &mut res);
    }
    let (_, middle) = draw(&res, &world);
    assert_eq!(pixel(&middle, 20, 16), [0, 0, 0, 255]); // lower edge is exclusive
    for y in 12..16 {
        for x in 20..24 {
            assert_eq!(pixel(&middle, x, y), [0, 255, 0, 255]);
        }
    }
    for _ in 0..2 {
        step_particles(&mut world, &mut res);
    }
    let (_, end) = draw(&res, &world);
    assert_eq!(pixel(&end, 22, 14), [0, 0, 0, 255]);
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn authored_particle_emitter_config_renders_procedural_quad_hot_updates_and_disables() {
    use engine_core::{ParticleBlendMode, ParticleEmitterConfig2d};

    let logical = UVec2::splat(32);
    let viewport = ViewportConfig {
        internal_size: logical,
        clear_color: Color::BLACK,
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &viewport);
    let output = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("authored_particles_readback"),
            size: wgpu::Extent3d {
                width: logical.x,
                height: logical.y,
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
        view: output.create_view(&Default::default()),
        size: logical,
        format: output.format(),
    });

    let mut cfg = ParticleEmitterConfig2d {
        enabled: true,
        blend: ParticleBlendMode::Alpha,
        layer: 0,
        seed: 7,
        image: String::new(),
        lifetime_min_ticks: 3,
        lifetime_max_ticks: 3,
        interval_ticks: 0,
        per_interval: 0,
        initial_burst: 1,
        offset: [0.0, 0.0],
        height_offset: 0.0,
        position_spread: [0.0, 0.0],
        height_spread: 0.0,
        velocity: [0.0, 0.0],
        height_velocity: 0.0,
        velocity_spread: [0.0, 0.0],
        height_velocity_spread: 0.0,
        acceleration: [0.0, 0.0],
        height_acceleration: 0.0,
        wind_response: 0.0,
        size_start: [6.0, 6.0],
        size_mid: [6.0, 6.0],
        size_end: [6.0, 6.0],
        color_start: [1.0, 0.25, 0.0, 1.0],
        color_mid: [1.0, 0.25, 0.0, 1.0],
        color_end: [1.0, 0.25, 0.0, 1.0],
    };

    let mut world = World::new();
    world.spawn((Camera2d::new(Vec2::splat(16.0)),));
    let e = world.spawn((cfg.clone(), Transform::from_xy(16.0, 16.0)));

    let mut res = Resources::new();
    res.insert(AssetServer::new(""));
    res.insert(viewport);
    let mut render_world = Resources::new();
    let mut draw = |res: &Resources, world: &World| {
        extract_sprites(world, res, &mut render_world);
        extract_particles(world, res, &mut render_world);
        renderer.render_frame(&render_world, res, &target);
        read_texture_rgba8(renderer.gpu(), &output).unwrap()
    };
    let pixel = |pixels: &[u8], x: usize, y: usize| -> [u8; 4] {
        pixels[4 * (y * 32 + x)..4 * (y * 32 + x + 1)]
            .try_into()
            .unwrap()
    };

    step_particles(&mut world, &mut res);
    let first = draw(&res, &world);
    let p1 = pixel(&first, 16, 16);
    assert!(
        p1[0] >= 250 && p1[1].abs_diff(64) <= 2 && p1[2] <= 2 && p1[3] == 255,
        "expected procedural authored particle quad at (16,16), got {p1:?}"
    );

    // Let initial burst expire, then hot-update config to additive cyan.
    for _ in 0..3 {
        step_particles(&mut world, &mut res);
    }
    cfg.blend = ParticleBlendMode::Additive;
    cfg.color_start = [0.0, 0.5, 1.0, 1.0];
    cfg.color_mid = [0.0, 0.5, 1.0, 1.0];
    cfg.color_end = [0.0, 0.5, 1.0, 1.0];
    *world.get::<&mut ParticleEmitterConfig2d>(e).unwrap() = cfg.clone();

    step_particles(&mut world, &mut res);
    let second = draw(&res, &world);
    let p2 = pixel(&second, 16, 16);
    assert!(
        p2[0] <= 2 && p2[1].abs_diff(128) <= 2 && p2[2] >= 250 && p2[3] == 255,
        "expected hot-updated additive cyan particle at (16,16), got {p2:?}"
    );

    // Disable emitter and confirm teardown after remaining particles expire.
    cfg.enabled = false;
    *world.get::<&mut ParticleEmitterConfig2d>(e).unwrap() = cfg;
    for _ in 0..3 {
        step_particles(&mut world, &mut res);
    }
    let cleared = draw(&res, &world);
    assert_eq!(pixel(&cleared, 16, 16), [0, 0, 0, 255]);
    assert!(world.get::<&ParticleEmitter2d>(e).is_err());
}
