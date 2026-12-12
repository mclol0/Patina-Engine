//! The engine's blast push: an explosive hit that breaks a wall throws the sections it frees
//! away from the charge, once, deterministically, and only when the game has not turned it
//! off. Melee and debris never push.
#![cfg(feature = "ecs")]
use engine_core::{Resources, Transform, World};
use engine_destruction::{
    MaterialPreset, Preset, Recipe, StructureId, journal::DamageKind, preset::MAX_BLAST_SPEED_MPS,
};
use engine_destruction_2d::{
    PieceState,
    runtime::{Destruction2d, DestructionEvents, DestructionSave, step_destruction},
};
use engine_physics_rapier2d::{BodyKind, Collider2d, DynamicsWorld, RigidBody2d, Settings, Shape};
use engine_scene::destruction::Destructible;
use std::collections::BTreeMap;

const WALL: StructureId = StructureId(5);
/// Half a metre in from the wall's left end (x 256) and half a metre up (its foot is y 200).
const CHARGE_AT: [f32; 2] = [272.0, 184.0];
const CHARGE_J: f32 = 60_000.0;
/// The solver's pixels per metre.
const PPM: f32 = 32.0;

/// A fresh game: a 4 m brick wall standing on the ground at (320, 200), as scene entity 5.
fn start() -> (World, Resources) {
    let mut world = World::new();
    let mut ids = BTreeMap::new();
    let wall = Destructible {
        preset: Preset::Structural,
        material: MaterialPreset::Brick,
        structure: String::new(),
        recipe: Some(Recipe::BrickWall {
            size_m: [4.0, 2.0, 0.2],
            brick_m: [0.4, 0.1],
        }),
    };
    ids.insert(5, world.spawn((wall, Transform::from_xy(320.0, 200.0))));
    let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
    let ground = RigidBody2d {
        id: "ground".into(),
        kind: BodyKind::Fixed,
        collider: Collider2d {
            shape: Shape::Box {
                half: [800.0, 16.0],
            },
            ..Collider2d::default()
        },
        ..RigidBody2d::default()
    };
    sim.spawn(&ground, [320.0, 216.0], 0.0).unwrap();
    let d = Destruction2d::build(&world, &ids, &mut sim, None);
    let mut res = Resources::default();
    res.insert(sim);
    res.insert(d);
    (world, res)
}

fn d(res: &mut Resources) -> &mut Destruction2d {
    res.get_mut::<Destruction2d>().unwrap()
}

fn step(world: &mut World, res: &mut Resources, ticks: u32) {
    for _ in 0..ticks {
        res.get_mut::<DynamicsWorld>().unwrap().step();
        step_destruction(world, res);
        let out = res.remove::<DestructionEvents>().unwrap();
        assert!(out.issue.is_none(), "{:?}", out.issue);
    }
}

fn charge(res: &mut Resources, kind: DamageKind, amount: f32) {
    d(res).hit(WALL, kind, amount, CHARGE_AT, 7).unwrap();
}

/// Each falling section's velocity, px/s, and its centre's offset from the charge.
fn falling(res: &Resources) -> Vec<([f32; 2], [f32; 2])> {
    let (d, sim) = (
        res.get::<Destruction2d>().unwrap(),
        res.get::<DynamicsWorld>().unwrap(),
    );
    d.bodies_of(WALL, sim)
        .iter()
        .filter(|b| b.state == PieceState::Falling)
        .map(|b| {
            let s = sim.state(&b.id).unwrap();
            let away = [s.position[0] - CHARGE_AT[0], s.position[1] - CHARGE_AT[1]];
            (s.velocity, away)
        })
        .collect()
}

fn speed(v: [f32; 2]) -> f32 {
    v[0].hypot(v[1])
}

/// Settled rubble lying wholly left of the wall's left face (x 256).
fn thrown_clear(res: &Resources) -> usize {
    let (d, sim) = (
        res.get::<Destruction2d>().unwrap(),
        res.get::<DynamicsWorld>().unwrap(),
    );
    d.bodies_of(WALL, sim)
        .iter()
        .filter(|b| b.state == PieceState::Rubble && b.position[0] < 250.0)
        .count()
}

fn digest(res: &Resources) -> u64 {
    res.get::<Destruction2d>()
        .unwrap()
        .digest(res.get::<DynamicsWorld>().unwrap())
}

/// The explosive run: the charge on tick 30, then 600 ticks to settle.
fn blown(push: bool) -> (World, Resources) {
    let (mut world, mut res) = start();
    d(&mut res).set_blast_push(push);
    step(&mut world, &mut res, 30);
    charge(&mut res, DamageKind::Explosive, CHARGE_J);
    step(&mut world, &mut res, 600);
    (world, res)
}

#[test]
fn an_explosive_hit_throws_the_sections_it_frees_away_from_the_charge() {
    let (mut world, mut res) = start();
    assert!(d(&mut res).blast_push(), "on by default");
    charge(&mut res, DamageKind::Explosive, CHARGE_J);
    assert_eq!(d(&mut res).pending_blasts().len(), 1);
    step(&mut world, &mut res, 1);
    assert!(
        d(&mut res).pending_blasts().is_empty(),
        "applied once, then dropped"
    );
    let thrown = falling(&res);
    assert!(thrown.len() >= 4, "{thrown:?}");
    for (v, away) in &thrown {
        // Outward: moving the way the section lies from the charge, and fast.
        assert!(v[0] * away[0] + v[1] * away[1] > 0.0, "{v:?} {away:?}");
        assert!(speed(*v) > PPM, "{v:?}");
        assert!(speed(*v) <= MAX_BLAST_SPEED_MPS * PPM + 10.0, "{v:?}");
    }
    // Turned off, the same charge frees the same sections and they barely move.
    let (mut world, mut res) = start();
    d(&mut res).set_blast_push(false);
    charge(&mut res, DamageKind::Explosive, CHARGE_J);
    assert!(d(&mut res).pending_blasts().is_empty());
    step(&mut world, &mut res, 1);
    let still = falling(&res);
    assert_eq!(still.len(), thrown.len());
    assert!(still.iter().all(|(v, _)| speed(*v) < 20.0), "{still:?}");
    // Settled, the push has thrown rubble clear of the wall; without it nothing lands there.
    let (_, on) = blown(true);
    let (_, off) = blown(false);
    assert!(thrown_clear(&on) >= 3, "{}", thrown_clear(&on));
    assert_eq!(thrown_clear(&off), 0);
}

#[test]
fn melee_and_harmless_charges_push_nothing() {
    let (mut world, mut res) = start();
    charge(&mut res, DamageKind::Melee, 400.0);
    charge(&mut res, DamageKind::Explosive, 0.001);
    assert!(d(&mut res).pending_blasts().is_empty());
    step(&mut world, &mut res, 1);
    assert!(falling(&res).iter().all(|(v, _)| speed(*v) < 20.0));
    // A blast waiting when the game turns pushing off is dropped.
    charge(&mut res, DamageKind::Explosive, CHARGE_J);
    assert_eq!(d(&mut res).pending_blasts().len(), 1);
    d(&mut res).set_blast_push(false);
    assert!(d(&mut res).pending_blasts().is_empty());
}

#[test]
fn a_huge_charge_throws_no_faster_than_the_cap() {
    let (mut world, mut res) = start();
    charge(&mut res, DamageKind::Explosive, 1.0e30);
    step(&mut world, &mut res, 1);
    let thrown = falling(&res);
    assert!(!thrown.is_empty());
    for (v, _) in thrown {
        // One tick of gravity on top of the cap.
        assert!(speed(v) <= MAX_BLAST_SPEED_MPS * PPM + 10.0, "{v:?}");
    }
}

#[test]
fn a_game_saved_with_a_blast_waiting_loads_and_lands_the_same_way() {
    let (mut world, mut res) = start();
    step(&mut world, &mut res, 30);
    charge(&mut res, DamageKind::Explosive, CHARGE_J);
    let d0 = res.get::<Destruction2d>().unwrap();
    let save = d0.save(res.get::<DynamicsWorld>().unwrap()).unwrap();
    assert_eq!(save.blasts, d0.pending_blasts());
    assert_eq!(save.blasts.len(), 1);
    let bytes = save.encode().unwrap();
    assert_eq!(DestructionSave::decode(&bytes).unwrap(), save);
    let (mut w2, mut r2) = start();
    {
        let mut sim = r2.remove::<DynamicsWorld>().unwrap();
        d(&mut r2)
            .restore(&mut sim, &DestructionSave::decode(&bytes).unwrap())
            .unwrap();
        r2.insert(sim);
    }
    assert_eq!(
        digest(&r2),
        digest(&res),
        "the waiting blast is part of the state"
    );
    step(&mut world, &mut res, 600);
    step(&mut w2, &mut r2, 600);
    assert_eq!(digest(&r2), digest(&res));
    assert_eq!(thrown_clear(&r2), thrown_clear(&res));
}

#[test]
fn bad_blasts_in_a_save_are_refused_and_change_nothing() {
    let (mut world, mut res) = start();
    charge(&mut res, DamageKind::Explosive, CHARGE_J);
    let good = res
        .get::<Destruction2d>()
        .unwrap()
        .save(res.get::<DynamicsWorld>().unwrap())
        .unwrap();
    step(&mut world, &mut res, 0);
    let refuse = |save: &DestructionSave| {
        let (_, mut fresh) = start();
        let before = digest(&fresh);
        let mut sim = fresh.remove::<DynamicsWorld>().unwrap();
        let err = d(&mut fresh).restore(&mut sim, save).unwrap_err();
        fresh.insert(sim);
        assert_eq!(digest(&fresh), before, "nothing changed");
        assert!(d(&mut fresh).pending_blasts().is_empty());
        err
    };
    let mut nan = good.clone();
    nan.blasts[0].amount_j = f32::NAN;
    let mut far = good.clone();
    far.blasts[0].position_m[0] = f32::INFINITY;
    let mut stranger = good.clone();
    stranger.blasts[0].structure = StructureId(99);
    let mut negative = good.clone();
    negative.blasts[0].amount_j = -1.0;
    for (what, save) in [
        ("nan", nan),
        ("far", far),
        ("stranger", stranger),
        ("negative", negative),
    ] {
        let e = refuse(&save);
        assert_eq!(
            (e.code, e.path.as_str()),
            ("destruction.bad_save", "save.blasts[0]"),
            "{what}"
        );
    }
    // Bytes: a blast count past the bytes left, or a cut-off blast.
    let bytes = good.encode().unwrap();
    let n = bytes.len();
    let mut over = bytes.clone();
    over[n - 28..n - 24].copy_from_slice(&2u32.to_le_bytes());
    let e = DestructionSave::decode(&over).unwrap_err();
    assert_eq!(
        (e.code, e.path.as_str()),
        ("destruction.bad_save", "save.blasts")
    );
    let e = DestructionSave::decode(&bytes[..n - 3]).unwrap_err();
    assert_eq!(e.code, "destruction.bad_save");
}

#[test]
fn the_same_charge_gives_the_same_ruin_on_every_target() {
    let (_, a) = blown(true);
    let (_, b) = blown(true);
    assert_eq!(digest(&a), digest(&b));
    assert_eq!(digest(&a), BLAST_DIGEST, "{:#x}", digest(&a));
    assert_ne!(digest(&blown(false).1), BLAST_DIGEST);
}
/// Pinned from native x86_64; `wasm32-wasip1` must give the same.
const BLAST_DIGEST: u64 = 0xcbcc_466d_b53c_f0e2;

#[path = "../../engine_destruction/tests/support/timing.rs"]
mod timing;

/// The one-wall reference in a game: the pinned charge above, through the whole runtime,
/// timed per tick. Run in release: `cargo test --release -p engine_destruction_2d --features
/// ecs --test blast -- --ignored --nocapture`, and report the machine.
#[test]
#[ignore = "timing; run in release and report the machine"]
fn the_wall_against_the_gates() {
    use engine_destruction::preset::gates;
    use timing::{RUNS, Samples, report, report_once, time};
    let scene = "2D wall, 210 bricks, 60 kJ charge";
    let (mut physics, mut destruction, mut share) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..RUNS {
        let (mut world, mut res) = start();
        let (mut p, mut ds, mut sh) = (Samples::default(), Samples::default(), Samples::default());
        for tick in 0..630 {
            if tick == 30 {
                charge(&mut res, DamageKind::Explosive, CHARGE_J);
            }
            let (_, a) = time(|| res.get_mut::<DynamicsWorld>().unwrap().step());
            let (_, b) = time(|| step_destruction(&mut world, &mut res));
            assert!(res.remove::<DestructionEvents>().unwrap().issue.is_none());
            if tick >= 30 {
                p.push(a);
                ds.push(b);
                sh.push(a + b);
            }
        }
        assert_eq!(
            digest(&res),
            BLAST_DIGEST,
            "the timed run is the pinned run"
        );
        physics.push(p);
        destruction.push(ds);
        share.push(sh);
    }
    report(scene, "solver step, all bodies", &physics, None);
    report(
        scene,
        "destruction step (analysis, settle, sections, push, collision), an upper bound on analysis",
        &destruction,
        Some(("2D analysis normal", gates::ANALYSIS_NORMAL_MS_2D, "worst")),
    );
    report(
        scene,
        "destruction share of physics (solver + destruction step)",
        &share,
        Some(("physics share", gates::PHYSICS_SHARE_MS, "worst")),
    );
    // Enabled, nothing breaking: the destruction step on a standing wall.
    let quiet: Vec<f64> = (0..RUNS)
        .map(|_| {
            let (mut world, mut res) = start();
            let mut total = 0.0;
            for _ in 0..1000 {
                res.get_mut::<DynamicsWorld>().unwrap().step();
                total += time(|| step_destruction(&mut world, &mut res)).1;
                res.remove::<DestructionEvents>();
            }
            total / 1000.0
        })
        .collect();
    report_once(
        scene,
        "quiet destruction step, standing wall",
        &quiet,
        Some(("idle check", gates::IDLE_CHECK_MS)),
    );
}
