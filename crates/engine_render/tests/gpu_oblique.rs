//! Oblique World2d depth crosses the same sprite within a scanline. Exercises mesh-mask
//! holes, partially transparent foregrounds, mesh/mesh depth and proxy reconstruction.
#![cfg(not(target_arch = "wasm32"))]
mod common;
use engine_assets::{AssetServer, ImageAsset};
use engine_core::{Color, RenderLayer, Resources, Transform, ViewportConfig, World};
use engine_render::{
    Camera2d, ExternalTarget, LightProxy, LookQuality, LookSettings, PartShape, ProxyPart,
    RenderTarget, Renderer, Sprite, extract_lighting, extract_look, extract_sprites,
    oblique::{ObliqueGeometry, ObliqueMesh2d, ObliqueVertex, extract_oblique_meshes},
    read_texture_rgba8,
};
use glam::{UVec2, Vec2, Vec3};
use std::sync::Arc;

fn ramp(heights: [f32; 2]) -> Arc<ObliqueGeometry> {
    let mut v = Vec::new();
    for (i, x) in [6.0, 26.0].into_iter().enumerate() {
        for (j, y) in [8.0, 20.0].into_iter().enumerate() {
            let h = heights[i];
            v.push(ObliqueVertex {
                position: Vec3::new(x, y + h, h),
                uv: Vec2::new(i as f32, j as f32),
                tint: Color::WHITE,
            });
        }
    }
    Arc::new(ObliqueGeometry::new(v, vec![0, 2, 3, 0, 3, 1]).unwrap())
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn meshes_intersect_world2d_cards_and_proxies_per_pixel() {
    let size = UVec2::splat(32);
    let vp = ViewportConfig {
        internal_size: size,
        clear_color: Color::BLACK,
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &vp);
    let tex = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("oblique_readback"),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            dimension: wgpu::TextureDimension::D2,
            mip_level_count: 1,
            sample_count: 1,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
    let target = RenderTarget::External(ExternalTarget {
        view: tex.create_view(&Default::default()),
        size,
        format: tex.format(),
    });
    let mut assets = AssetServer::new("");
    let ground = assets.insert(ImageAsset::solid(32, 32, [0, 50, 0, 255]));
    let actor = assets.insert(ImageAsset::solid(20, 10, [255, 0, 0, 128]));
    let blue = assets.insert(ImageAsset::solid(1, 1, [0, 0, 240, 255]));
    let yellow = assets.insert(ImageAsset {
        width: 4,
        height: 1,
        rgba8: vec![
            240, 200, 0, 255, 240, 200, 0, 255, 240, 200, 0, 255, 0, 0, 0, 0,
        ],
    });
    let mut world = World::new();
    world.spawn((Camera2d::new(Vec2::splat(16.0)),));
    let ground_id = world.spawn((
        Sprite::new(ground),
        Transform::from_xy(0.0, 0.0),
        RenderLayer(-100),
    ));
    let entity = world.spawn((
        Sprite::new(actor).with_pivot(Vec2::new(10.0, 10.0)),
        Transform::from_xy(16.0, 18.0),
        RenderLayer::ACTORS,
    ));
    // The nearer yellow mesh is submitted first. The blue triangle behind it is drawn later.
    world.spawn((ObliqueMesh2d::new(ramp([1.0, 11.0]), yellow),));
    world.spawn((ObliqueMesh2d::new(ramp([0.1, 0.1]), blue),));
    let mut res = Resources::new();
    res.insert(assets);
    res.insert(vp);
    let mut rw = Resources::new();
    let mut draw = |world: &World, res: &Resources| {
        extract_oblique_meshes(world, res, &mut rw);
        extract_look(world, res, &mut rw);
        extract_lighting(world, res, &mut rw);
        extract_sprites(world, res, &mut rw);
        renderer.render_frame(&rw, res, &target);
        read_texture_rgba8(renderer.gpu(), &tex).unwrap()
    };
    let at = |bytes: &[u8], x: usize, y: usize| -> [u8; 4] {
        bytes[(32 * y + x) * 4..(32 * y + x + 1) * 4]
            .try_into()
            .unwrap()
    };
    let plain = draw(&world, &res);
    assert_eq!(at(&plain, 1, 1), [0, 50, 0, 255]);
    assert_eq!(at(&plain, 19, 13), [240, 200, 0, 255]); // ramp h>card h
    let behind = at(&plain, 9, 13); // ramp h<card h: translucent red over yellow
    assert!(
        behind[0].abs_diff(248) <= 1 && behind[1].abs_diff(100) <= 1 && behind[2] == 0,
        "{behind:?}"
    );
    let hole = at(&plain, 23, 13); // hole in yellow, blue remains below actor
    assert!(
        hole[0].abs_diff(128) <= 1 && hole[1] == 0 && hole[2].abs_diff(120) <= 1,
        "{hole:?}"
    );
    // A wide, tall proxy lifts the red receiver texel past the ramp's depth even on the right.
    world
        .insert_one(
            entity,
            LightProxy::new(vec![ProxyPart::new(PartShape::Box {
                min: Vec3::new(-10.0, -1.0, 0.0),
                max: Vec3::new(10.0, 12.0, 15.0),
            })]),
        )
        .unwrap();
    let proxy = draw(&world, &res);
    assert_eq!(at(&proxy, 19, 13), behind);
    // Reference lighting also uses the proxy depth. A neutral unshadowed rig keeps the art bytes.
    let sun = engine_render::DirectionalLight::new(Vec3::Z).with_shadows(false);
    let sky = engine_render::SkyLight::default();
    res.insert(engine_render::LightReference::new(&sun, sky));
    let sun_id = world.spawn((sun,));
    res.insert(sky);
    let mut look = LookSettings {
        quality: LookQuality::Medium,
        ..Default::default()
    };
    look.lighting.enabled = true;
    look.shadows.enabled = false;
    res.insert(look);
    let lit = draw(&world, &res);
    assert_eq!(at(&lit, 19, 13), behind);
    // Mesh-only scenes still get the full Absolute lighting rig and bounded local-light list.
    world.despawn(entity).unwrap();
    world.despawn(ground_id).unwrap();
    world
        .get::<&mut engine_render::DirectionalLight>(sun_id)
        .unwrap()
        .intensity = 0.0;
    let dark = draw(&world, &res);
    assert_eq!(at(&dark, 19, 13), [0, 0, 0, 255]);
    let black = res
        .get_mut::<AssetServer>()
        .unwrap()
        .insert(engine_render::grade_lut_from_fn(4, |_| [0; 3]));
    let settings = res.get_mut::<LookSettings>().unwrap();
    settings.quality = LookQuality::High;
    settings.gl_quality_cap = LookQuality::High;
    settings.grade.lut = Some(black);
    settings.grade.enabled = true;
    settings.lights.intensity = 1.0;
    let lamp = world.spawn((
        engine_render::PointLight2d::new(Color::WHITE, 20.0).with_intensity(1.0),
        engine_render::LightHeight::ground(14.0),
        Transform::from_xy(19.0, 20.0),
    ));
    let local = draw(&world, &res);
    let illuminated = at(&local, 19, 13);
    assert!(
        illuminated[0] > 80 && illuminated[1] > 50,
        "mesh lamp must survive the black grade: {illuminated:?}"
    );
    res.get_mut::<LookSettings>()
        .unwrap()
        .lighting
        .light_grade_bypass = 0.0;
    assert_eq!(at(&draw(&world, &res), 19, 13), [0, 0, 0, 255]);
    world.despawn(lamp).unwrap();
    *world
        .get::<&mut engine_render::DirectionalLight>(sun_id)
        .unwrap() = sun.with_shadows(true);
    res.get_mut::<LookSettings>().unwrap().grade.enabled = false;
    let _ = draw(&world, &res);
    let (rect, offset, _, map) = renderer
        .proxy_occlusion_map(0)
        .expect("mesh-only caster map");
    assert_eq!(offset, Vec2::ZERO);
    let data = read_texture_rgba8(renderer.gpu(), map).unwrap();
    let map_at = |x: i32, y: i32| {
        let i = ((y - rect.y0) as usize * rect.width() as usize + (x - rect.x0) as usize) * 4;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    // At x=19.5 the ramp H rises from 1 to 11 over 20 pixels: 7.75, stored in sixteenths.
    assert_eq!(map_at(19, 22), [124, 0, 255, 255]);
    // A transparent texel on the upper ramp exposes the blue floor in the light-space map.
    assert_eq!(map_at(23, 16), [2, 0, 255, 255]);
}
