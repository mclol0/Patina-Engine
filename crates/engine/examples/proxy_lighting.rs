//! World2d proxy lighting fixture and WebGL2 benchmark. Press 1, 2, 3 or 4 to
//! select Off, ProxyMask, Lit or graded Lit while keeping the same camera and scene.
#![forbid(unsafe_code)]

use engine::glam::{UVec2, Vec2, Vec3};
use engine::input::{InputPlugin, InputState, KeyCode};
use engine::prelude::*;
use engine::render::particles::{ParticleEmitter2d, ParticlePlugin, ParticleStyle};
use engine::render::{
    Camera2d, DirectionalLight, LightProxy, LightReference, LookFrameStats, LookQuality,
    LookSettings, PartShape, ProxyPart, RenderFrameStats, RenderPlugin, SkyLight, Sprite,
};

fn setup(world: &mut World, res: &mut Resources) {
    let server = res.get_mut::<AssetServer>().unwrap();
    let ground = server.insert(ImageAsset::solid(640, 360, [136, 156, 108, 255]));
    world.spawn((
        Sprite::new(ground),
        Transform::from_xy(0.0, 0.0),
        RenderLayer::GROUND,
    ));
    let (width, height) = (16, 24);
    let mut art = ImageAsset::solid(width, height, [0; 4]);
    for y in 0..height as i32 {
        for x in 0..width as i32 {
            let canopy = (x - 8) * (x - 8) + (y - 8) * (y - 8) < 58;
            let trunk = (6..10).contains(&x) && y >= 8;
            if canopy || trunk {
                let i = (y as usize * width as usize + x as usize) * 4;
                let color = if canopy {
                    [55, 105 + (x % 4 * 8) as u8, 72, 255]
                } else {
                    [89, 66, 50, 255]
                };
                art.rgba8[i..i + 4].copy_from_slice(&color);
            }
        }
    }
    let image = server.insert(art);
    // A green particle at the aperture centre is a probe for the post-lighting
    // LUT and lamp-share coverage. Its colour and position stay fixed.
    let probe = server.insert(ImageAsset::solid(1, 1, [0, 244, 0, 255]));
    let mut emitter = ParticleEmitter2d::new(
        std::sync::Arc::new(ParticleStyle::new(probe, Vec2::splat(6.0))),
        7,
    );
    emitter.lifetime_ticks = [u16::MAX; 2];
    emitter.burst(1);
    world.spawn((emitter, Transform::from_xy(320.0, 180.0)));
    let lut = server.insert(engine::render::grade_lut_from_fn(4, |[r, g, b]| {
        [r, g / 2, b]
    }));
    let proxy = LightProxy::new([
        ProxyPart::new(PartShape::Cylinder {
            center: Vec2::new(0.0, -1.0),
            radii: Vec2::new(2.0, 1.0),
            h: [0.0, 16.0],
        }),
        ProxyPart::new(PartShape::Ellipsoid {
            center: Vec3::new(0.0, -1.0, 15.0),
            radii: Vec3::new(8.0, 6.0, 8.0),
        })
        .carved(),
    ])
    .with_normal_strength(0.6);
    for row in 0..10 {
        for col in 0..18 {
            let x = 18 + col * 35 + (row % 2) * 7;
            let y = 26 + row * 35;
            world.spawn((
                Sprite::new(image.clone()).with_pivot(Vec2::new(8.0, 24.0)),
                Transform::from_xy(x as f32, y as f32),
                RenderLayer::ACTORS,
                proxy.clone(),
            ));
        }
    }
    let sun = DirectionalLight::from_shadow_screen_angle(24.0, 50.0);
    let sky = SkyLight::new(Vec3::new(0.4, 0.5, 0.7), Vec3::splat(0.15));
    world.spawn((sun,));
    world.spawn((
        engine::render::PointLight2d::new(Color::from_rgba8(255, 178, 80, 255), 95.0),
        Transform::from_xy(304.0, 148.0),
    ));
    res.insert(sky);
    res.insert(LightReference::new(&sun, sky));
    res.insert(Camera2d::new(Vec2::new(320.0, 180.0)));
    let mut look = LookSettings {
        quality: LookQuality::Low,
        gl_quality_cap: LookQuality::High,
        ..Default::default()
    };
    look.lighting.enabled = true;
    look.grade.lut = Some(lut);
    res.insert(look);
}
fn choose_quality(_: &mut World, res: &mut Resources) {
    let Some(i) = res.get::<InputState>() else {
        return;
    };
    let grade = i.key_just_pressed(KeyCode::Digit4);
    let quality = if i.key_just_pressed(KeyCode::Digit1) {
        LookQuality::Off
    } else if i.key_just_pressed(KeyCode::Digit2) {
        LookQuality::Low
    } else if i.key_just_pressed(KeyCode::Digit3) || grade {
        LookQuality::High
    } else {
        return;
    };
    let look = res.get_mut::<LookSettings>().unwrap();
    look.quality = quality;
    look.grade.enabled = grade;
}
fn main() {
    let mut app = App::new(AppConfig {
        title: "Patina — 2D proxy lighting".into(),
        viewport: ViewportConfig {
            internal_size: UVec2::new(640, 360),
            scaling_mode: ScalingMode::Letterbox,
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(HierarchyPlugin)
        .add_plugin(PlatformPlugin::default())
        .add_plugin(AssetPlugin::default())
        .add_plugin(InputPlugin)
        .add_plugin(RenderPlugin::default())
        .add_plugin(ParticlePlugin);
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::Update, choose_quality);
    let mut previous = None;
    app.add_render_system(move |_, _, res| {
        if let (Some(frame), Some(look)) =
            (res.get::<RenderFrameStats>(), res.get::<LookFrameStats>())
            && frame.rendered
            && frame.sprites.drawn > 0
            && previous != Some((look.active.lighting, look.graded))
        {
            log::info!(
                "[proxy_lighting] backend={:?} tier={:?} maps={} sprites={} graded={}",
                frame.backend,
                look.active.lighting,
                look.lighting.occlusion_maps,
                frame.sprites.drawn,
                look.graded
            );
            previous = Some((look.active.lighting, look.graded));
        }
    });
    app.run();
}
