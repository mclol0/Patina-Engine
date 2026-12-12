//! Engine-made compound bodies: several colliders, given masses, one body ID.
#![cfg(feature = "solver")]
use engine_physics_rapier2d::*;

fn part(half: [f32; 2], offset: [f32; 2], mass_kg: f32) -> Part2d {
    Part2d {
        collider: Collider2d {
            shape: Shape::Box { half },
            offset,
            ..Default::default()
        },
        mass_kg,
    }
}
/// An L of two 16 px bricks: one beside the origin, one on top of it.
fn ell() -> CompoundBody2d {
    CompoundBody2d {
        id: "chunk-7-12".into(),
        kind: BodyKind::Dynamic,
        parts: vec![
            part([8., 4.], [0., 0.], 14.4),
            part([8., 4.], [16., 0.], 14.4),
            part([8., 4.], [0., -8.], 14.4),
        ],
        velocity: [0., 0.],
    }
}
fn ground() -> RigidBody2d {
    RigidBody2d {
        id: "ground".into(),
        kind: BodyKind::Fixed,
        collider: Collider2d {
            shape: Shape::Box { half: [200., 8.] },
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn a_compound_weighs_what_its_parts_weigh_whatever_their_area() {
    let mut sim = DynamicsWorld::new(Settings {
        gravity: [0., 0.],
        ..Settings::default()
    })
    .unwrap();
    sim.spawn_compound(&ell(), [0., 0.], 0.).unwrap();
    // 43.2 kg: an impulse of 432 kg px/s gives 10 px/s.
    sim.apply_impulse("chunk-7-12", [432., 0.]).unwrap();
    sim.step();
    let v = sim.state("chunk-7-12").unwrap().velocity;
    assert!((v[0] - 10.).abs() < 1e-3, "{v:?}");
}

#[test]
fn a_compound_falls_as_one_piece_and_is_removed_whole() {
    let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
    sim.spawn(&ground(), [0., 100.], 0.).unwrap();
    sim.spawn_compound(&ell(), [0., 40.], 0.).unwrap();
    let mut touched = false;
    for _ in 0..300 {
        sim.step();
        touched |= sim
            .contacts()
            .iter()
            .any(|p| p.first == "chunk-7-12" && p.second == "ground");
    }
    assert!(touched, "contacts name the compound by its ID");
    let s = sim.state("chunk-7-12").unwrap();
    // It rests on its two bottom bricks: ground top 92, half height 4, so origin y = 88.
    assert!((s.position[1] - 88.).abs() < 0.5, "{s:?}");
    assert!(s.rotation.abs() < 0.01, "{s:?}");
    // Every part answers to the same ID, and removal takes them all.
    let hit = |sim: &DynamicsWorld, x: f32| {
        sim.raycast([x, 0.], [0., 1.], 200., CollisionLayers::default(), false)
            .map(|h| h.body)
    };
    assert_eq!(hit(&sim, 16.).as_deref(), Some("chunk-7-12"));
    assert_eq!(hit(&sim, 0.).as_deref(), Some("chunk-7-12"));
    assert!(sim.remove("chunk-7-12"));
    assert_eq!(hit(&sim, 16.).as_deref(), Some("ground"));
    assert_eq!(hit(&sim, 0.).as_deref(), Some("ground"));
}

#[test]
fn a_fixed_compound_holds_still_and_holds_things_up() {
    let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
    let mut rubble = ell();
    rubble.kind = BodyKind::Fixed;
    sim.spawn_compound(&rubble, [0., 100.], 0.).unwrap();
    let mut chunk = ell();
    chunk.id = "falling".into();
    sim.spawn_compound(&chunk, [4., 40.], 0.).unwrap();
    for _ in 0..300 {
        sim.step();
    }
    assert_eq!(sim.state("chunk-7-12").unwrap().position, [0., 100.]);
    let s = sim.state("falling").unwrap();
    assert!(s.position[1] < 100., "it lands on the rubble: {s:?}");
    assert!(sim.apply_impulse("chunk-7-12", [1., 0.]).is_err(), "fixed");
}

#[test]
fn bad_compounds_are_refused_before_anything_is_spawned() {
    let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
    let refuse = |sim: &mut DynamicsWorld, b: CompoundBody2d, needle: &str| {
        let e = sim.spawn_compound(&b, [0., 0.], 0.).unwrap_err();
        assert!(e.contains(needle), "{e}");
        assert_eq!(sim.ids().count(), 0);
    };
    let mut b = ell();
    b.parts.clear();
    refuse(&mut sim, b, "1 to 256 parts");
    let mut b = ell();
    b.parts = vec![part([1., 1.], [0., 0.], 1.); 257];
    refuse(&mut sim, b, "1 to 256 parts");
    let mut b = ell();
    b.parts[1].mass_kg = 0.;
    refuse(&mut sim, b, "part 1");
    let mut b = ell();
    b.parts[2].collider.shape = Shape::Polygon {
        points: vec![[0., 0.], [4., 0.], [8., 0.], [0., 8.]],
    };
    refuse(&mut sim, b, "part 2");
    let mut b = ell();
    b.id = "no spaces".into();
    refuse(&mut sim, b, "ID");
    let mut b = ell();
    b.kind = BodyKind::Kinematic;
    refuse(&mut sim, b, "dynamic or fixed");
    sim.spawn_compound(&ell(), [0., 0.], 0.).unwrap();
    assert!(
        sim.spawn_compound(&ell(), [9., 0.], 0.).is_err(),
        "duplicate"
    );
}

#[test]
fn falling_chunks_replay_to_the_same_digest_on_every_target() {
    let run = || {
        let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
        sim.spawn(&ground(), [0., 120.], 0.).unwrap();
        for i in 0..12u16 {
            let mut b = ell();
            b.id = format!("chunk-{i}");
            b.velocity = [f32::from(i) - 6., 0.];
            let x = -90. + f32::from(i) * 16.;
            let y = 40. - f32::from(i % 3) * 20.;
            sim.spawn_compound(&b, [x, y], 0.2 * f32::from(i)).unwrap();
        }
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for _ in 0..600 {
            sim.step();
            for i in 0..12 {
                let s = sim.state(&format!("chunk-{i}")).unwrap();
                for v in [s.position[0], s.position[1], s.rotation] {
                    for b in v.to_bits().to_le_bytes() {
                        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
                    }
                }
            }
        }
        h
    };
    let digest = run();
    assert_eq!(digest, run());
    assert_eq!(digest, CHUNK_DIGEST, "{digest:#x}");
}
/// Pinned from native x86_64; `wasm32-wasip1` must give the same.
const CHUNK_DIGEST: u64 = 0x034ef9ad4562b907;

#[test]
fn engine_made_static_pieces_can_skip_contacts_with_each_other_but_not_with_moving_bodies() {
    let brick = |id: &str| RigidBody2d {
        id: id.into(),
        kind: BodyKind::Fixed,
        collider: Collider2d {
            shape: Shape::Box { half: [8., 4.] },
            ..Default::default()
        },
        ..Default::default()
    };
    let touching = |off: bool| {
        let mut w = DynamicsWorld::new(Settings::default()).unwrap();
        w.spawn(&brick("a"), [0., 0.], 0.).unwrap();
        w.spawn(&brick("b"), [16., 0.], 0.).unwrap();
        if off {
            assert!(w.set_fixed_pair_contacts("a", false));
            assert!(w.set_fixed_pair_contacts("b", false));
        }
        let mut falling = ell();
        falling.id = "falling".into();
        w.spawn_compound(&falling, [0., -16.], 0.).unwrap();
        for _ in 0..30 {
            w.step();
        }
        let pairs: Vec<(String, String)> = w
            .contacts()
            .iter()
            .map(|p| (p.first.clone(), p.second.clone()))
            .collect();
        pairs
    };
    let on = touching(false);
    assert!(on.contains(&("a".into(), "b".into())), "{on:?}");
    let off = touching(true);
    assert!(!off.contains(&("a".into(), "b".into())), "{off:?}");
    assert!(
        off.iter().any(|(x, y)| x == "falling" || y == "falling"),
        "a moving body still lands on them: {off:?}"
    );
    let mut w = DynamicsWorld::new(Settings::default()).unwrap();
    assert!(!w.set_fixed_pair_contacts("nobody", false));
}

#[test]
fn a_restored_section_keeps_its_spin_and_fixed_bodies_refuse_it() {
    let mut w = DynamicsWorld::new(Settings {
        gravity: [0.0, 0.0],
        ..Settings::default()
    })
    .unwrap();
    w.spawn_compound(&ell(), [0.0, 0.0], 0.0).unwrap();
    w.set_angular_velocity(&ell().id, 1.5).unwrap();
    assert_eq!(w.state(&ell().id).unwrap().angular_velocity, 1.5);
    assert!(w.set_angular_velocity(&ell().id, f32::NAN).is_err());
    assert!(w.set_angular_velocity("nope", 1.0).is_err());
    w.spawn(&ground(), [0.0, 300.0], 0.0).unwrap();
    assert!(w.set_angular_velocity(&ground().id, 1.0).is_err());
}
