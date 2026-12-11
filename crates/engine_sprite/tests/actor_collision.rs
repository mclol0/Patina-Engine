//! A driven actor slides along solid geometry instead of passing through it.
#![cfg(not(target_family = "wasm"))]

use engine_core::{App, AppConfig, Transform};
use engine_ecs::physics2d::{Aabb2d, Collider2d, ColliderParts2d, CollisionKind, Physics2dPlugin};
use engine_sprite::{drive_actor, stop_actor};
use glam::Vec2;
use std::time::Duration;

fn solid(min: Vec2, max: Vec2) -> Collider2d {
    Collider2d {
        bounds: Aabb2d::new(min, max).unwrap(),
        kind: CollisionKind::Solid,
    }
}

fn x(app: &App, e: engine_core::Entity) -> f32 {
    app.world.get::<&Transform>(e).unwrap().position.x
}

#[test]
fn actors_with_hitboxes_stop_at_walls_and_actors_without_move_freely() {
    let mut app = App::new(AppConfig {
        fixed_hz: 60.0,
        worker_threads: Some(1),
        ..Default::default()
    });
    app.add_plugin(Physics2dPlugin);
    // A wall whose left edge is at x = 48, spanning y 60..124.
    app.world.spawn((
        Transform::from_xy(48.0, 60.0),
        solid(Vec2::ZERO, Vec2::new(16.0, 64.0)),
    ));
    // An actor whose only collision is a solid sprite hitbox 8 px wide around its pivot.
    let hero = app.world.spawn((
        Transform::from_xy(16.0, 100.0),
        ColliderParts2d(vec![(1, solid(Vec2::new(-4.0, -8.0), Vec2::new(4.0, 0.0)))]),
    ));
    // An actor with no collision at all, level with the wall.
    let ghost = app.world.spawn((Transform::from_xy(16.0, 90.0),));
    let dt = 1.0 / 60.0;
    for _ in 0..60 {
        drive_actor(&mut app.world, hero, Vec2::new(96.0, 0.0), dt);
        drive_actor(&mut app.world, ghost, Vec2::new(96.0, 0.0), dt);
        app.tick_frame_with_dt(Duration::from_micros(16_667));
    }
    // 96 px/s for a second would carry the hero to x = 112; its right edge stops at the wall.
    assert_eq!(
        x(&app, hero),
        44.0,
        "the hero's right edge rests against the wall"
    );
    assert!(
        (x(&app, ghost) - 112.0).abs() < 2.0,
        "ghost at {}",
        x(&app, ghost)
    );

    // Switching away stops the hero; driving it back moves it away from the wall.
    stop_actor(&mut app.world, hero);
    app.tick_frame_with_dt(Duration::from_micros(16_667));
    assert_eq!(x(&app, hero), 44.0);
    for _ in 0..10 {
        drive_actor(&mut app.world, hero, Vec2::new(-96.0, 0.0), dt);
        app.tick_frame_with_dt(Duration::from_micros(16_667));
    }
    assert!(x(&app, hero) < 30.0, "hero at {}", x(&app, hero));
}
