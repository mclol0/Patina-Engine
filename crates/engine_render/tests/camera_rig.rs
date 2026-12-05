//! Camera rig ECS adapter (ADR-0009): Off is data-identical, frame-rate independence, the
//! persistent command queue, ordering, the Lock + interpolate target-phase snap, the spring
//! jitter bound, cuts, views and preference mapping; and the adapter review fixes: a queued
//! `Configure` keeps the fixed rate, a rig without a cut starts at its camera, entity order by
//! id, a teleport with its cut is not a late move, commands wait for a deferred rig, and the
//! `IntegerCrop` view frames the visible scene; a shot queued at startup waits for the first
//! step's motion preferences. GPU-free (headless `App`, no platform or render plugin;
//! `extract_sprites` is registered by hand).

use engine_assets::{AssetServer, ImageAsset};
use engine_camera::{
    BoundsTransition, CameraCommand, CameraMotionPrefs, CameraRigConfig, Engage, FollowConfig,
    FollowMode, KickEvent, KickPreset, LookaheadConfig, MAX_PENDING_COMMANDS, ShakeConfig, Shot,
    ShotFocus, ShotId, ShotReduced, ViewInfo, ZoomMode, ZoomRequest, ZoomStop,
};
use engine_core::web_time::Duration;
use engine_core::{
    App, AppConfig, Entity, PreviousTransform, RenderLayer, ScalingMode, Stage, Time, Transform,
    ViewportConfig, World,
};
use engine_render::{
    Camera2d, CameraCommandQueue, CameraFollow, CameraRigComponent, CameraRigDiagnostics,
    CameraRigPlugin, CameraRigView, CameraSnap, CameraZoom, ExtractedSprites, ExtractedView,
    ExtractedViewBounds, OutputPlan, SceneView, Sprite, ViewportLayout, camera_view_info,
    camera_view_info_for_mode, extract_sprites, pack_sprite_instance_for_zoom, sub_pixel_shift,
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

#[test]
fn zoom_masked_until_render_path() {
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
    assert_eq!(zoom.steps, 0);
    let rig = rig_of(&app.world);
    assert_eq!(rig.pose().zoom_steps, 0);
    let (lo, hi) = rig.snapshot().limits.unwrap();
    let v = camera_view_info(&layout, 1);
    let (h_lo, h_hi) = v.half_extents(engine_camera::BoundsExtents::Exact);
    assert_eq!(
        (lo, hi),
        (Vec2::ZERO + h_lo, Vec2::splat(2000.0) - h_hi),
        "unzoomed extents"
    );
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
    let plain = app
        .world
        .spawn((Camera2d::new(Vec2::new(5.0, 5.0)), CameraZoom { steps: 3 }));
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
        CameraZoom { steps: 3 }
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
                    // Only the logical size differs from the full view.
                    assert_eq!(
                        ViewInfo {
                            logical_size: l.logical_size,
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
