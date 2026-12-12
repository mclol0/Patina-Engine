#![cfg(feature = "solver")]
use engine_core::{Resources, Time, Transform, World, digest::sha256_hex};
use engine_ecs::physics2d::{
    Aabb2d, Character2d, Collider2d as KinematicCollider, CollisionKind, step_physics2d,
};
use engine_physics_rapier2d::*;
use glam::Vec2;
use std::collections::BTreeMap;

fn body(id: &str, kind: BodyKind, half: [f32; 2]) -> RigidBody2d {
    RigidBody2d {
        id: id.into(),
        kind,
        collider: Collider2d {
            shape: Shape::Box { half },
            ..Default::default()
        },
        ..Default::default()
    }
}
fn depot() -> DynamicsWorld {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../../testdata/dynamics/depot.scene.json")).unwrap();
    let mut bodies = BTreeMap::new();
    let mut joints = BTreeMap::new();
    for e in doc["entities"].as_object().unwrap().values() {
        let c = &e["components"];
        if let Some(v) = c.get("engine.rigid_body_2d") {
            let b: RigidBody2d = serde_json::from_value(v["settings"].clone()).unwrap();
            let p: [f32; 2] = serde_json::from_value(c["engine.transform"]["xy"].clone()).unwrap();
            bodies.insert(b.id.clone(), (b, p));
        }
        if let Some(v) = c.get("engine.joint_2d") {
            let j: Joint2d = serde_json::from_value(v["settings"].clone()).unwrap();
            joints.insert(j.id.clone(), j);
        }
    }
    let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
    for (b, p) in bodies.values() {
        sim.spawn(b, *p, 0.).unwrap();
    }
    for j in joints.values() {
        sim.add_joint(j).unwrap();
    }
    sim
}
#[test]
fn seeded_stacking_bridge_replay() {
    let mut sim = depot();
    let mut seed = 0x6b42_731du32;
    for i in 0..48 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = 34. + (i % 8) as f32 * 8. + ((seed >> 27) as f32 - 16.) / 64.;
        let y = 88. - (i / 8) as f32 * 9.;
        sim.spawn(
            &body(&format!("load-{i:02}"), BodyKind::Dynamic, [3.9, 3.9]),
            [x, y],
            0.,
        )
        .unwrap();
    }
    let mut trace = Vec::new();
    let keys: Vec<_> = sim.ids().map(str::to_owned).collect();
    let mut bridge_contact = false;
    let mut peak = 0;
    #[cfg(any(not(target_family = "wasm"), target_os = "wasi"))]
    let mut solve_ns = Vec::with_capacity(6000);
    for tick in 0..6000 {
        // Exercise both the wrapped 2D joints and a moving infinite-mass character proxy.
        if tick < 200 {
            sim.move_kinematic("forklift", [21. + tick as f32 * 0.75, 139.], 0.)
                .unwrap();
        }
        if tick % 300 == 0 {
            sim.apply_impulse("crate-2", [6., -9.]).unwrap();
        }
        #[cfg(any(not(target_family = "wasm"), target_os = "wasi"))]
        let start = std::time::Instant::now();
        sim.step();
        #[cfg(any(not(target_family = "wasm"), target_os = "wasi"))]
        solve_ns.push(start.elapsed().as_nanos());
        peak = peak.max(sim.contacts().len());
        bridge_contact |= sim.contacts().iter().any(|p| {
            [&p.first, &p.second]
                .iter()
                .any(|k| k.starts_with("plank-"))
        });
        if tick % 17 == 0 {
            for id in &keys {
                let s = sim.state(id).unwrap();
                for v in [
                    s.position[0],
                    s.position[1],
                    s.rotation,
                    s.velocity[0],
                    s.velocity[1],
                    s.angular_velocity,
                ] {
                    assert!(v.is_finite());
                    trace.extend(v.to_bits().to_le_bytes());
                }
            }
            for p in sim.contacts() {
                trace.extend_from_slice(p.first.as_bytes());
                trace.push(0);
                trace.extend_from_slice(p.second.as_bytes());
                trace.push(p.sensor as u8);
            }
        }
    }
    #[cfg(any(not(target_family = "wasm"), target_os = "wasi"))]
    {
        let avg = |ns: &[u128]| ns.iter().sum::<u128>() as f64 / ns.len() as f64 / 1000.;
        let active_avg = avg(&solve_ns[..600]);
        let mean = avg(&solve_ns);
        solve_ns.sort_unstable();
        println!(
            "solver + contact events: first 600 mean {active_avg:.1} us, 6000 mean {mean:.1} us, p95 {:.1} us",
            solve_ns[5700] as f64 / 1000.
        );
    }
    let digest = sha256_hex(&trace);
    println!("stack digest {digest}, peak contacts {peak}");
    assert!(bridge_contact && peak >= 40);
    assert_eq!(
        digest,
        "79af7d4e95f6f93e5ca3add91b270561d6cd1462c1496768e58f0f07d30d0eca"
    );
}
#[test]
fn masks_sensors_raycasts_materials_and_joint_cleanup() {
    let mut sim = DynamicsWorld::new(Settings {
        gravity: [0., 0.],
        ..Default::default()
    })
    .unwrap();
    let mut sensor = body("pad", BodyKind::Fixed, [10., 10.]);
    sensor.collider.sensor = true;
    sensor.collider.layers = CollisionLayers {
        membership: 2,
        mask: 1,
    };
    sim.spawn(&sensor, [0., 0.], 0.).unwrap();
    let mut mover = body("crate", BodyKind::Dynamic, [2., 2.]);
    sim.spawn(&mover, [0., 0.], 0.).unwrap();
    mover.id = "ignored".into();
    mover.collider.layers = CollisionLayers {
        membership: 4,
        mask: 4,
    };
    sim.spawn(&mover, [0., 0.], 0.).unwrap();
    sim.step();
    assert_eq!(
        sim.entered(),
        &[Pair2d {
            first: "crate".into(),
            second: "pad".into(),
            sensor: true
        }]
    );
    let hit = sim
        .raycast(
            [-20., 0.],
            [1., 0.],
            40.,
            CollisionLayers {
                membership: 1,
                mask: 2,
            },
            true,
        )
        .unwrap();
    assert_eq!(hit.body, "pad");
    assert!((hit.distance - 10.).abs() < 1e-5);
    assert!(
        sim.raycast(
            [-20., 0.],
            [1., 0.],
            40.,
            CollisionLayers {
                membership: 1,
                mask: 2
            },
            false
        )
        .is_none()
    );
    sim.friction("crate", 0.01).unwrap();
    sim.add_joint(&Joint2d {
        id: "hinge".into(),
        first: "crate".into(),
        second: "ignored".into(),
        anchor_first: [0.; 2],
        anchor_second: [0.; 2],
    })
    .unwrap();
    assert!(sim.has_joint("hinge"));
    sim.remove("crate");
    sim.step();
    assert!(!sim.has_joint("hinge"));
    assert!(sim.exited().iter().any(|p| p.sensor));
}
#[test]
fn character_authority_pushes_crate_and_stops_at_kinematic_wall() {
    let mut world = World::new();
    let mut res = Resources::new();
    res.insert(Time::new(60.));
    res.insert(
        DynamicsWorld::new(Settings {
            gravity: [0., 0.],
            ..Default::default()
        })
        .unwrap(),
    );
    let bounds = Aabb2d::new(Vec2::splat(-4.), Vec2::splat(4.)).unwrap();
    // Even an authored dynamic body on Character2d is a position-based kinematic proxy.
    let hero = world.spawn((
        Transform::from_xy(0., 0.),
        Character2d::new(Vec2::new(60., 0.)),
        KinematicCollider {
            bounds,
            kind: CollisionKind::Solid,
        },
        body("hero", BodyKind::Dynamic, [4., 4.]),
    ));
    world.spawn((
        Transform::from_xy(40., 0.),
        KinematicCollider {
            bounds,
            kind: CollisionKind::Solid,
        },
    ));
    world.spawn((
        Transform::from_xy(12., 0.),
        body("box", BodyKind::Dynamic, [4., 4.]),
    ));
    for _ in 0..60 {
        step_physics2d(&mut world, &mut res);
        step_dynamics(&mut world, &mut res);
    }
    assert_eq!(world.get::<&Transform>(hero).unwrap().position.x, 32.);
    let sim = res.get::<DynamicsWorld>().unwrap();
    assert_eq!(sim.state("hero").unwrap().position[0], 32.);
    assert!(sim.state("box").unwrap().position[0] > 38.);
    assert!(res.get::<DynamicsIssues>().unwrap().0.is_empty());
}

#[test]
fn icy_material_extends_the_slide_and_a_circle_bounces_on_the_same_floor() {
    fn slider(friction: f32) -> f32 {
        let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
        let mut floor = body("floor", BodyKind::Fixed, [256., 3.]);
        floor.collider.material.friction = friction;
        sim.spawn(&floor, [100., 53.], 0.).unwrap();
        let mut sled = body("sled", BodyKind::Dynamic, [4., 3.]);
        sled.lock_rotation = true;
        sled.velocity = [70., 0.];
        sim.spawn(&sled, [0., 46.9], 0.).unwrap();
        for _ in 0..60 {
            sim.step();
        }
        sim.state("sled").unwrap().position[0]
    }
    assert!(slider(0.02) > slider(0.8) + 30.);
    let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
    let mut wall = body("deck", BodyKind::Fixed, [64., 3.]);
    wall.collider.material.restitution = 1.;
    sim.spawn(&wall, [0., 53.], 0.).unwrap();
    let mut ball = body("ball", BodyKind::Dynamic, [1., 1.]);
    ball.collider.shape = Shape::Circle { radius: 3. };
    ball.collider.material.restitution = 1.;
    sim.spawn(&ball, [0., 10.], 0.).unwrap();
    let mut rebounded = false;
    for _ in 0..70 {
        sim.step();
        rebounded |= sim.state("ball").unwrap().velocity[1] < -100.;
    }
    assert!(rebounded);
}
