//! Moving an authored, player-controlled actor so that solid geometry stops it.
#![forbid(unsafe_code)]

use engine_core::{Entity, Transform, World};
use engine_ecs::physics2d::{Character2d, Collider2d, ColliderParts2d, CollisionKind};
use glam::Vec2;

/// Move `actor` at `velocity` logical px/s for this fixed tick of `dt` seconds.
///
/// An actor with a solid [`Collider2d`], or with solid sprite hitboxes ([`ColliderParts2d`]),
/// becomes a [`Character2d`] the first time it is driven, so `Physics2dPlugin` slides it along
/// solid colliders, tile colliders and other actors' hitboxes instead of through them. Its body
/// is its collider, or else the box around its solid hitboxes when first driven. An actor with
/// neither (or only sensors) has nothing to collide with and moves freely.
pub fn drive_actor(world: &mut World, actor: Entity, velocity: Vec2, dt: f32) {
    if let Ok(mut body) = world.get::<&mut Character2d>(actor) {
        body.velocity = velocity;
        return;
    }
    let body = match world.get::<&Collider2d>(actor).ok().map(|c| *c) {
        Some(collider) => (collider.kind == CollisionKind::Solid).then_some(None),
        None => world
            .get::<&ColliderParts2d>(actor)
            .ok()
            .and_then(|parts| parts.solid_bounds())
            .map(|bounds| {
                Some(Collider2d {
                    bounds,
                    kind: CollisionKind::Solid,
                })
            }),
    };
    match body {
        Some(None) => {
            let _ = world.insert_one(actor, Character2d::new(velocity));
        }
        Some(Some(collider)) => {
            let _ = world.insert(actor, (collider, Character2d::new(velocity)));
        }
        None => {
            if let Ok(mut transform) = world.get::<&mut Transform>(actor) {
                transform.position += (velocity * dt).extend(0.0);
            }
        }
    }
}

/// Stop a [`Character2d`] actor that is no longer being driven, such as one the player switched
/// away from. Free-moving actors need nothing.
pub fn stop_actor(world: &mut World, actor: Entity) {
    if let Ok(mut body) = world.get::<&mut Character2d>(actor) {
        body.velocity = Vec2::ZERO;
    }
}
