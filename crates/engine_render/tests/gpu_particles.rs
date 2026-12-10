//! Production GPU path: sprite-atlas UVs, bounded instanced bursts, analytic motion, the
//! three lifetime keys and both blend modes. Internal scene pixels at a 1:1 logical viewport.
#![cfg(not(target_arch = "wasm32"))]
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
