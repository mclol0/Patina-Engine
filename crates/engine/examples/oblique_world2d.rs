//! A textured World2d ramp crossed by a translucent actor, with fixed-step GPU
//! particles. Press 1 for raw art, 2 for directional shadows or 3 for a graded lamp.
use engine::glam::{UVec2, Vec2, Vec3};
use engine::input::{InputPlugin, InputState, KeyCode};
use engine::prelude::*;
use engine::render::{
    Camera2d, DirectionalLight, LightHeight, LightReference, LookFrameStats, LookQuality,
    LookSettings, PointLight2d, RenderFrameStats, RenderPlugin, SkyLight, Sprite,
    oblique::{ObliqueGeometry, ObliqueMesh2d, ObliqueVertex},
    particles::{ParticleBlend, ParticleEmitter2d, ParticlePlugin, ParticleStyle},
};
use std::sync::Arc;

fn ramp(heights: [f32; 2]) -> Arc<ObliqueGeometry> {
    let mut vertices = Vec::new();
    for (col, x) in [6.0, 26.0].into_iter().enumerate() {
        for (row, y) in [8.0, 20.0].into_iter().enumerate() {
            let h = heights[col];
            vertices.push(ObliqueVertex {
                position: Vec3::new(x, y + h, h),
                uv: Vec2::new(col as f32, row as f32),
                tint: Color::WHITE,
            });
        }
    }
    Arc::new(ObliqueGeometry::new(vertices, vec![0, 2, 3, 0, 3, 1]).unwrap())
}

fn setup(world: &mut World, res: &mut Resources) {
    let assets = res.get_mut::<AssetServer>().unwrap();
    let ground = assets.insert(ImageAsset::solid(32, 32, [0, 50, 0, 255]));
    let actor = assets.insert(ImageAsset::solid(20, 10, [255, 0, 0, 128]));
    let gold = assets.insert(ImageAsset {
        width: 4,
        height: 1,
        rgba8: vec![
            240, 200, 0, 255, 240, 200, 0, 255, 240, 200, 0, 255, 0, 0, 0, 0,
        ],
    });
    let blue = assets.insert(ImageAsset::solid(1, 1, [0, 0, 240, 255]));
    let white = assets.insert(ImageAsset::solid(1, 1, [255; 4]));
    let black = assets.insert(engine::render::grade_lut_from_fn(4, |_| [0; 3]));
    world.spawn((
        Sprite::new(ground),
        Transform::from_xy(0.0, 0.0),
        RenderLayer::GROUND,
    ));
    world.spawn((
        Sprite::new(actor).with_pivot(Vec2::splat(10.0)),
        Transform::from_xy(16.0, 18.0),
        RenderLayer::ACTORS,
    ));
    world.spawn((ObliqueMesh2d::new(ramp([1.0, 11.0]), gold),));
    world.spawn((ObliqueMesh2d::new(ramp([0.1; 2]), blue),));
    for (blend, color) in [
        (ParticleBlend::Alpha, [80, 60, 25, 255]),
        (ParticleBlend::Additive, [20, 10, 50, 255]),
    ] {
        let mut style = ParticleStyle::new(white.clone(), Vec2::splat(2.0));
        style.colors = [Color::from_rgba8(color[0], color[1], color[2], color[3]); 3];
        style.blend = blend;
        style.layer = i16::from(blend == ParticleBlend::Additive);
        let mut emitter = ParticleEmitter2d::new(Arc::new(style), 9);
        emitter.interval_ticks = 60;
        emitter.lifetime_ticks = [60; 2];
        world.spawn((emitter, Transform::from_xy(18.0, 12.0)));
    }
    let sun = DirectionalLight::new(Vec3::Z);
    let sky = SkyLight::default();
    world.spawn((sun,));
    world.spawn((
        PointLight2d::new(Color::WHITE, 16.0),
        LightHeight::ground(16.0),
        Transform::from_xy(18.0, 20.0),
    ));
    let mut look = LookSettings {
        quality: LookQuality::Off,
        gl_quality_cap: LookQuality::High,
        ..Default::default()
    };
    look.lighting.enabled = true;
    look.lights.intensity = 0.0;
    look.grade.lut = Some(black);
    res.insert(look);
    res.insert(sky);
    res.insert(LightReference::new(&sun, sky));
    res.insert(Camera2d::new(Vec2::splat(16.0)));
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Patina — World2d oblique ramp".into(),
        viewport: ViewportConfig {
            internal_size: UVec2::splat(32),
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
    app.add_system(Stage::Update, |_, res| {
        let input = res.get::<InputState>().unwrap();
        let mode = if input.key_just_pressed(KeyCode::Digit1) {
            1
        } else if input.key_just_pressed(KeyCode::Digit2) {
            2
        } else if input.key_just_pressed(KeyCode::Digit3) {
            3
        } else {
            return;
        };
        let look = res.get_mut::<LookSettings>().unwrap();
        look.quality = if mode == 1 {
            LookQuality::Off
        } else {
            LookQuality::High
        };
        look.lights.intensity = if mode == 3 { 1.0 } else { 0.0 };
        look.grade.enabled = mode == 3;
    });
    let mut previous = None;
    app.add_render_system(move |_, _, res| {
        if let (Some(frame), Some(look)) =
            (res.get::<RenderFrameStats>(), res.get::<LookFrameStats>())
            && frame.rendered
            && frame.sprites.drawn == 2
            && previous != Some((look.active.lighting, look.graded))
        {
            log::info!(
                "[oblique_world2d] backend={:?} tier={:?} maps={} graded={}",
                frame.backend,
                look.active.lighting,
                look.lighting.occlusion_maps,
                look.graded
            );
            previous = Some((look.active.lighting, look.graded));
        }
    });
    app.run();
}
