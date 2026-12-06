//! Camera rig ECS adapter (ADR-0009): Off is data-identical, frame-rate independence, the
//! persistent command queue, ordering, the Lock + interpolate target-phase snap, the spring
//! jitter bound, cuts, views and preference mapping; and the adapter review fixes: a queued
//! `Configure` keeps the fixed rate, a rig without a cut starts at its camera, entity order by
//! id, a teleport with its cut is not a late move, commands wait for a deferred rig, and the
//! `IntegerCrop` view frames the visible scene; a shot queued at startup waits for the first
//! step's motion preferences. The zoom render path's data side (T-137 P1b-1): the zoom reaches
//! `CameraZoom` with the rig's ratio, a rig whose camera has no `CameraZoom` does not zoom,
//! `extract_view_zoom` follows the rendered camera and is removed with the zoom, and zoomed
//! views under `Letterbox` and `IntegerCrop` (containment at every camera phase against the
//! renderer's placement, and the adapter's zoomed clamp at a map corner). GPU-free
//! (headless `App`, no platform or render plugin; `extract_sprites` is registered by hand).

use engine_assets::{AssetServer, ImageAsset};
use engine_camera::{
    BoundsTransition, CameraCommand, CameraMotionPrefs, CameraRigConfig, Engage, FollowConfig,
    FollowMode, KickEvent, KickPreset, LookaheadConfig, MAX_PENDING_COMMANDS, ShakeConfig, Shot,
    ShotFocus, ShotId, ShotReduced, ViewCrop, ViewInfo, ZoomMode, ZoomRequest, ZoomStop,
};
use engine_core::web_time::Duration;
use engine_core::{
    App, AppConfig, Entity, PreviousTransform, RenderLayer, ScalingMode, Stage, Time, Transform,
    ViewportConfig, World,
};
use engine_render::{
    Camera2d, CameraCommandQueue, CameraFollow, CameraRigComponent, CameraRigDiagnostics,
    CameraRigPlugin, CameraRigView, CameraSnap, CameraZoom, ExtractedSprites, ExtractedView,
    ExtractedViewBounds, ExtractedViewZoom, OutputPlan, SceneView, Sprite, ViewportLayout,
    camera_view_info, camera_view_info_for_mode, composite_source_texel, extract_sprites,
    extract_view_zoom, pack_sprite_instance_for_zoom, sub_pixel_shift,
};
use glam::{IVec2, UVec2, Vec2};

const SPRITE: UVec2 = UVec2::new(24, 32);
const PIVOT: Vec2 = Vec2::new(12.0, 30.0);

fn viewport(density: u32) -> ViewportConfig {
    ViewportConfig {
        internal_size: UVec2::new(640, 360),
        scaling_mode: ScalingMode::Letterbox,
        scene_density: density,
        ..ViewportConfig::default()
    }
}

fn new_app(fixed_hz: f64, density: u32) -> App {
    let mut app = App::new(AppConfig {
        fixed_hz,
        viewport: viewport(density),
        ..AppConfig::default()
    });
    let mut assets = AssetServer::new("");
    let image = assets.insert(ImageAsset::solid(SPRITE.x, SPRITE.y, [200, 80, 40, 255]));
    app.insert_resource(assets);
    app.insert_resource(TestImage(image));
    app
}

struct TestImage(engine_assets::Handle<ImageAsset>);

/// Marks the test mover.
struct Mover;

fn spawn_target(app: &mut App, p: Vec2, follow: bool) -> Entity {
    let image = app.resources.get::<TestImage>().unwrap().0.clone();
    let t = Transform::from_xy(p.x, p.y);
    let e = app.world.spawn((
        Sprite::new(image).with_pivot(PIVOT),
        t,
        PreviousTransform(t),
        RenderLayer::ACTORS,
        Mover,
    ));
    if follow {
        app.world.insert_one(e, CameraFollow::default()).unwrap();
    }
    e
}

fn spawn_rig_camera(app: &mut App, p: Vec2, config: CameraRigConfig) -> Entity {
    app.world.spawn((
        Camera2d::new(p),
        CameraRigComponent::new(config),
        CameraZoom::default(),
    ))
}

fn camera(world: &World) -> Camera2d {
    let mut q = world.query::<&Camera2d>();
    *q.iter().next().expect("camera")
}

fn rig_of(world: &World) -> engine_camera::CameraRig {
    let mut q = world.query::<&CameraRigComponent>();
    q.iter().next().expect("rig").0.clone()
}

fn queue(app: &mut App) -> &mut CameraCommandQueue {
    app.resources
        .get_mut::<CameraCommandQueue>()
        .expect("queue")
}

fn fixed_ticks(app: &App) -> u64 {
    app.resources.get::<Time>().unwrap().fixed_tick_count()
}

/// A FixedUpdate mover whose position depends only on the tick.
fn tick_mover(path: fn(u64) -> Vec2) -> impl FnMut(&mut World, &mut engine_core::Resources) {
    move |world, res| {
        let tick = res.get::<Time>().map_or(0, Time::fixed_tick_count);
        for (t, _) in world.query_mut::<(&mut Transform, &Mover)>() {
            let p = path(tick);
            t.position.x = p.x;
            t.position.y = p.y;
        }
    }
}

// ------------------------------------------------------------------------------- Off pins

/// A game-style camera written in `Update` (as engines without the rig do today).
fn game_camera(world: &mut World, _: &mut engine_core::Resources) {
    let target = world
        .query::<(Entity, &Transform, &Mover)>()
        .iter()
        .min_by_key(|(e, _, _)| e.to_bits().get())
        .map(|(_, t, _)| t.position.truncate());
    if let Some(p) = target {
        for c in world.query_mut::<&mut Camera2d>() {
            c.position = (p - Vec2::new(0.0, 16.0)).round();
        }
    }
}

fn off_app(with_plugin: bool) -> App {
    let mut app = new_app(60.0, 2);
    spawn_target(&mut app, Vec2::new(100.0, 80.0), with_plugin);
    spawn_target(&mut app, Vec2::new(-40.0, 10.0), false);
    app.world.spawn((Camera2d::new(Vec2::new(5.0, 5.0)),));
    app.add_system(
        Stage::FixedUpdate,
        tick_mover(|t| Vec2::new(100.0 + t as f32 * 1.37, 80.0 - t as f32 * 0.5)),
    );
    app.add_system(Stage::Update, game_camera);
    if with_plugin {
        app.add_plugin(CameraRigPlugin);
    }
    app.add_extract_system(extract_sprites);
    app
}

const PACING_MS: [u64; 8] = [16, 7, 33, 4, 17, 0, 25, 9];

/// Extracted sprites in `stable_id` order: the `CameraFollow` marker moves its entity to
/// another archetype, which changes the query order but not the frame (the batcher orders
/// by sort key, texture and stable id).
fn sorted_sprites(app: &App) -> String {
    let mut sprites = app
        .render_world
        .get::<ExtractedSprites>()
        .expect("sprites")
        .sprites
        .clone();
    sprites.sort_by_key(|s| s.stable_id);
    format!("{sprites:?}")
}

#[test]
fn camera_rig_absent_is_byte_identical() {
    let mut plain = off_app(false);
    let mut with = off_app(true);
    for frame in 0..120usize {
        let dt = Duration::from_millis(PACING_MS[frame % PACING_MS.len()]);
        plain.tick_frame_with_dt(dt);
        with.tick_frame_with_dt(dt);
        assert_eq!(camera(&plain.world), camera(&with.world), "frame {frame}");
        let dbg = |app: &App| {
            (
                format!("{:?}", app.render_world.get::<ExtractedView>()),
                format!("{:?}", app.render_world.get::<ExtractedViewBounds>()),
                sorted_sprites(app),
            )
        };
        assert_eq!(dbg(&plain), dbg(&with), "frame {frame}");
        let plan = |app: &App| {
            let view = app.render_world.get::<ExtractedView>().unwrap();
            OutputPlan::new(
                &view.viewport,
                UVec2::new(1280, 720),
                wgpu::TextureFormat::Rgba8UnormSrgb,
                8192,
            )
            .layout
        };
        assert_eq!(plan(&plain), plan(&with));
    }
    let d = with.resources.get::<CameraRigDiagnostics>().unwrap();
    assert_eq!(d.steps, 0, "no rig, no step");
    // The CameraFollow marker is untouched.
    let mut q = with.world.query::<&CameraFollow>();
    assert_eq!(*q.iter().next().unwrap(), CameraFollow::default());
}

// -------------------------------------------------------------------------- timing pins

fn path(t: u64) -> Vec2 {
    let t = t as f32;
    Vec2::new(
        200.0 + t * 1.75 - (t * 0.01).floor() * 40.0,
        150.0 + (t % 90.0) * 0.5,
    )
}

fn timing_app(fixed_hz: f64) -> App {
    let mut app = new_app(fixed_hz, 1);
    spawn_target(&mut app, path(0), true);
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 9.0 },
            dead_zone: Vec2::new(4.0, 3.0),
            max_speed: Some(500.0),
            offset: Vec2::new(0.0, -16.0),
        },
        lookahead: LookaheadConfig {
            enabled: true,
            max_lead: Vec2::new(30.0, 20.0),
            engage: Engage::Speed {
                min: 1.0,
                ticks: 10,
            },
            ..LookaheadConfig::default()
        },
        shake: ShakeConfig {
            max_starts_per_s: 8,
            ..ShakeConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let cam = spawn_rig_camera(&mut app, path(0), cfg);
    app.world
        .get::<&mut CameraRigComponent>(cam)
        .unwrap()
        .0
        .enable_trace(2000);
    app.add_system(Stage::FixedUpdate, tick_mover(path));
    // Kicks from a fixed stage.
    app.add_system(Stage::FixedUpdate, |_, res| {
        let tick = res.get::<Time>().map_or(0, Time::fixed_tick_count);
        if tick % 45 == 7
            && let Some(q) = res.get_mut::<CameraCommandQueue>()
        {
            q.push(CameraCommand::Kick(KickEvent {
                preset: KickPreset {
                    x: vec![2, -1, 1, 0],
                    y: vec![1, 0, -1],
                    hold_ticks: 2,
                },
                mirror_x: tick % 2 == 0,
            }));
        }
    });
    // One stamped command from Update, on the first frame.
    let mut sent = false;
    app.add_system(Stage::Update, move |_, res| {
        if !sent && let Some(q) = res.get_mut::<CameraCommandQueue>() {
            sent = true;
            q.push_at(
                200,
                CameraCommand::SetBounds {
                    rect: Some((Vec2::new(0.0, 0.0), Vec2::new(1400.0, 900.0))),
                    transition: BoundsTransition::Blend { ticks: 20 },
                },
            );
        }
    });
    app.add_plugin(CameraRigPlugin);
    app
}

fn run_until(app: &mut App, ticks: u64, mut dt: impl FnMut(usize) -> Duration) {
    let mut frame = 0;
    while fixed_ticks(app) < ticks {
        app.tick_frame_with_dt(dt(frame));
        frame += 1;
    }
}

#[test]
fn frame_rate_independent() {
    let first_600 = |app: &App| {
        let rig = rig_of(&app.world);
        let text = rig.trace().unwrap().to_text();
        text.lines().take(602).collect::<Vec<_>>().join("\n")
    };
    let mut reference = None;
    for hz in [30.0f64, 60.0, 144.0, 240.0] {
        let mut app = timing_app(60.0);
        run_until(&mut app, 600, |_| Duration::from_secs_f64(1.0 / hz));
        let t = first_600(&app);
        match &reference {
            None => reference = Some(t),
            Some(r) => assert_eq!(&t, r, "{hz} Hz"),
        }
    }
    let mut lcg = 12345u64;
    let mut app = timing_app(60.0);
    run_until(&mut app, 600, |_| {
        lcg = lcg.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let u = (lcg >> 40) as f64 / (1u64 << 24) as f64;
        Duration::from_secs_f64(1.0 / 240.0 + u * (1.0 / 25.0 - 1.0 / 240.0))
    });
    assert_eq!(
        &first_600(&app),
        reference.as_ref().unwrap(),
        "jittered pacing"
    );
    // The stamped Update command applied at tick 200 and the kicks showed.
    let text = reference.unwrap();
    assert!(
        text.lines()
            .skip(2)
            .any(|l| l.split(' ').nth(3) != Some("0")),
        "kicks show"
    );
}

#[test]
fn command_queue_survives_zero_step_frames() {
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, Vec2::new(300.0, 200.0), true);
    spawn_rig_camera(
        &mut app,
        Vec2::new(300.0, 200.0),
        CameraRigConfig::hard_lock(),
    );
    app.add_plugin(CameraRigPlugin);
    let dt = Duration::from_secs_f64(1.0 / 240.0);
    // Reach a frame right after a fixed step.
    while fixed_ticks(&app) < 3 {
        app.tick_frame_with_dt(dt);
    }
    let start = fixed_ticks(&app);
    // A frame with no fixed step: the kick waits in the rig, it is not lost.
    queue(&mut app).push(CameraCommand::Kick(KickEvent {
        preset: KickPreset {
            x: vec![3, 3, 3],
            y: vec![],
            hold_ticks: 2,
        },
        mirror_x: false,
    }));
    app.tick_frame_with_dt(dt);
    assert_eq!(fixed_ticks(&app), start, "no step this frame");
    assert_eq!(rig_of(&app.world).pose().shake, IVec2::ZERO);
    while fixed_ticks(&app) == start {
        app.tick_frame_with_dt(dt);
    }
    assert_eq!(
        rig_of(&app.world).pose().shake,
        IVec2::new(3, 0),
        "applied at the next step"
    );
    // A cut on a zero-step frame moves Camera2d in that frame's PostUpdate.
    let before = fixed_ticks(&app);
    queue(&mut app).push(CameraCommand::Cut {
        focus: glam::Vec3::new(1000.0, 1000.0, 0.0),
    });
    app.tick_frame_with_dt(dt);
    assert_eq!(fixed_ticks(&app), before);
    assert_eq!(camera(&app.world).position, Vec2::new(1003.0, 1000.0));
}

#[test]
fn rig_step_is_last_and_lock_has_zero_lag() {
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, path(0), true);
    spawn_rig_camera(&mut app, path(0), CameraRigConfig::hard_lock());
    app.add_system(Stage::FixedUpdate, tick_mover(path));
    app.add_plugin(CameraRigPlugin);
    for _ in 0..300 {
        app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / 60.0));
        let tick = fixed_ticks(&app);
        assert_eq!(
            camera(&app.world).position,
            path(tick).round(),
            "tick {tick}"
        );
    }
    let d = app.resources.get::<CameraRigDiagnostics>().unwrap();
    assert_eq!(d.late_target_moves, 0);
    assert!(d.steps >= 299);
}

#[test]
fn late_mover_is_reported() {
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, path(0), true);
    spawn_rig_camera(&mut app, path(0), CameraRigConfig::hard_lock());
    app.add_plugin(CameraRigPlugin);
    // Registered after the plugin: the rig sees last tick's position.
    app.add_system(Stage::FixedPostUpdate, tick_mover(path));
    let mut lagged = 0;
    for _ in 0..120 {
        app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / 60.0));
        let tick = fixed_ticks(&app);
        if tick > 1 && camera(&app.world).position == path(tick - 1).round() {
            lagged += 1;
        }
    }
    assert!(lagged > 100, "one-tick lag: {lagged}");
    let d = app.resources.get::<CameraRigDiagnostics>().unwrap();
    assert!(d.late_target_moves > 100, "{d:?}");
}

// ----------------------------------------------------------------- interpolation pins

/// The packed quad origin of the target sprite in scene-target texels for the current frame.
fn quad_texel(app: &App, output: UVec2) -> (IVec2, Vec2) {
    let view = app.render_world.get::<ExtractedView>().unwrap();
    let layout = ViewportLayout::compute(&view.viewport, output);
    let n = view.camera.zoom * layout.scene_density;
    let scene = SceneView::new(view.camera.position, n, layout.scene_size());
    let sprites = app.render_world.get::<ExtractedSprites>().unwrap();
    let s = &sprites.sprites[0];
    let inst = pack_sprite_instance_for_zoom(s, SPRITE, n).unwrap();
    let origin = Vec2::from(inst.origin) * n as f32;
    let q = origin.as_ivec2() - scene.target_origin_texels();
    assert_eq!(origin, origin.round());
    (q, scene.snap.frac)
}

fn interp_app(fixed_hz: f64, density: u32, start: Vec2, step: Vec2) -> App {
    let mut app = new_app(fixed_hz, density);
    spawn_target(&mut app, start, true);
    let layout = ViewportLayout::compute(&viewport(density), UVec2::new(1280, 720));
    app.insert_resource(CameraRigView(camera_view_info(&layout, 1)));
    let cam = spawn_rig_camera(&mut app, start, CameraRigConfig::interpolated_lock());
    app.world
        .get::<&mut CameraRigComponent>(cam)
        .unwrap()
        .0
        .command(engine_camera::StampedCommand::now(CameraCommand::Cut {
            focus: start.extend(0.0),
        }));
    app.add_system(Stage::FixedUpdate, move |world, res| {
        let tick = res.get::<Time>().map_or(0, Time::fixed_tick_count);
        for (t, _) in world.query_mut::<(&mut Transform, &Mover)>() {
            let p = start + step * tick as f32;
            t.position.x = p.x;
            t.position.y = p.y;
        }
    });
    app.add_plugin(CameraRigPlugin);
    app.add_extract_system(extract_sprites);
    app
}

#[test]
fn lock_interpolated_target_still() {
    // 0.37 px/tick at 144 Hz, positive and negative coordinates; 1 px/tick with α exactly 0.5
    // (64 Hz fixed, 128 Hz frames) at negative coordinates, where `round` and the packer's
    // `floor(x + 0.5)` differ on ties.
    let cases = [
        (
            60.0f64,
            144.0f64,
            Vec2::new(300.0, 200.0),
            Vec2::new(0.37, 0.0),
        ),
        (60.0, 144.0, Vec2::new(-490.0, -300.0), Vec2::new(0.37, 0.0)),
        (64.0, 128.0, Vec2::new(-400.0, -300.0), Vec2::new(1.0, 0.0)),
        (64.0, 128.0, Vec2::new(-300.0, -400.0), Vec2::new(0.0, 1.0)),
    ];
    for (fixed_hz, frame_hz, start, step) in cases {
        for density in [1u32, 2] {
            let mut app = interp_app(fixed_hz, density, start, step);
            let mut first = None;
            let mut halves = 0;
            for frame in 0..400 {
                app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / frame_hz));
                let alpha = app.resources.get::<Time>().unwrap().fixed_alpha();
                if alpha == 0.5 {
                    halves += 1;
                }
                let (q, frac) = quad_texel(&app, UVec2::new(1280, 720));
                assert_eq!(frac, Vec2::ZERO, "frame {frame} D {density} {start:?}");
                match first {
                    None => first = Some(q),
                    Some(f) => assert_eq!(q, f, "frame {frame} D {density} {start:?} α {alpha}"),
                }
            }
            if fixed_hz == 64.0 {
                assert!(halves > 100, "α 0.5 frames: {halves}");
            }
        }
    }
}

#[test]
fn spring_interpolated_jitter_bounded() {
    let mut app = new_app(60.0, 1);
    let start = Vec2::new(100.0, 100.0);
    spawn_target(&mut app, start, true);
    let output = UVec2::new(1280, 720);
    let layout = ViewportLayout::compute(&viewport(1), output);
    let ts = layout.texel_upscale().unwrap();
    assert_eq!(ts, 2);
    app.insert_resource(CameraRigView(camera_view_info(&layout, 1)));
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 8.0 },
            ..FollowConfig::default()
        },
        interpolate: true,
        ..CameraRigConfig::default()
    };
    spawn_rig_camera(&mut app, start, cfg);
    app.add_system(
        Stage::FixedUpdate,
        tick_mover(|t| {
            Vec2::new(
                100.0 + t as f32 * 1.3,
                100.0 + (t as f32 * 0.05).floor() * 3.0,
            )
        }),
    );
    app.add_plugin(CameraRigPlugin);
    app.add_extract_system(extract_sprites);
    let half_n = (layout.scene_size() / 2).as_vec2();
    for frame in 0..600 {
        app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / 144.0));
        let view = app.render_world.get::<ExtractedView>().unwrap();
        let c = view.camera.position;
        let scene = SceneView::new(c, 1, layout.scene_size());
        let s = &app.render_world.get::<ExtractedSprites>().unwrap().sprites[0];
        let inst = pack_sprite_instance_for_zoom(s, SPRITE, 1).unwrap();
        let q = Vec2::from(inst.origin) - scene.target_origin_texels().as_vec2();
        let shift = sub_pixel_shift(scene.snap.frac, ts);
        // Composite: pixel d shows target texel (d + shift) / ts + 1.
        let phys = (q - Vec2::ONE) * ts as f32 - shift.as_vec2();
        let cont = ((s.translation.truncate() - PIVOT) - c + half_n) * ts as f32;
        let err = (phys - cont).abs();
        assert!(
            err.x <= ts as f32 / 2.0 + 0.5 && err.y <= ts as f32 / 2.0 + 0.5,
            "frame {frame}: {err:?}"
        );
    }
}

#[test]
fn cut_resets_interpolation() {
    let mut app = interp_app(60.0, 1, Vec2::new(50.0, 50.0), Vec2::new(0.7, 0.3));
    for _ in 0..30 {
        app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / 144.0));
    }
    let ticks = fixed_ticks(&app);
    queue(&mut app).push(CameraCommand::Cut {
        focus: glam::Vec3::new(900.0, 700.0, 0.0),
    });
    // A frame with no step: the camera jumps at once and does not lerp across the cut.
    app.tick_frame_with_dt(Duration::ZERO);
    assert_eq!(fixed_ticks(&app), ticks);
    let rig = rig_of(&app.world);
    let pose = rig.pose();
    assert_eq!(rig.previous_pose(), pose);
    for a in [0.0f32, 0.25, 0.5, 0.99, 1.0] {
        assert_eq!(rig.sample(a), pose, "α {a}");
    }
    assert_eq!(camera(&app.world).position, pose.position());
    assert_eq!(pose.center, Vec2::new(900.0, 700.0));
}

// ------------------------------------------------------------------- views and prefs

fn expand(density: u32) -> ViewportConfig {
    ViewportConfig {
        internal_size: UVec2::new(640, 360),
        scaling_mode: ScalingMode::Expand,
        min_view_size: Some(UVec2::new(568, 320)),
        max_view_size: Some(UVec2::new(880, 400)),
        sharp_upscale_below_scale: Some(2),
        scene_density: density,
        ..ViewportConfig::default()
    }
}

#[test]
fn camera_view_info_matches_layout() {
    let l = ViewportLayout::compute(&expand(1), UVec2::new(1280, 720));
    let v = camera_view_info(&l, 1);
    assert_eq!(v.texel_upscale, Some(2));
    assert_eq!(
        (v.logical_size, v.scale, v.scene_density),
        (l.logical_size, 2, 1)
    );
    assert_eq!(ViewInfo::from(&l), v);
    let l = ViewportLayout::compute(&expand(2), UVec2::new(1920, 1080));
    let v = camera_view_info(&l, 3);
    assert_eq!(
        (v.texel_upscale, v.scale, v.scene_density, v.camera_zoom),
        (None, 3, 2, 3)
    );
    let l = ViewportLayout::compute(&expand(1), UVec2::new(960, 540));
    let v = camera_view_info(&l, 0);
    assert!(v.fractional);
    assert_eq!(v.camera_zoom, 1);
    assert_eq!(v.logical_size, UVec2::new(640, 360));
}

#[test]
fn view_info_zoomed_matches_layout_zoomed() {
    for (w, h) in [
        (1280, 720),
        (1280, 800),
        (1600, 900),
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
    ] {
        for density in [1, 2] {
            let l = ViewportLayout::compute(&expand(density), UVec2::new(w, h));
            for z in [1u32, 2] {
                for k in 1..=l.zoom_scales(1.6).count() as u32 {
                    assert_eq!(
                        camera_view_info(&l, z).zoomed(k),
                        camera_view_info(&l.zoomed(k), z),
                        "{w}x{h} D {density} k {k}"
                    );
                }
            }
        }
    }
}

#[test]
fn shake_add_keeps_camera_snap_frac() {
    let mut x = 0x1234_5678_9ABC_DEF0u64;
    let mut next = || {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    for _ in 0..20_000 {
        let c = Vec2::new(
            ((next() % (120_000 * 256)) as f32 - 60_000.0 * 256.0) / 256.0,
            ((next() % (120_000 * 256)) as f32 - 60_000.0 * 256.0) / 256.0,
        );
        let s = Vec2::new((next() % 9) as f32 - 4.0, (next() % 9) as f32 - 4.0);
        for n in [1.0f32, 2.0, 4.0] {
            let a = CameraSnap::split((c + s) * n).frac;
            let b = CameraSnap::split(c * n).frac;
            assert_eq!(
                (a.x.to_bits(), a.y.to_bits()),
                (b.x.to_bits(), b.y.to_bits()),
                "{c:?} {s:?}"
            );
        }
    }
}

fn prefs_app(reduced: bool) -> (App, Entity) {
    let mut app = new_app(60.0, 1);
    if let Some(v) = app.resources.get_mut::<ViewportConfig>() {
        v.reduced_motion = reduced;
    }
    let target = spawn_target(&mut app, Vec2::new(500.0, 500.0), true);
    let cfg = CameraRigConfig {
        lookahead: LookaheadConfig {
            enabled: true,
            max_lead: Vec2::new(40.0, 20.0),
            engage: Engage::Speed { min: 1.0, ticks: 3 },
            ..LookaheadConfig::default()
        },
        ..CameraRigConfig::hard_lock()
    };
    spawn_rig_camera(&mut app, Vec2::new(500.0, 500.0), cfg);
    app.add_system(
        Stage::FixedUpdate,
        tick_mover(|t| Vec2::new(500.0 + t as f32 * 3.0, 500.0)),
    );
    app.add_plugin(CameraRigPlugin);
    (app, target)
}

fn kick() -> CameraCommand {
    CameraCommand::Kick(KickEvent {
        preset: KickPreset {
            x: vec![2; 8],
            y: vec![],
            hold_ticks: 2,
        },
        mirror_x: false,
    })
}

#[test]
fn reduced_motion_maps_to_prefs() {
    let (mut app, _) = prefs_app(true);
    let dt = Duration::from_secs_f64(1.0 / 60.0);
    for i in 0..60 {
        if i % 10 == 0 {
            queue(&mut app).push(kick());
        }
        app.tick_frame_with_dt(dt);
        let pose = rig_of(&app.world).pose();
        assert_eq!(
            (pose.shake, pose.lead),
            (IVec2::ZERO, Vec2::ZERO),
            "frame {i}"
        );
    }
    // An explicit preference resource wins over the viewport switch.
    app.insert_resource(CameraMotionPrefs::FULL);
    queue(&mut app).push(kick());
    let mut shook = false;
    let mut led = false;
    for _ in 0..20 {
        app.tick_frame_with_dt(dt);
        let pose = rig_of(&app.world).pose();
        shook |= pose.shake != IVec2::ZERO;
        led |= pose.lead != Vec2::ZERO;
    }
    assert!(shook && led);
    // And without reduced motion the default mapping is full motion.
    let (mut app, _) = prefs_app(false);
    queue(&mut app).push(kick());
    app.tick_frame_with_dt(dt);
    assert_eq!(rig_of(&app.world).pose().shake, IVec2::new(2, 0));
}

/// The zoom reaches `CameraZoom` (P1a masked it until the render path existed): the rig's
/// steps and its `max_ratio` in thousandths, with the bounds clamped to the zoomed extents.
/// Reduced motion drops it back to 0.
#[test]
fn zoom_reaches_camera_zoom() {
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, Vec2::new(500.0, 500.0), true);
    let layout = ViewportLayout::compute(&expand(1), UVec2::new(3840, 2160));
    app.insert_resource(CameraRigView(camera_view_info(&layout, 1)));
    let cam = spawn_rig_camera(
        &mut app,
        Vec2::new(500.0, 500.0),
        CameraRigConfig::default(),
    );
    app.add_plugin(CameraRigPlugin);
    queue(&mut app).push(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
        transition: BoundsTransition::Cut,
    });
    queue(&mut app).push(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Steps(2),
        mode: ZoomMode::Cut,
    }));
    for _ in 0..10 {
        app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / 60.0));
    }
    let zoom = *app.world.get::<&CameraZoom>(cam).unwrap();
    assert_eq!(
        zoom,
        CameraZoom {
            steps: 2,
            max_ratio_milli: Some(1500),
        }
    );
    assert_eq!(zoom.max_ratio(), 1.5);
    let rig = rig_of(&app.world);
    assert_eq!(rig.pose().zoom_steps, 2);
    let (lo, hi) = rig.snapshot().limits.unwrap();
    let v = camera_view_info(&layout, 1).zoomed(2);
    assert_eq!(v, camera_view_info(&layout.zoomed(2), 1));
    assert!(v.logical_size.cmplt(layout.logical_size).all());
    let (h_lo, h_hi) = v.half_extents(engine_camera::BoundsExtents::Exact);
    assert_eq!(
        (lo, hi),
        (Vec2::ZERO + h_lo, Vec2::splat(2000.0) - h_hi),
        "zoomed extents"
    );
    // Reduced motion ignores zoom: the steps drop to 0 and so does the component.
    app.insert_resource(CameraMotionPrefs::REDUCED);
    app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / 60.0));
    assert_eq!(app.world.get::<&CameraZoom>(cam).unwrap().steps, 0);
    assert_eq!(rig_of(&app.world).pose().zoom_steps, 0);
}

/// A rig whose camera has no `CameraZoom` does not zoom: nothing would draw the zoom (the
/// renderer reads only `CameraZoom`), so the adapter masks zoom for that rig, and its bounds
/// keep the unzoomed extents the frame is drawn with (the zoomed ones would show the outside
/// of the level at its edges). Adding the component lets the next request through; removing
/// it drops the rig back to 0 steps.
#[test]
fn zoom_needs_a_camera_zoom_component() {
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, Vec2::new(5.0, 5.0), true);
    let layout = ViewportLayout::compute(&expand(1), UVec2::new(1920, 1080));
    let view = camera_view_info(&layout, 1);
    app.insert_resource(CameraRigView(view));
    let cam = app.world.spawn((
        Camera2d::new(Vec2::new(5.0, 5.0)),
        CameraRigComponent::new(CameraRigConfig::default()),
    ));
    app.add_plugin(CameraRigPlugin);
    app.add_extract_system(extract_view_zoom);
    let zoom_in = |app: &mut App| {
        queue(app).push(CameraCommand::Zoom(ZoomRequest {
            stop: ZoomStop::Steps(1),
            mode: ZoomMode::Cut,
        }));
    };
    queue(&mut app).push(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
        transition: BoundsTransition::Cut,
    });
    zoom_in(&mut app);
    let dt = Duration::from_secs_f64(1.0 / 60.0);
    for _ in 0..20 {
        app.tick_frame_with_dt(dt);
    }
    let (unzoomed, _) = view.half_extents(engine_camera::BoundsExtents::Exact);
    let (zoomed, _) = view
        .zoomed(1)
        .half_extents(engine_camera::BoundsExtents::Exact);
    assert!(zoomed.cmplt(unzoomed).all());
    assert_eq!(rig_of(&app.world).pose().zoom_steps, 0, "no CameraZoom");
    assert_eq!(app.render_world.get::<ExtractedViewZoom>(), None);
    assert_eq!(
        camera_at(&app, cam),
        unzoomed,
        "the level's corner at the unzoomed frame's corner"
    );
    // With the component the same request zooms, and the bounds use the zoomed extents.
    app.world.insert_one(cam, CameraZoom::default()).unwrap();
    zoom_in(&mut app);
    for _ in 0..5 {
        app.tick_frame_with_dt(dt);
    }
    assert_eq!(rig_of(&app.world).pose().zoom_steps, 1);
    assert_eq!(app.world.get::<&CameraZoom>(cam).unwrap().steps, 1);
    assert_eq!(
        app.render_world.get::<ExtractedViewZoom>().map(|z| z.steps),
        Some(1)
    );
    assert_eq!(camera_at(&app, cam), zoomed);
    // Without it again, the rig drops back to 0 steps and the unzoomed extents.
    app.world.remove_one::<CameraZoom>(cam).unwrap();
    for _ in 0..5 {
        app.tick_frame_with_dt(dt);
    }
    assert_eq!(rig_of(&app.world).pose().zoom_steps, 0);
    assert_eq!(app.render_world.get::<ExtractedViewZoom>(), None);
    assert_eq!(camera_at(&app, cam), unzoomed);
}

/// `CameraZoom::ratio_milli` never rounds a ratio down, so the renderer's clamp allows at least
/// every step the rig allowed for the same layout.
#[test]
fn camera_zoom_ratio_milli_never_loses_a_step() {
    for (r, m) in [
        (1.0f32, 1000u32),
        (1.25, 1250),
        (1.5, 1500),
        (1.6, 1600),
        (2.0, 2000),
        (8.0, 8000),
        (20.0, 8000),
        (0.5, 1000),
        (f32::NAN, 1000),
        (f32::INFINITY, 1000),
    ] {
        assert_eq!(CameraZoom::ratio_milli(r), m, "{r}");
    }
    assert_eq!(
        CameraZoom::default().max_ratio(),
        CameraZoom::UNCLAMPED_RATIO
    );
    let mut r = 1.0f32;
    while r <= 8.0 {
        for ratio in [r, 4.0 / 3.0, r + 1.0e-4] {
            let milli = CameraZoom::ratio_milli(ratio);
            let back = CameraZoom {
                steps: 1,
                max_ratio_milli: Some(milli),
            }
            .max_ratio();
            assert!(back >= ratio.min(8.0), "{ratio}: {milli}");
            assert!(
                milli as f32 <= (ratio * 1000.0).ceil() + 1.0,
                "{ratio}: {milli}"
            );
            for s in 1..=12u32 {
                for d in 1..=3u32 {
                    assert!(
                        engine_camera::allowed_zoom_scales(s, d, back).count()
                            >= engine_camera::allowed_zoom_scales(s, d, ratio).count(),
                        "{ratio} S {s} D {d}"
                    );
                }
            }
        }
        r += 0.0137;
    }
}

fn extracted_zoom(app: &mut App) -> Option<ExtractedViewZoom> {
    extract_view_zoom(&app.world, &app.resources, &mut app.render_world);
    app.render_world.get::<ExtractedViewZoom>().copied()
}

/// `extract_view_zoom` inserts `ExtractedViewZoom` only while the rendered camera (the one
/// `extract_sprites` frames) has a `CameraZoom` above 0 steps, and removes it otherwise: no
/// component, 0 steps, no camera, or a rig removed from a camera the adapter zoomed.
#[test]
fn extract_removes_zoom() {
    let mut app = new_app(60.0, 1);
    assert_eq!(extracted_zoom(&mut app), None, "no camera");
    let zoom = |steps| CameraZoom {
        steps,
        max_ratio_milli: Some(1600),
    };
    let cam = app
        .world
        .spawn((Camera2d::new(Vec2::new(40.0, 30.0)), zoom(2)));
    assert_eq!(
        extracted_zoom(&mut app),
        Some(ExtractedViewZoom {
            steps: 2,
            max_ratio_milli: Some(1600),
        })
    );
    assert_eq!(
        app.render_world
            .get::<ExtractedViewZoom>()
            .unwrap()
            .max_ratio(),
        1.6
    );
    *app.world.get::<&mut CameraZoom>(cam).unwrap() = zoom(0);
    assert_eq!(extracted_zoom(&mut app), None, "0 steps");
    *app.world.get::<&mut CameraZoom>(cam).unwrap() = zoom(1);
    assert!(extracted_zoom(&mut app).is_some());
    app.world.remove_one::<CameraZoom>(cam).unwrap();
    assert_eq!(extracted_zoom(&mut app), None, "no component");
    app.world.insert_one(cam, zoom(3)).unwrap();
    assert_eq!(extracted_zoom(&mut app).map(|z| z.steps), Some(3));
    app.world.despawn(cam).unwrap();
    app.insert_resource(Camera2d::new(Vec2::ZERO));
    assert_eq!(
        extracted_zoom(&mut app),
        None,
        "camera despawned (resource camera)"
    );

    // Two cameras: the zoom is read from the camera `extract_sprites` renders (the lowest
    // `Entity::to_bits`, here the first spawned in a fresh world).
    let mut app = new_app(60.0, 1);
    let first = app.world.spawn((Camera2d::new(Vec2::new(1.0, 2.0)),));
    let second = app
        .world
        .spawn((Camera2d::new(Vec2::new(3.0, 4.0)), zoom(2)));
    extract_sprites(&app.world, &app.resources, &mut app.render_world);
    assert_eq!(
        app.render_world
            .get::<ExtractedView>()
            .unwrap()
            .camera
            .position,
        Vec2::new(1.0, 2.0)
    );
    assert_eq!(
        extracted_zoom(&mut app),
        None,
        "the rendered camera has no zoom"
    );
    app.world.insert_one(first, zoom(1)).unwrap();
    *app.world.get::<&mut CameraZoom>(second).unwrap() = zoom(0);
    assert_eq!(extracted_zoom(&mut app).map(|z| z.steps), Some(1));

    // A rig removed from a camera the adapter zoomed: the adapter sets the steps back to 0.
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, Vec2::new(500.0, 500.0), true);
    let layout = ViewportLayout::compute(&expand(1), UVec2::new(3840, 2160));
    app.insert_resource(CameraRigView(camera_view_info(&layout, 1)));
    let cam = spawn_rig_camera(
        &mut app,
        Vec2::new(500.0, 500.0),
        CameraRigConfig::default(),
    );
    app.add_plugin(CameraRigPlugin);
    app.add_extract_system(extract_view_zoom);
    queue(&mut app).push(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Steps(1),
        mode: ZoomMode::Cut,
    }));
    let dt = Duration::from_secs_f64(1.0 / 60.0);
    for _ in 0..3 {
        app.tick_frame_with_dt(dt);
    }
    assert_eq!(
        app.render_world.get::<ExtractedViewZoom>().copied(),
        Some(ExtractedViewZoom {
            steps: 1,
            max_ratio_milli: Some(1500),
        }),
        "extracted by the registered system"
    );
    app.world.remove_one::<CameraRigComponent>(cam).unwrap();
    app.tick_frame_with_dt(dt);
    assert_eq!(app.world.get::<&CameraZoom>(cam).unwrap().steps, 0);
    assert_eq!(
        app.render_world.get::<ExtractedViewZoom>(),
        None,
        "rig removed"
    );
    // The camera keeps its last position and is not written again.
    let before = camera_at(&app, cam);
    app.tick_frame_with_dt(dt);
    assert_eq!(camera_at(&app, cam), before);
}

// ------------------------------------------------------------- review fixes (adapter)

fn camera_at(app: &App, e: Entity) -> Vec2 {
    app.world.get::<&Camera2d>(e).expect("camera").position
}

fn diagnostics(app: &App) -> CameraRigDiagnostics {
    *app.resources
        .get::<CameraRigDiagnostics>()
        .expect("diagnostics")
}

/// A spring rig at fixed 30 Hz over a target moving 7 px per tick. With `send`, a no-op
/// `Configure` (the same config, whose `step_secs` is the default 1/60; only `interpolate`
/// differs, which a spring's step never reads, so its arrival can be checked) is queued from
/// that stage once the fixed tick reaches 20.
fn configure_app(send: Option<Stage>) -> (App, Entity) {
    let mut app = new_app(30.0, 1);
    spawn_target(&mut app, Vec2::new(100.0, 200.0), true);
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 8.0 },
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let cam = spawn_rig_camera(&mut app, Vec2::new(100.0, 200.0), cfg.clone());
    app.world
        .get::<&mut CameraRigComponent>(cam)
        .unwrap()
        .0
        .enable_trace(200);
    app.add_system(
        Stage::FixedUpdate,
        tick_mover(|t| Vec2::new(100.0 + 7.0 * t as f32, 200.0)),
    );
    if let Some(stage) = send {
        let mut sent = false;
        app.add_system(stage, move |_, res| {
            let tick = res.get::<Time>().map_or(0, Time::fixed_tick_count);
            if !sent
                && tick >= 20
                && let Some(q) = res.get_mut::<CameraCommandQueue>()
            {
                sent = true;
                q.push(CameraCommand::Configure(Box::new(CameraRigConfig {
                    interpolate: true,
                    ..cfg.clone()
                })));
            }
        });
    }
    app.add_plugin(CameraRigPlugin);
    (app, cam)
}

#[test]
fn queued_configure_runs_at_the_fixed_rate() {
    let run = |send: Option<Stage>| {
        let (mut app, cam) = configure_app(send);
        run_until(&mut app, 60, |_| Duration::from_secs_f64(1.0 / 30.0));
        let h = app.resources.get::<Time>().unwrap().fixed_delta_secs();
        let rig = app.world.get::<&CameraRigComponent>(cam).unwrap().0.clone();
        assert_eq!(rig.config().step_secs.to_bits(), h.to_bits(), "{send:?}");
        assert_eq!(
            rig.config().interpolate,
            send.is_some(),
            "Configure arrived"
        );
        let text = rig.trace().unwrap().to_text();
        text.lines().take(62).collect::<Vec<_>>().join("\n")
    };
    assert_ne!(
        CameraRigConfig::default().step_secs.to_bits(),
        (1.0f32 / 30.0).to_bits(),
        "the payload's step differs from the app's"
    );
    let reference = run(None);
    // Handed over in the step (sent from a fixed stage) and in the apply (sent from Update).
    for stage in [Stage::FixedUpdate, Stage::Update] {
        assert_eq!(run(Some(stage)), reference, "{stage:?}");
    }
}

#[test]
fn rig_without_cut_starts_at_its_camera() {
    let p = Vec2::new(1500.0, 900.0);
    let spring = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 8.0 },
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    };
    for (cfg, frame_hz) in [
        (CameraRigConfig::hard_lock(), 144.0f64),
        (CameraRigConfig::interpolated_lock(), 144.0),
        (spring.clone(), 60.0),
    ] {
        let mut app = new_app(60.0, 1);
        spawn_target(&mut app, p, true);
        let cam = spawn_rig_camera(&mut app, p, cfg.clone());
        app.add_plugin(CameraRigPlugin);
        for frame in 0..60 {
            app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / frame_hz));
            assert_eq!(camera_at(&app, cam), p, "frame {frame} {cfg:?}");
        }
    }
    // A rig inserted on a camera that is already placed keeps it there (no jump to the origin
    // and no pan back).
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, p, true);
    let cam = app.world.spawn((Camera2d::new(p),));
    app.add_plugin(CameraRigPlugin);
    let dt = Duration::from_secs_f64(1.0 / 60.0);
    for _ in 0..5 {
        app.tick_frame_with_dt(dt);
    }
    app.world
        .insert_one(cam, CameraRigComponent::new(spring))
        .unwrap();
    for frame in 0..40 {
        app.tick_frame_with_dt(dt);
        assert_eq!(camera_at(&app, cam), p, "inserted, frame {frame}");
    }
    // The seed keeps the view centre on the camera with a follow offset.
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, p, true);
    let offset = CameraRigConfig {
        follow: FollowConfig {
            offset: Vec2::new(0.0, -16.0),
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let cam = spawn_rig_camera(&mut app, Vec2::new(1500.0, 884.0), offset);
    app.add_plugin(CameraRigPlugin);
    app.tick_frame_with_dt(Duration::ZERO);
    assert_eq!(fixed_ticks(&app), 0);
    assert_eq!(camera_at(&app, cam), Vec2::new(1500.0, 884.0));
    let rig = app.world.get::<&CameraRigComponent>(cam).unwrap().0.clone();
    assert_eq!(rig.pose().focus, glam::Vec3::new(1500.0, 900.0, 0.0));
}

#[test]
fn seed_yields_to_cuts() {
    let p = Vec2::new(1500.0, 900.0);
    let q = Vec2::new(300.0, 200.0);
    // A queued cut applies after the seed, so it wins on the very first frame.
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, q, true);
    let cam = spawn_rig_camera(&mut app, p, CameraRigConfig::interpolated_lock());
    app.add_plugin(CameraRigPlugin);
    queue(&mut app).push(CameraCommand::Cut {
        focus: q.extend(0.0),
    });
    for frame in 0..10 {
        app.tick_frame_with_dt(Duration::from_secs_f64(1.0 / 144.0));
        assert_eq!(camera_at(&app, cam), q, "frame {frame}");
    }
    // A rig cut directly (even to the origin) is not seeded.
    let mut app = new_app(60.0, 1);
    let cam = spawn_rig_camera(&mut app, p, CameraRigConfig::hard_lock());
    app.world
        .get::<&mut CameraRigComponent>(cam)
        .unwrap()
        .0
        .command(engine_camera::StampedCommand::now(CameraCommand::Cut {
            focus: glam::Vec3::ZERO,
        }));
    app.add_plugin(CameraRigPlugin);
    app.tick_frame_with_dt(Duration::ZERO);
    assert_eq!(camera_at(&app, cam), Vec2::ZERO);
    // A camera at the origin (where a new rig already is) is left as it was: no seed.
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, p, true);
    let cam = spawn_rig_camera(&mut app, Vec2::ZERO, CameraRigConfig::hard_lock());
    app.add_plugin(CameraRigPlugin);
    app.tick_frame_with_dt(Duration::ZERO);
    assert_eq!(fixed_ticks(&app), 0);
    let rig = app.world.get::<&CameraRigComponent>(cam).unwrap().0.clone();
    assert!(!rig.has_focus());
    assert_eq!(camera_at(&app, cam), Vec2::ZERO);
}

#[test]
fn entity_order_ignores_generations() {
    let dt = Duration::from_millis(17);
    // Targets: the player keeps the primary role after a respawn in its old slot.
    let mut app = new_app(60.0, 1);
    let player = spawn_target(&mut app, Vec2::new(100.0, 100.0), true);
    let companion = spawn_target(&mut app, Vec2::new(900.0, 900.0), true);
    let cam = spawn_rig_camera(
        &mut app,
        Vec2::new(100.0, 100.0),
        CameraRigConfig::hard_lock(),
    );
    app.add_plugin(CameraRigPlugin);
    for _ in 0..3 {
        app.tick_frame_with_dt(dt);
    }
    assert_eq!(camera_at(&app, cam), Vec2::new(100.0, 100.0));
    app.world.despawn(player).unwrap();
    app.tick_frame_with_dt(dt);
    assert_eq!(camera_at(&app, cam), Vec2::new(900.0, 900.0), "companion");
    let respawned = spawn_target(&mut app, Vec2::new(120.0, 100.0), true);
    assert_eq!(respawned.id(), player.id(), "the freed slot is reused");
    assert!(
        respawned.to_bits() > companion.to_bits(),
        "a newer generation sorts after the companion by bits"
    );
    for _ in 0..3 {
        app.tick_frame_with_dt(dt);
    }
    assert_eq!(
        camera_at(&app, cam),
        Vec2::new(120.0, 100.0),
        "player again"
    );

    // Rigs: queued commands go to the rig in the lowest slot, whatever its generation.
    let mut app = new_app(60.0, 1);
    let a = spawn_rig_camera(
        &mut app,
        Vec2::new(10.0, 10.0),
        CameraRigConfig::hard_lock(),
    );
    let b = spawn_rig_camera(
        &mut app,
        Vec2::new(20.0, 20.0),
        CameraRigConfig::hard_lock(),
    );
    app.add_plugin(CameraRigPlugin);
    app.tick_frame_with_dt(dt);
    app.world.despawn(a).unwrap();
    let a2 = spawn_rig_camera(
        &mut app,
        Vec2::new(30.0, 30.0),
        CameraRigConfig::hard_lock(),
    );
    assert_eq!(a2.id(), a.id());
    assert!(a2.to_bits() > b.to_bits());
    queue(&mut app).push(CameraCommand::Cut {
        focus: glam::Vec3::new(500.0, 500.0, 0.0),
    });
    app.tick_frame_with_dt(dt);
    assert_eq!(camera_at(&app, a2), Vec2::new(500.0, 500.0));
    assert_eq!(camera_at(&app, b), Vec2::new(20.0, 20.0));
}

#[test]
fn teleport_with_a_cut_is_not_a_late_move() {
    let mut app = new_app(60.0, 1);
    spawn_target(&mut app, Vec2::new(100.0, 100.0), true);
    let cam = spawn_rig_camera(
        &mut app,
        Vec2::new(100.0, 100.0),
        CameraRigConfig::hard_lock(),
    );
    app.add_plugin(CameraRigPlugin);
    // Update teleports: with a matching cut on frame 10, without one on frame 20.
    let mut frame = 0u32;
    app.add_system(Stage::Update, move |world, res| {
        frame += 1;
        let to = match frame {
            10 => Some((Vec2::new(2000.0, 2000.0), true)),
            20 => Some((Vec2::new(2500.0, 2000.0), false)),
            _ => None,
        };
        if let Some((p, cut)) = to {
            for (t, _) in world.query_mut::<(&mut Transform, &Mover)>() {
                t.position.x = p.x;
                t.position.y = p.y;
            }
            if cut && let Some(q) = res.get_mut::<CameraCommandQueue>() {
                q.push(CameraCommand::Cut {
                    focus: p.extend(0.0),
                });
            }
        }
    });
    // 17 ms frames: every frame runs at least one fixed step.
    let dt = Duration::from_millis(17);
    for f in 1..=15 {
        app.tick_frame_with_dt(dt);
        if f >= 10 {
            assert_eq!(camera_at(&app, cam), Vec2::new(2000.0, 2000.0), "frame {f}");
        }
    }
    assert_eq!(
        diagnostics(&app).late_target_moves,
        0,
        "a teleport with its cut"
    );
    for _ in 16..=25 {
        app.tick_frame_with_dt(dt);
    }
    assert_eq!(
        diagnostics(&app).late_target_moves,
        1,
        "a teleport without a cut"
    );
}

#[test]
fn commands_wait_for_a_deferred_rig() {
    let mut app = new_app(60.0, 1);
    let p = Vec2::new(950.0, 580.0);
    let target = spawn_target(&mut app, p, true);
    // `step_started` is a one-shot that the rig step clears: with no rig it stays set.
    app.world
        .get::<&mut CameraFollow>(target)
        .unwrap()
        .step_started = true;
    let plain = app.world.spawn((
        Camera2d::new(Vec2::new(5.0, 5.0)),
        CameraZoom {
            steps: 3,
            max_ratio_milli: None,
        },
    ));
    app.add_plugin(CameraRigPlugin);
    let mut sent = false;
    app.add_system(Stage::Update, move |_, res| {
        if !sent && let Some(q) = res.get_mut::<CameraCommandQueue>() {
            sent = true;
            q.push(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(1000.0, 600.0))),
                transition: BoundsTransition::Cut,
            });
            q.push(CameraCommand::Cut {
                focus: p.extend(0.0),
            });
        }
    });
    let dt = Duration::from_millis(17);
    for _ in 0..10 {
        app.tick_frame_with_dt(dt);
    }
    // No rig: nothing is written, and the commands wait.
    assert_eq!(
        *app.world.get::<&Camera2d>(plain).unwrap(),
        Camera2d::new(Vec2::new(5.0, 5.0))
    );
    assert_eq!(
        *app.world.get::<&CameraZoom>(plain).unwrap(),
        CameraZoom {
            steps: 3,
            max_ratio_milli: None,
        }
    );
    assert!(app.world.get::<&CameraFollow>(target).unwrap().step_started);
    assert_eq!(queue(&mut app).0.len(), 2);
    assert_eq!(diagnostics(&app).commands_without_rig, 0);
    assert_eq!(diagnostics(&app).steps, 0);
    // The rig camera is spawned later (a deferred spawn) and gets the bounds and the cut.
    let cam = spawn_rig_camera(&mut app, Vec2::ZERO, CameraRigConfig::hard_lock());
    app.tick_frame_with_dt(dt);
    assert!(queue(&mut app).0.is_empty());
    // 640x360 view on a 1000x600 map: x in [320, 680], y in [180, 420].
    assert_eq!(camera_at(&app, cam), Vec2::new(680.0, 420.0));
    assert_eq!(diagnostics(&app).commands_without_rig, 0);
}

#[test]
fn queue_without_rig_keeps_the_newest_commands() {
    let mut app = new_app(60.0, 1);
    app.add_plugin(CameraRigPlugin);
    let extra = 6;
    for i in 0..(MAX_PENDING_COMMANDS + extra) {
        queue(&mut app).push_at(
            i as u64,
            CameraCommand::ZoomReset {
                mode: ZoomMode::Cut,
            },
        );
    }
    let dt = Duration::from_millis(17);
    app.tick_frame_with_dt(dt);
    let kept: Vec<Option<u64>> = queue(&mut app).0.iter().map(|c| c.at_tick).collect();
    assert_eq!(kept.len(), MAX_PENDING_COMMANDS);
    assert_eq!(kept[0], Some(extra as u64), "the oldest were dropped");
    assert_eq!(
        kept[MAX_PENDING_COMMANDS - 1],
        Some((MAX_PENDING_COMMANDS + extra - 1) as u64)
    );
    assert_eq!(diagnostics(&app).commands_without_rig, extra as u64);
    for _ in 0..3 {
        app.tick_frame_with_dt(dt);
    }
    assert_eq!(queue(&mut app).0.len(), MAX_PENDING_COMMANDS);
    assert_eq!(diagnostics(&app).commands_without_rig, extra as u64);
}

fn crop_config(internal: UVec2, density: u32) -> ViewportConfig {
    ViewportConfig {
        internal_size: internal,
        scaling_mode: ScalingMode::IntegerCrop,
        scene_density: density,
        ..ViewportConfig::default()
    }
}

#[test]
fn integer_crop_view_contains_the_visible_scene() {
    let mut checked = 0;
    for internal in [
        UVec2::new(640, 360),
        UVec2::new(641, 361),
        UVec2::new(320, 180),
        UVec2::new(427, 240),
    ] {
        for density in [1u32, 2, 3] {
            let cfg = crop_config(internal, density);
            for w in (97..=4100u32).step_by(53) {
                for h in [97u32, 360, 599, 768, 800, 1080, 1441, 2160] {
                    let surface = UVec2::new(w, h);
                    let l = ViewportLayout::compute(&cfg, surface);
                    let v = camera_view_info_for_mode(&l, ScalingMode::IntegerCrop, 1);
                    // Only the logical size and the crop data (zoom steps only) differ from
                    // the full view.
                    assert_eq!(
                        v.crop,
                        Some(ViewCrop {
                            surface_size: surface,
                            full_logical_size: l.logical_size,
                        })
                    );
                    assert_eq!(
                        ViewInfo {
                            logical_size: l.logical_size,
                            crop: None,
                            ..v
                        },
                        camera_view_info(&l, 1)
                    );
                    // Per axis, in units of 1 / (S·D) world px at camera zoom 1: the scene's
                    // centre is floor(L·D/2) texels into the aperture, and the surface shows
                    // aperture pixels [-o, P - o).
                    for a in 0..2 {
                        let (big_l, p) = (i64::from(l.logical_size[a]), i64::from(surface[a]));
                        let (s, d) = (i64::from(l.scale), i64::from(density));
                        let o = i64::from(l.dst_origin[a]);
                        let centre = (big_l * d / 2) * s;
                        let lo_true = centre + o * d;
                        let hi_true = (p - o) * d - centre;
                        let vis = i64::from(v.logical_size[a]);
                        let lo = (vis * d / 2) * s;
                        let hi = vis * d * s - lo;
                        let ctx = format!("{internal} D {density} {surface} axis {a}");
                        assert!(lo >= lo_true && hi >= hi_true, "outside shown: {ctx}");
                        // At most 1.5 logical px of the scene's visible edge stay cropped.
                        assert!(
                            2 * (lo - lo_true) <= 3 * s * d && 2 * (hi - hi_true) <= 3 * s * d,
                            "{ctx}"
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 5000, "{checked}");
    // Letterbox and Expand are unchanged, also in small windows where they crop as well.
    for density in [1u32, 2] {
        for mode in [ScalingMode::Letterbox, ScalingMode::Expand] {
            for sharp in [None, Some(2)] {
                let cfg = ViewportConfig {
                    scaling_mode: mode,
                    sharp_upscale_below_scale: sharp,
                    ..crop_config(UVec2::new(640, 360), density)
                };
                for (w, h) in [
                    (300, 200),
                    (700, 300),
                    (1280, 720),
                    (1366, 768),
                    (3840, 2160),
                ] {
                    let l = ViewportLayout::compute(&cfg, UVec2::new(w, h));
                    for z in [1u32, 2] {
                        assert_eq!(
                            camera_view_info_for_mode(&l, mode, z),
                            camera_view_info(&l, z),
                            "{mode:?} {w}x{h}"
                        );
                    }
                }
            }
        }
    }
}

/// The world span `[lo, hi)` per axis (world px, camera zoom 1) the surface shows when the
/// renderer draws `layout` (on an exact texel upscale, zoomed or not) with the camera at
/// `camera`, from the renderer's own placement: the scene view `floor(N/2)` texels from the
/// camera (`SceneView::new`), the sub-pixel shift `round(frac · S/D)` (`sub_pixel_shift`) and
/// the aperture origin. Each end is checked against the texel `composite_source_texel`
/// samples at the surface's first and last pixel.
fn shown_world_span(layout: &ViewportLayout, camera: Vec2) -> [(f64, f64); 2] {
    let ts = layout.texel_upscale().expect("an exact texel upscale");
    let view = SceneView::new(camera, layout.scene_density, layout.scene_size());
    let shift = sub_pixel_shift(view.snap.frac, ts);
    let last = layout.surface_size.as_ivec2() - IVec2::ONE;
    let first_texel = composite_source_texel(layout, shift, IVec2::ZERO).expect("first pixel");
    let last_texel = composite_source_texel(layout, shift, last).expect("last pixel");
    let (ts, scale) = (i64::from(ts), f64::from(layout.scale));
    std::array::from_fn(|a| {
        // Physical px from world texel 0: surface pixel `p` is `origin·ts + shift − o + p`, in
        // world texel `floor(that / ts)` (scene target texel 0 is the margin).
        let origin = i64::from(view.snap.texel_origin[a]);
        let lo = origin * ts + i64::from(shift[a]) - i64::from(layout.dst_origin[a]);
        let hi = lo + i64::from(layout.surface_size[a]);
        assert_eq!(origin - 1 + i64::from(first_texel[a]), lo.div_euclid(ts));
        assert_eq!(
            origin - 1 + i64::from(last_texel[a]),
            (hi - 1).div_euclid(ts)
        );
        (lo as f64 / scale, hi as f64 / scale)
    })
}

/// Per axis `(leak, hidden)` of `view` against the frame the renderer draws for `layout` with
/// the camera at `camera`: `leak` is how far (physical px) the surface shows past the view's
/// `BoundsExtents::Exact` extents, which is the outside of the level when the bounds clamp
/// holds the camera at that edge; `hidden` is how much of the level's edge (world px) the
/// extents keep off the surface. Each is the worse of the two sides.
fn crop_containment(view: &ViewInfo, layout: &ViewportLayout, camera: Vec2) -> [(f64, f64); 2] {
    let (h_lo, h_hi) = view.half_extents(engine_camera::BoundsExtents::Exact);
    let shown = shown_world_span(layout, camera);
    let scale = f64::from(layout.scale);
    std::array::from_fn(|a| {
        let c = f64::from(camera[a]);
        let (lo, hi) = (c - f64::from(h_lo[a]), c + f64::from(h_hi[a]));
        let (shown_lo, shown_hi) = shown[a];
        (
            (lo - shown_lo).max(shown_hi - hi) * scale,
            (shown_lo - lo).max(hi - shown_hi),
        )
    })
}

/// The most of the level's edge (world px) an `IntegerCrop` view keeps off the surface, by
/// density, zoomed or not (the sup over every camera phase, from the exact per-axis analysis
/// of the swept sizes; the sweep below measures it).
fn crop_hidden_bound(density: u32, zoomed: bool) -> f64 {
    match (density, zoomed) {
        (1 | 3, true) => 11.0 / 6.0,
        (1, false) => 1.75,
        (2, _) | (3, false) => 1.25,
        _ => 1.125,
    }
}

/// Zoomed views under `Letterbox` and `IntegerCrop` (`Expand` is pinned by
/// `view_info_zoomed_matches_layout_zoomed`).
/// - `Letterbox`: the rig's zoomed view equals the view of the zoomed layout.
/// - `IntegerCrop`: `camera_view_info_for_mode(..).zoomed(k)` against the frame the renderer
///   draws for `layout.zoomed(k)` (`shown_world_span`), at every camera phase on a 1/256 world
///   px grid (so the sub-pixel shift takes its values) and on both axes: odd and even internal
///   sizes, densities 1 to 4, cropped and uncropped axes, steps 1 to 3 and the last step of max
///   ratio 8, and the unzoomed view. Besides the surface grid it sweeps every surface within
///   2·S below `B·S` at S 1 to 6, where the crop view cuts no axis (it is the whole layout) and
///   the zoomed view still needs the parity step on some axes (counted: at least one; without
///   it 321×181 in 1596×896 shows the outside). The view's `Exact` extents contain what the
///   surface shows within half a physical px everywhere, the view never frames past the zoomed
///   scene, and at most [`crop_hidden_bound`] of the level's edge stays hidden. The same view
///   without its crop data (`ceil(L·S/S')` of the crop view) shows the outside.
#[test]
fn view_info_zoomed_letterbox_and_integer_crop() {
    for (w, h) in [
        (1280, 720),
        (1280, 800),
        (1600, 900),
        (1366, 768),
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
    ] {
        for density in [1u32, 2] {
            let cfg = ViewportConfig {
                scaling_mode: ScalingMode::Letterbox,
                ..crop_config(UVec2::new(640, 360), density)
            };
            let l = ViewportLayout::compute(&cfg, UVec2::new(w, h));
            for z in [1u32, 2] {
                for k in 1..=l.zoom_scales(1.6).count() as u32 {
                    assert_eq!(
                        camera_view_info_for_mode(&l, ScalingMode::Letterbox, z).zoomed(k),
                        camera_view_info(&l.zoomed(k), z),
                        "letterbox {w}x{h} D {density} k {k}"
                    );
                }
            }
        }
    }
    // Worst (leak, hidden) per density and zoomed (index 1) or not.
    let mut worst = [[(0.0f64, 0.0f64); 2]; 4];
    let (mut checked, mut leaks_without_crop, mut uncut_steps) = (0u64, 0u64, 0u64);
    // Failures by kind (outside shown, framed past the scene, too much hidden), with the
    // first examples of each.
    let mut failures = [0u64; 3];
    let mut examples = Vec::new();
    let mut fail = |kind: usize, what: String| {
        failures[kind] += 1;
        if failures[kind] <= 4 {
            examples.push(what);
        }
    };
    for internal in [
        UVec2::new(640, 360),
        UVec2::new(641, 361),
        UVec2::new(320, 180),
        UVec2::new(427, 240),
        UVec2::new(641, 360),
        UVec2::new(640, 361),
        UVec2::new(321, 181),
    ] {
        // The surface grid, then every surface within 2·S below B·S at S 1 to 6, where the crop
        // view is the whole layout (`ceil(P / S) + 1 >= B` on both axes: no axis cut).
        let grid: Vec<UVec2> = (97..=4100u32)
            .step_by(53)
            .flat_map(|w| [97u32, 360, 599, 768, 800, 1080, 1441, 2160].map(|h| UVec2::new(w, h)))
            .collect();
        let whole: Vec<UVec2> = (1..=6u32)
            .flat_map(|s| (0..2 * s).map(move |j| internal * s - UVec2::splat(j)))
            .collect();
        for density in 1..=4u32 {
            let cfg = crop_config(internal, density);
            for surfaces in [&grid, &whole] {
                for &surface in surfaces {
                    let l = ViewportLayout::compute(&cfg, surface);
                    // The layout the renderer draws (`OutputPlan` clamps to the texture limit).
                    assert_eq!(l, ViewportLayout::compute_clamped(&cfg, surface, 8192));
                    let base = camera_view_info_for_mode(&l, ScalingMode::IntegerCrop, 1);
                    let count = l.zoom_scales(8.0).count() as u32;
                    let mut steps: Vec<u32> = (0..=count.min(3)).collect();
                    if count > 3 {
                        steps.push(count);
                    }
                    for k in steps {
                        let lz = l.zoomed(k);
                        if lz.texel_upscale().is_none() {
                            // Unzoomed with `S` not a multiple of `D`: the filtered composite.
                            assert_eq!(k, 0);
                            continue;
                        }
                        let ctx = format!("{internal} D {density} {surface} k {k}");
                        let v = base.zoomed(k);
                        assert_eq!(
                            (v.scale, v.texel_upscale, v.crop),
                            (lz.scale, lz.texel_upscale(), base.crop),
                            "{ctx}"
                        );
                        if !v.logical_size.cmple(lz.logical_size).all() {
                            let (vl, zl) = (v.logical_size, lz.logical_size);
                            fail(
                                1,
                                format!("framed past the zoomed scene: {ctx}: {vl} > {zl}"),
                            );
                        }
                        // Axes the crop view leaves whole that take the parity step.
                        if k > 0 {
                            for a in 0..2 {
                                let framed =
                                    lz.logical_size[a].min(surface[a].div_ceil(lz.scale) + 1);
                                uncut_steps += u64::from(
                                    base.logical_size[a] == l.logical_size[a]
                                        && v.logical_size[a] > framed,
                                );
                            }
                        }
                        let approx = ViewInfo { crop: None, ..base }.zoomed(k);
                        let bound = crop_hidden_bound(density, k > 0);
                        let slot = &mut worst[density as usize - 1][usize::from(k > 0)];
                        let mut approx_leaks = false;
                        for j in 0..256u16 {
                            let camera = Vec2::splat(1000.0 + f32::from(j) / 256.0);
                            for (a, (leak, hidden)) in
                                crop_containment(&v, &lz, camera).into_iter().enumerate()
                            {
                                if leak > 0.5 + 1e-2 {
                                    fail(
                                        0,
                                        format!(
                                            "outside shown: {ctx} axis {a} {camera}: {leak} px"
                                        ),
                                    );
                                }
                                if hidden > bound + 1e-3 {
                                    fail(
                                        2,
                                        format!(
                                            "{ctx} axis {a} {camera}: {hidden} world px hidden"
                                        ),
                                    );
                                }
                                slot.0 = slot.0.max(leak);
                                slot.1 = slot.1.max(hidden);
                            }
                            if k > 0 && !approx_leaks {
                                approx_leaks = crop_containment(&approx, &lz, camera)
                                    .iter()
                                    .any(|&(leak, _)| leak > 0.5 + 1e-2);
                            }
                            checked += 1;
                        }
                        leaks_without_crop += u64::from(approx_leaks);
                    }
                }
            }
        }
    }
    assert_eq!(
        failures, [0; 3],
        "cases [outside shown, framed past the zoomed scene, too much hidden]: {examples:#?}"
    );
    assert!(checked > 10_000_000, "{checked}");
    assert!(
        leaks_without_crop > 0,
        "the view without crop data never leaked"
    );
    assert!(
        uncut_steps > 0,
        "no axis the crop view left whole took the parity step"
    );
    for (d, w) in worst.iter().enumerate() {
        eprintln!(
            "IntegerCrop D {}: worst leak (px) / hidden (world px): unzoomed {:.3} / {:.4}, \
             zoomed {:.3} / {:.4}",
            d + 1,
            w[0].0,
            w[0].1,
            w[1].0,
            w[1].1
        );
    }
    eprintln!(
        "IntegerCrop: {checked} (view, camera phase) cases, {leaks_without_crop} zoomed views \
         show the outside without crop data, {uncut_steps} zoomed axes the crop view left whole \
         take the parity step"
    );
}

#[test]
fn integer_crop_bounds_frame_the_map_edges() {
    // 640x360 cropped into a 1366x768 window: scale 3, about 455x256 logical px visible.
    let layout =
        ViewportLayout::compute(&crop_config(UVec2::new(640, 360), 1), UVec2::new(1366, 768));
    let full = camera_view_info(&layout, 1);
    let visible = camera_view_info_for_mode(&layout, ScalingMode::IntegerCrop, 1);
    assert_eq!(visible.logical_size, UVec2::new(457, 257));
    let mut app = new_app(60.0, 1);
    app.insert_resource(CameraRigView(visible));
    spawn_target(&mut app, Vec2::ZERO, true);
    // The default config: Lock with `Exact` extents.
    let cam = spawn_rig_camera(&mut app, Vec2::ZERO, CameraRigConfig::default());
    app.add_plugin(CameraRigPlugin);
    queue(&mut app).push(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(1000.0, 600.0))),
        transition: BoundsTransition::Cut,
    });
    for _ in 0..3 {
        app.tick_frame_with_dt(Duration::from_millis(17));
    }
    let c = camera_at(&app, cam);
    // The full logical view would clamp at (320, 180) and keep about 92 and 52 px of the
    // map's corner off screen.
    let (full_lo, _) = full.half_extents(engine_camera::BoundsExtents::Exact);
    assert_eq!(full_lo, Vec2::new(320.0, 180.0));
    assert_eq!(c, Vec2::new(228.0, 128.0));
    // The surface's top-left pixel shows world point c - floor(L/2) + (-dst_origin)/S: inside
    // the map, within 1.5 px of its corner.
    let edge = c - Vec2::new(320.0, 180.0) - layout.dst_origin.as_vec2() / layout.scale as f32;
    assert!(
        edge.x >= 0.0 && edge.y >= 0.0 && edge.x <= 1.5 && edge.y <= 1.5,
        "{edge:?}"
    );
}

/// The adapter end to end under `IntegerCrop` with a zoom step: a rig framing the crop view
/// (`CameraRigView`) zooms through `CameraZoom`, its bounds clamp holds the camera at the map's
/// top-left corner, and the zoomed frame the renderer draws there (`layout.zoomed(steps)`, as
/// `shown_world_span` places it) shows at most half a physical px past the corner and hides at
/// most 11/6 world px of the map. 641×361 in 2800×800 (S 5, S' 7: an odd width at D 1) is a
/// case where the zoomed crop view once showed a whole physical px column of the outside.
/// 321×181 in 1596×896 (S 5) is one where the crop view cuts no axis (it is the whole layout)
/// and the zoomed view still needs the parity step: on x at S' 6, on both axes at S' 7.
#[test]
fn integer_crop_zoom_bounds_frame_the_map_edges() {
    for (internal, surface, steps) in [
        (UVec2::new(640, 360), UVec2::new(1366, 768), 1u32),
        (UVec2::new(641, 361), UVec2::new(2800, 800), 2),
        (UVec2::new(321, 181), UVec2::new(1596, 896), 1),
        (UVec2::new(321, 181), UVec2::new(1596, 896), 2),
    ] {
        let layout = ViewportLayout::compute(&crop_config(internal, 1), surface);
        let visible = camera_view_info_for_mode(&layout, ScalingMode::IntegerCrop, 1);
        // Only 321×181 in 1596×896 frames the whole layout (no axis cut).
        assert_eq!(
            visible.logical_size == layout.logical_size,
            internal == UVec2::new(321, 181),
            "{internal}"
        );
        let mut app = new_app(60.0, 1);
        app.insert_resource(CameraRigView(visible));
        spawn_target(&mut app, Vec2::ZERO, true);
        // The default config: Lock with `Exact` extents and max ratio 1.5.
        let cam = spawn_rig_camera(&mut app, Vec2::ZERO, CameraRigConfig::default());
        app.add_plugin(CameraRigPlugin);
        queue(&mut app).push(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(3000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        queue(&mut app).push(CameraCommand::Zoom(ZoomRequest {
            stop: ZoomStop::Steps(steps as u8),
            mode: ZoomMode::Cut,
        }));
        for _ in 0..4 {
            app.tick_frame_with_dt(Duration::from_millis(17));
        }
        let zoom = *app.world.get::<&CameraZoom>(cam).unwrap();
        assert_eq!(zoom.steps, steps, "{internal}");
        // What the renderer draws for that `CameraZoom` (`ExtractedViewZoom`).
        let zoomed = layout.zoomed(steps);
        assert_eq!(
            layout.zoom_scales(zoom.max_ratio()).nth(steps as usize - 1),
            Some(zoomed.scale)
        );
        let c = camera_at(&app, cam);
        let (lo, _) = visible
            .zoomed(steps)
            .half_extents(engine_camera::BoundsExtents::Exact);
        assert_eq!(c, lo, "{internal}: clamped at the corner");
        let shown = shown_world_span(&zoomed, c);
        for (a, (shown_lo, _)) in shown.into_iter().enumerate() {
            // The map's corner is at 0.
            let ctx = format!("{internal} in {surface} k {steps} axis {a}: {shown_lo} world px");
            assert!(
                shown_lo * f64::from(zoomed.scale) >= -0.5,
                "outside shown: {ctx}"
            );
            assert!(shown_lo <= 11.0 / 6.0, "{ctx}");
        }
    }
}

/// A rig that has never stepped has no motion preferences yet. A shot queued at startup is
/// handed over by the first apply, which then sends the rig a `SetView` (an immediate command)
/// because the view differs from the rig's default; the shot still waits for the first fixed
/// step and its preferences, so a reduced-motion player never sees a `ShotReduced::Drop` shot.
#[test]
fn startup_shot_waits_for_the_first_step_preferences() {
    let p = Vec2::new(100.0, 100.0);
    for reduced in [true, false] {
        let mut app = new_app(60.0, 1);
        app.insert_resource(CameraMotionPrefs::from_reduced_motion(reduced));
        app.insert_resource(CameraRigView(ViewInfo {
            logical_size: UVec2::new(640, 360),
            scale: 2,
            scene_density: 1,
            camera_zoom: 1,
            texel_upscale: Some(2),
            fractional: false,
            crop: None,
        }));
        spawn_target(&mut app, p, true);
        let cam = spawn_rig_camera(&mut app, p, CameraRigConfig::hard_lock());
        app.add_plugin(CameraRigPlugin);
        queue(&mut app).push(CameraCommand::PushShot(Shot {
            id: ShotId(1),
            focus: ShotFocus::Point(glam::Vec3::new(1000.0, 0.0, 0.0)),
            reduced: ShotReduced::Drop,
            ..Shot::default()
        }));
        app.tick_frame_with_dt(Duration::ZERO);
        assert_eq!(fixed_ticks(&app), 0);
        let rig = app.world.get::<&CameraRigComponent>(cam).unwrap().0.clone();
        assert_ne!(rig.view(), ViewInfo::default(), "the apply sent a SetView");
        assert_eq!(
            rig.snapshot().pending,
            1,
            "reduced {reduced}: the shot waits"
        );
        assert_eq!(
            camera_at(&app, cam),
            p,
            "reduced {reduced}: before the first step"
        );
        for frame in 0..5 {
            app.tick_frame_with_dt(Duration::from_millis(17));
            let rig = app.world.get::<&CameraRigComponent>(cam).unwrap().0.clone();
            if reduced {
                assert_eq!(rig.active_shot(), None, "frame {frame}");
                assert_eq!(camera_at(&app, cam), p, "frame {frame}");
            } else {
                assert_eq!(rig.active_shot(), Some(ShotId(1)), "frame {frame}");
            }
        }
        assert!(fixed_ticks(&app) >= 5);
    }
}
