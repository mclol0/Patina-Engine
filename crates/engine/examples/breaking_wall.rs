//! A brick wall that breaks: Space sets off a charge in its open left end, the bricks it breaks
//! loose are thrown clear and settle as rubble, and the rest of the wall stands around the
//! hole. Every brick is drawn from the wall's own art, at the solver's pose.
use engine::destruction::{StructureId, journal::DamageKind};
use engine::{
    destruction2d::{self, Destruction2d, PieceState},
    dynamics::{BodyKind, Collider2d, DynamicsWorld, RigidBody2d, Shape},
    glam::{UVec2, Vec2},
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    scene_sdk::{ComponentRegistry, EntityRecord, PrefabRegistry, SceneDocument},
};
use std::collections::BTreeMap;
#[path = "common/pixel_canvas.rs"]
#[allow(dead_code, reason = "shared canvas; this sample draws no text")]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
#[allow(dead_code, reason = "shared glyphs; this sample draws no text")]
mod pixel_glyphs;
#[path = "breaking_wall/view.rs"]
mod view;

const SIZE: UVec2 = UVec2::new(320, 200);
/// Where the wall stands: the middle of its foot, on the ground.
const WALL_AT: [f32; 2] = [160.0, 160.0];
/// The charge: in the wall's left end, part way up.
const CHARGE_AT: [f32; 2] = [100.0, 130.0];
const CHARGE_J: f32 = 60_000.0;
/// How hard the blast throws a freed brick at the charge, kilogram pixels per second.
const CHARGE_PUSH: f32 = 12_000.0;

struct Wall {
    id: StructureId,
    charge: bool,
    fired: bool,
    pushed: bool,
}

fn scene() -> SceneDocument {
    let mut doc = SceneDocument::new_template("Breaking wall", 16);
    let id = doc.allocate_entity_id();
    let mut components = BTreeMap::new();
    components.insert(
        "engine.transform".to_owned(),
        serde_json::json!({"xy": WALL_AT}),
    );
    components.insert(
        "engine.destructible".to_owned(),
        serde_json::json!({"preset":"structural","material":"brick","structure":"",
            "recipe":{"shape":"brick_wall","size_m":[4.0,2.0,0.2],"brick_m":[0.5,0.25]}}),
    );
    doc.entities.insert(
        id,
        EntityRecord {
            id,
            prefab: None,
            components,
        },
    );
    doc
}

fn setup(world: &mut World, res: &mut Resources) {
    let doc = scene();
    let wall_id = *doc.entities.keys().next().unwrap();
    let instance = doc
        .instantiate(
            world,
            &ComponentRegistry::with_engine_defaults(),
            &PrefabRegistry::default(),
        )
        .unwrap();
    let assets = res.get_mut::<AssetServer>().unwrap();
    world.spawn((
        Sprite::new(assets.insert(view::backdrop())),
        Transform::default(),
        RenderLayer::PARALLAX_BG,
    ));
    let wall = instance.scene_to_ecs[&wall_id];
    let art = assets.insert(view::wall());
    world
        .insert(
            wall,
            (
                Sprite::new(art).with_pivot(Vec2::new(64.0, 64.0)),
                RenderLayer::ACTORS,
            ),
        )
        .unwrap();
    // The ground the rubble lands on.
    let sim = res.get_mut::<DynamicsWorld>().unwrap();
    let ground = RigidBody2d {
        id: "ground".into(),
        kind: BodyKind::Fixed,
        collider: Collider2d {
            shape: Shape::Box {
                half: [400.0, 20.0],
            },
            ..Collider2d::default()
        },
        ..RigidBody2d::default()
    };
    sim.spawn(&ground, [160.0, 180.0], 0.0).unwrap();
    let ids: BTreeMap<u64, Entity> = instance
        .scene_to_ecs
        .iter()
        .map(|(id, e)| (id.0, *e))
        .collect();
    let skipped = destruction2d::start(world, res, &ids, None).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    res.insert(Wall {
        id: StructureId(wall_id.0),
        charge: false,
        fired: false,
        pushed: false,
    });
}

fn read_input(_: &mut World, res: &mut Resources) {
    let pressed = res
        .get::<InputState>()
        .is_some_and(|s| s.key_just_pressed(KeyCode::Space));
    if pressed && let Some(wall) = res.get_mut::<Wall>() {
        wall.charge = true;
    }
}

/// Sets off the charge on the fixed tick after Space was pressed, once.
fn fire(_: &mut World, res: &mut Resources) {
    let Some(wall) = res.get_mut::<Wall>() else {
        return;
    };
    if !wall.charge || wall.fired {
        return;
    }
    wall.fired = true;
    let id = wall.id;
    if let Some(d) = res.get_mut::<Destruction2d>() {
        // The hit is journaled; a refused hit leaves the wall standing.
        let _ = d.hit(id, DamageKind::Explosive, CHARGE_J, CHARGE_AT, 1);
    }
}

/// The blast: once destruction has freed the bricks the charge broke loose (on the tick it
/// fired), push each away from the charge, harder the nearer it is. Destruction decides
/// what breaks; the game decides how hard its explosives throw.
fn blast(_: &mut World, res: &mut Resources) {
    let Some(wall) = res.get_mut::<Wall>() else {
        return;
    };
    if !wall.fired || wall.pushed {
        return;
    }
    wall.pushed = true;
    let id = wall.id;
    let Some(mut sim) = res.remove::<DynamicsWorld>() else {
        return;
    };
    let bodies = res
        .get::<Destruction2d>()
        .map(|d| d.bodies_of(id, &sim))
        .unwrap_or_default();
    let charge = Vec2::from(CHARGE_AT);
    for body in bodies {
        if body.state == PieceState::Intact {
            continue;
        }
        let away = Vec2::from(body.position) - charge;
        let distance = away.length();
        // Outward and up, falling off over a few bricks.
        let dir = (away / distance.max(1.0) + Vec2::new(0.0, -0.3)).normalize_or_zero();
        let push = dir * (CHARGE_PUSH / (1.0 + distance / 24.0));
        let _ = sim.apply_impulse(&body.id, push.into());
    }
    res.insert(sim);
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Breaking wall".into(),
        fixed_hz: 60.,
        viewport: ViewportConfig {
            internal_size: SIZE,
            scaling_mode: ScalingMode::Letterbox,
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: SIZE * 2,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin::default())
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default());
    add_game(&mut app);
    app.run();
}

/// Everything but the window, input and renderer, so tests run it headless.
fn add_game(app: &mut App) {
    app.add_system(Stage::PreUpdate, read_input)
        .add_named_system(Stage::FixedUpdate, "wall.fire", fire)
        .add_plugin(engine::dynamics::DynamicsPlugin::default())
        .add_plugin(destruction2d::Destruction2dPlugin)
        .add_named_system(Stage::FixedUpdate, "wall.blast", blast)
        .add_plugin(destruction2d::DestructionSpritesPlugin)
        .add_system(Stage::Startup, setup);
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::destruction2d::DestructionSprites;

    fn game() -> App {
        let mut app = App::new(AppConfig {
            fixed_hz: 60.,
            ..Default::default()
        });
        app.add_plugin(AssetPlugin::default());
        add_game(&mut app);
        app.run_startup_if_needed();
        app
    }

    fn frames(app: &mut App, n: u32) {
        let frame = std::time::Duration::from_secs_f64(1. / 60.);
        for _ in 0..n {
            app.tick_frame_with_dt(frame);
        }
    }

    /// Where each piece sprite is drawn, by piece.
    fn drawn(app: &App) -> Vec<(u32, [i32; 2])> {
        let sprites = app.resources.get::<DestructionSprites>().unwrap();
        sprites
            .drawn()
            .iter()
            .map(|((_, p), e)| {
                let t = app.world.get::<&Transform>(*e).unwrap();
                #[allow(clippy::cast_possible_truncation, reason = "on-screen pixels")]
                (
                    p.0,
                    [t.position.x.round() as i32, t.position.y.round() as i32],
                )
            })
            .collect()
    }

    #[test]
    fn the_wall_is_drawn_brick_by_brick_from_its_own_art_and_the_blast_throws_rubble_clear() {
        let mut app = game();
        frames(&mut app, 30);
        let wall = app.resources.get::<Wall>().unwrap().id;
        let summary = app.resources.get::<Destruction2d>().unwrap().summary();
        let standing = summary[0].intact;
        assert!(standing > 60, "{summary:?}");
        // Every standing brick is one sprite, cropped from the wall art; the wall's own
        // sprite is gone.
        let before = drawn(&app);
        assert_eq!(u32::try_from(before.len()).unwrap(), standing);
        let sprites = app.resources.get::<DestructionSprites>().unwrap();
        assert!(sprites.issues.is_empty(), "{:?}", sprites.issues);
        for e in sprites.drawn().values() {
            let s = app.world.get::<&Sprite>(*e).unwrap();
            let r = s.source_rect.unwrap();
            assert!(r.x + r.width <= 128 && r.y + r.height <= 64, "{r:?}");
            assert!(
                r.height == 8 && matches!(r.width, 8 | 16),
                "whole bricks: {r:?}"
            );
        }
        // Fire the charge.
        app.resources.get_mut::<Wall>().unwrap().charge = true;
        frames(&mut app, 600);
        let d = app.resources.get::<Destruction2d>().unwrap();
        let summary = d.summary();
        assert!(summary[0].intact < standing, "{summary:?}");
        assert_eq!(summary[0].falling, 0, "everything settled: {summary:?}");
        assert!(summary[0].rubble > 0, "{summary:?}");
        let view = d.view(wall).unwrap();
        let after = drawn(&app);
        // Pieces still drawn are standing or rubble; rubble lies on the ground.
        let (mut rubble, mut thrown) = (0, 0);
        for (p, at) in &after {
            match view.state(engine::destruction::PieceId(*p)) {
                Some(PieceState::Rubble) => {
                    rubble += 1;
                    // At rest on screen: on the ground (its top is y 160) or on other bricks.
                    assert!((96..=160).contains(&at[1]), "brick {p} lies at {at:?}");
                    assert!((0..320).contains(&at[0]), "brick {p} lies at {at:?}");
                    thrown += i32::from(at[0] < 96);
                }
                Some(PieceState::Intact) => {
                    assert!(before.contains(&(*p, *at)), "standing bricks do not move");
                }
                s => panic!("brick {p} drawn while {s:?}"),
            }
        }
        assert!(rubble > 0);
        assert!(
            thrown >= 8,
            "the blast threw {thrown} bricks clear of the wall"
        );
    }

    #[test]
    fn a_game_saved_mid_blast_loads_into_a_fresh_game_and_lands_the_same_way() {
        let mut app = game();
        frames(&mut app, 30);
        app.resources.get_mut::<Wall>().unwrap().charge = true;
        frames(&mut app, 12);
        let falling = app.resources.get::<Destruction2d>().unwrap().summary()[0].falling;
        assert!(falling > 0, "bricks are in the air when saved");
        let text = destruction2d::save(&app.resources).unwrap().unwrap();
        let at_save = drawn(&app);

        // A fresh game, started on the same scene, loads the save before its first tick.
        let load = || {
            let mut app = game();
            destruction2d::load(&mut app.resources, &text).unwrap();
            destruction2d::sync_destruction_sprites(&mut app.world, &mut app.resources);
            app
        };
        let (mut a, mut b) = (load(), load());
        assert_eq!(drawn(&a), at_save, "every brick drawn where it was saved");
        frames(&mut a, 600);
        frames(&mut b, 600);
        frames(&mut app, 600);
        assert_eq!(drawn(&a), drawn(&b), "two loads land the same way");
        let summary = |app: &App| app.resources.get::<Destruction2d>().unwrap().summary();
        assert_eq!(
            summary(&a),
            summary(&app),
            "and match the game that was never saved"
        );
        // Loading twice, or into a game that has started playing, is refused.
        let err = destruction2d::load(&mut a.resources, &text).unwrap_err();
        assert_eq!(err.code, "destruction.bad_save");
    }
}
