//! Game saves of the shared runtime (`PDR1`): a running wall saved mid-collapse or as a
//! settled ruin loads into a freshly started world, continues the same way, and anything
//! malformed or mismatched is refused without changing the runtime.
#![cfg(feature = "ecs")]
use engine_core::{Resources, Transform, World};
use engine_destruction::{
    MaterialPreset, Preset, Recipe, SaveDiff, StructureId, journal::DamageKind,
};
use engine_destruction_2d::{
    DrawBody, SideViewSave,
    runtime::{Destruction2d, DestructionEvents, DestructionSave, PendingBlast, step_destruction},
};
use engine_physics_rapier2d::{BodyKind, Collider2d, DynamicsWorld, RigidBody2d, Settings, Shape};
use engine_scene::destruction::Destructible;
use std::collections::BTreeMap;

fn scene() -> (World, BTreeMap<u64, engine_core::Entity>, DynamicsWorld) {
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
                half: [400.0, 16.0],
            },
            ..Collider2d::default()
        },
        ..RigidBody2d::default()
    };
    sim.spawn(&ground, [320.0, 216.0], 0.0).unwrap();
    (world, ids, sim)
}

/// A freshly started game: the scene, its runtime and solver.
fn start() -> (World, Resources) {
    let (world, ids, mut sim) = scene();
    let d = Destruction2d::build(&world, &ids, &mut sim, None);
    let mut res = Resources::default();
    res.insert(sim);
    res.insert(d);
    (world, res)
}

/// Step to runtime tick `until`, with sledgehammer blows on ticks 30 to 32.
fn play(world: &mut World, res: &mut Resources, until: u64) {
    while res.get::<Destruction2d>().unwrap().tick() < until {
        let tick = res.get::<Destruction2d>().unwrap().tick();
        if (30..=32).contains(&tick) {
            res.get_mut::<Destruction2d>()
                .unwrap()
                .hit(StructureId(5), DamageKind::Melee, 400.0, [320.0, 168.0], 9)
                .unwrap();
        }
        res.get_mut::<DynamicsWorld>().unwrap().step();
        step_destruction(world, res);
        let out = res.remove::<DestructionEvents>().unwrap();
        assert!(out.issue.is_none(), "{:?}", out.issue);
    }
}

fn save(res: &Resources) -> Vec<u8> {
    let d = res.get::<Destruction2d>().unwrap();
    d.save(res.get::<DynamicsWorld>().unwrap())
        .unwrap()
        .encode()
        .unwrap()
}

fn load(bytes: &[u8]) -> (World, Resources) {
    let (world, mut res) = start();
    let save = DestructionSave::decode(bytes).unwrap();
    let mut sim = res.remove::<DynamicsWorld>().unwrap();
    res.get_mut::<Destruction2d>()
        .unwrap()
        .restore(&mut sim, &save)
        .unwrap();
    res.insert(sim);
    (world, res)
}

/// Tick, journal, and each body's ID and state with its pose as bits.
type State = (u64, (u64, u64), Vec<(String, Vec<u32>)>);

/// Every destruction body as exact bits, with the runtime's tick and journal. Stress cues
/// come from the latest analysis, which a loaded structure redoes on its next tick, so they
/// are compared only when `stress`.
fn state_of(res: &Resources, stress: bool) -> State {
    let d = res.get::<Destruction2d>().unwrap();
    let bodies: Vec<DrawBody> = d.bodies(res.get::<DynamicsWorld>().unwrap());
    let bits = bodies
        .into_iter()
        .map(|b| {
            let mut v: Vec<u32> = b.position.iter().map(|x| x.to_bits()).collect();
            v.push(b.rotation.to_bits());
            if stress {
                v.push(b.stress.to_bits());
            }
            v.push(b.sag_px.to_bits());
            (format!("{}:{:?}", b.id, b.state), v)
        })
        .collect();
    (d.tick(), d.journal(), bits)
}

fn state(res: &Resources) -> State {
    state_of(res, true)
}

/// As loaded: everything but the stress cues.
fn loaded(res: &Resources) -> State {
    state_of(res, false)
}

fn counts(res: &Resources) -> (u32, u32, u32, u32) {
    let s = &res.get::<Destruction2d>().unwrap().summary()[0];
    (s.intact, s.falling, s.waiting, s.rubble)
}

#[test]
fn a_wall_saved_mid_collapse_loads_into_a_fresh_world_and_comes_down_the_same_way() {
    // Unsaved, to the end.
    let (mut world, mut res) = start();
    play(&mut world, &mut res, 40);
    let mid = counts(&res);
    assert!(mid.1 > 0, "bricks are falling when saved: {mid:?}");
    let bytes = save(&res);
    let at_save = loaded(&res);
    play(&mut world, &mut res, 400);
    let unsaved = counts(&res);
    assert_eq!(unsaved.1, 0, "{unsaved:?}");

    // Loaded into a fresh world: the same bodies, poses, tick and journal as when saved.
    let (mut w1, mut r1) = load(&bytes);
    assert_eq!(loaded(&r1), at_save);
    assert_eq!(counts(&r1), mid);
    assert_eq!(
        save(&r1),
        bytes,
        "a loaded game saves back to the same bytes"
    );
    // Two loads continue identically, and settle into the same standing and fallen bricks.
    let (mut w2, mut r2) = load(&bytes);
    play(&mut w1, &mut r1, 400);
    play(&mut w2, &mut r2, 400);
    assert_eq!(state(&r1), state(&r2));
    assert_eq!(counts(&r1), unsaved);
    assert_eq!(save(&r1), save(&r2));
    // And the same bytes on every target.
    let settled = save(&r1);
    assert_eq!(fnv(&settled), LOADED_PIN, "{:#018x}", fnv(&settled));
    // Version 2 only adds the waiting blasts, none here: as version 1 the record is byte for
    // byte what it was before blasts existed.
    let mut v1 = settled[..settled.len() - 4].to_vec();
    v1[4] = 1;
    assert_eq!(&settled[settled.len() - 4..], &[0; 4]);
    assert_eq!(fnv(&v1), LOADED_PIN_V1, "{:#018x}", fnv(&v1));
}

/// FNV-1a of the loaded game's save once it has settled, pinned on native and `wasm32`.
const LOADED_PIN: u64 = 0x0eba_7811_aaf1_09e6;
/// The same record as version 1, as pinned before blasts.
const LOADED_PIN_V1: u64 = 0x06e5_6598_ce15_8917;

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[test]
fn a_settled_ruin_reloads_exactly_and_stays_put() {
    let (mut world, mut res) = start();
    play(&mut world, &mut res, 400);
    let bytes = save(&res);
    let (mut w1, mut r1) = load(&bytes);
    assert_eq!(loaded(&r1), loaded(&res));
    assert_eq!(save(&r1), bytes, "a loaded ruin saves to the same bytes");
    play(&mut world, &mut res, 460);
    play(&mut w1, &mut r1, 460);
    assert_eq!(state(&r1), state(&res));
}

#[test]
fn malformed_or_mismatched_saves_are_refused_and_change_nothing() {
    let (mut world, mut res) = start();
    play(&mut world, &mut res, 40);
    let bytes = save(&res);
    let good = DestructionSave::decode(&bytes).unwrap();

    // Decoding: truncated, trailing, wrong magic or version, a count beyond the bytes.
    let code = |b: &[u8]| DestructionSave::decode(b).unwrap_err().code;
    assert_eq!(code(&bytes[..bytes.len() - 1]), "destruction.bad_save");
    assert_eq!(code(&bytes[..20]), "destruction.bad_save");
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(code(&trailing), "destruction.bad_save");
    let mut version = bytes.clone();
    version[4] = 3;
    assert_eq!(code(&version), "destruction.bad_save");
    let mut count = bytes.clone();
    count[29..33].copy_from_slice(&u32::MAX.to_le_bytes());
    let err = DestructionSave::decode(&count).unwrap_err();
    assert_eq!(err.path, "save.structures");

    // Restoring: each refusal leaves the fresh runtime untouched.
    let refuse = |save: &DestructionSave, stepped: bool| {
        let (mut world, mut res) = start();
        if stepped {
            play(&mut world, &mut res, 1);
        }
        let before = loaded(&res);
        let mut sim = res.remove::<DynamicsWorld>().unwrap();
        let err = res
            .get_mut::<Destruction2d>()
            .unwrap()
            .restore(&mut sim, save)
            .unwrap_err();
        res.insert(sim);
        assert_eq!(loaded(&res), before, "{err:?}");
        err
    };
    assert_eq!(refuse(&good, true).code, "destruction.bad_save");
    let mut other = good.clone();
    other.structures[0].0.structure = StructureId(7);
    other.structures[0].1.structure = StructureId(7);
    assert_eq!(refuse(&other, false).code, "destruction.bad_save");
    let mut mismatched = good.clone();
    mismatched.structures[0].1.structure = StructureId(6);
    assert_eq!(refuse(&mismatched, false).code, "destruction.bad_save");
    let mut twice = good.clone();
    twice.structures.push(twice.structures[0].clone());
    assert_eq!(refuse(&twice, false).code, "destruction.bad_save");
    let mut recooked = good.clone();
    recooked.structures[0].0.cooked_hash ^= 1;
    assert_eq!(refuse(&recooked, false).code, "destruction.diff_mismatch");
    // A bad view record is refused after a good diff: the diff is not applied either.
    let mut bad_view = good.clone();
    bad_view.structures[0].1.sections[0].position[0] = f32::NAN;
    assert_eq!(refuse(&bad_view, false).code, "destruction.out_of_range_2d");
}

/// The container around the diff and view records, written by hand.
#[test]
fn the_record_layout_is_fixed_width_on_every_target() {
    let diff = SaveDiff {
        structure: StructureId(5),
        cooked_hash: 0x1122_3344_5566_7788,
        broken: Vec::new(),
        journal_seq: 2,
        loose: Vec::new(),
        wear: Vec::new(),
    };
    let view = SideViewSave {
        structure: StructureId(5),
        changes: 0,
        sections: Vec::new(),
        waiting: Vec::new(),
        gone: Vec::new(),
    };
    let save = DestructionSave {
        tick: 1,
        journal_len: 2,
        journal_digest: 0x0102_0304_0506_0708,
        structures: vec![(diff.clone(), view.clone())],
        blasts: vec![PendingBlast {
            structure: StructureId(5),
            position_m: [1.5, -0.25, 0.0],
            amount_j: 60_000.0,
        }],
    };
    let bytes = save.encode().unwrap();
    let head = "50445231\
        02\
        0100000000000000\
        0200000000000000\
        0807060504030201\
        01000000";
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    assert!(hex.starts_with(head), "{hex}");
    let (d, v) = (diff.encode().unwrap(), view.encode().unwrap());
    let mut rest = Vec::new();
    for part in [&d, &v] {
        rest.extend_from_slice(&u32::try_from(part.len()).unwrap().to_le_bytes());
        rest.extend_from_slice(part);
    }
    // Then the one waiting blast: structure 5 at (1.5, -0.25, 0) m with 60 kJ.
    let blasts = "01000000\
        0500000000000000\
        0000c03f000080be0000000000606a47";
    let tail: String = blasts.split_whitespace().collect();
    for b in hex_bytes(&tail) {
        rest.push(b);
    }
    assert_eq!(&bytes[33..], &rest[..]);
    assert_eq!(DestructionSave::decode(&bytes).unwrap(), save);
    // A version 1 record (before blasts) still loads, with none waiting.
    let mut v1 = bytes[..bytes.len() - 28].to_vec();
    v1[4] = 1;
    let old = DestructionSave::decode(&v1).unwrap();
    assert!(old.blasts.is_empty());
    assert_eq!(old.structures, save.structures);
    // Version 1 with blast bytes after it, or version 3, is refused.
    let mut trailing = bytes.clone();
    trailing[4] = 1;
    assert_eq!(
        DestructionSave::decode(&trailing).unwrap_err().code,
        "destruction.bad_save"
    );
    let mut v3 = bytes.clone();
    v3[4] = 3;
    let e = DestructionSave::decode(&v3).unwrap_err();
    assert_eq!(
        (e.code, e.path.as_str()),
        ("destruction.bad_save", "save.version")
    );
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
        .collect()
}
