//! 2D A: a two-storey dollhouse stands on fixed pieces. A sledgehammer through one support
//! makes it fail joint by joint, and the sections that come loose fall as compound bodies
//! and settle into rubble, within the preset's cap.
use engine_destruction::{
    BondDef, BondId, Budgets, CookSpec, Hit, JournalEvent, MaterialPreset, PieceDef, PieceId,
    PieceShape, Preset, Recipe, Role, Structure, StructureDef, StructureId, StructureSet,
    journal::{DamageKind, encode_journal},
};
use engine_destruction_2d::{PieceState, SideView2d};
use engine_physics_rapier2d::{BodyKind, Collider2d, DynamicsWorld, RigidBody2d, Settings, Shape};

const ORIGIN: [f32; 2] = [400.0, 300.0];

/// Columns of four 0.5 m segments at x = +-2.2 m on each storey, under 5 m slabs of five
/// 1 m pieces. Concrete, metres, y up.
fn dollhouse() -> StructureDef {
    let concrete = MaterialPreset::Concrete.material();
    let density = concrete.density_kg_m3;
    let mut pieces = vec![PieceDef {
        id: PieceId(0),
        role: Role::Anchor,
        material: 0,
        mass_kg: 0.0,
        centre_of_mass: [0.0, -0.5, 0.0],
        shape: None,
    }];
    let mut bonds = Vec::new();
    let add = |pieces: &mut Vec<PieceDef>, centre: [f64; 3], half_m: [f64; 3]| {
        let id = u32::try_from(pieces.len()).unwrap();
        pieces.push(PieceDef {
            id: PieceId(id),
            role: Role::Structural,
            material: 0,
            mass_kg: density * 8.0 * half_m[0] * half_m[1] * half_m[2],
            centre_of_mass: centre,
            shape: Some(PieceShape::Box { half_m }),
        });
        id
    };
    let mut bond = |a: u32, b: u32, contact: [f64; 3], normal: [f64; 3], area_m2: f64| {
        let id = u32::try_from(bonds.len() + 1).unwrap();
        bonds.push(BondDef {
            id: BondId(id),
            a: PieceId(a),
            b: PieceId(b),
            contact,
            normal,
            area_m2,
            material: 0,
        });
    };
    let down = [0.0, -1.0, 0.0];
    let mut below = [0u32, 0u32];
    let mut base = 0.0;
    for _storey in 0..2 {
        for (side, x) in [-2.2f64, 2.2].into_iter().enumerate() {
            for k in 0..4u32 {
                let y = base + 0.25 + 0.5 * f64::from(k);
                let id = add(&mut pieces, [x, y, 0.0], [0.15, 0.25, 0.15]);
                bond(id, below[side], [x, y - 0.25, 0.0], down, 0.09);
                below[side] = id;
            }
        }
        let y = base + 2.1;
        let slab: Vec<u32> = (0..5)
            .map(|i| add(&mut pieces, [-2.0 + f64::from(i), y, 0.0], [0.5, 0.1, 0.15]))
            .collect();
        for w in slab.windows(2) {
            let x = -2.0 + f64::from(w[0] - slab[0]) + 0.5;
            bond(w[1], w[0], [x, y, 0.0], [-1.0, 0.0, 0.0], 0.06);
        }
        for (side, x) in [-2.2f64, 2.2].into_iter().enumerate() {
            let end = if side == 0 { slab[0] } else { slab[4] };
            bond(end, below[side], [x, y - 0.1, 0.0], down, 0.09);
            below[side] = end;
        }
        base += 2.2;
    }
    StructureDef {
        id: StructureId(42),
        gravity: [0.0, -9.81, 0.0],
        materials: vec![concrete],
        pieces,
        bonds,
    }
}

fn world() -> DynamicsWorld {
    let mut w = DynamicsWorld::new(Settings::default()).unwrap();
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
    w.spawn(&ground, [ORIGIN[0], ORIGIN[1] + 16.0], 0.0)
        .unwrap();
    w
}

/// A fixed-tick game loop: analyse within budget, settle, hand loose islands to the solver.
struct Game {
    set: StructureSet,
    world: DynamicsWorld,
    view: SideView2d,
    journal: Vec<JournalEvent>,
    tick: u64,
    units: u32,
}
impl Game {
    fn new(def: &StructureDef, budgets: Budgets) -> Self {
        let mut world = world();
        let view = SideView2d::build(&mut world, def, ORIGIN, budgets).unwrap();
        let mut set = StructureSet::default();
        set.insert(Structure::new(def).unwrap());
        Self {
            set,
            world,
            view,
            journal: Vec::new(),
            tick: 0,
            units: budgets.analysis_units_per_tick,
        }
    }
    fn hit(&mut self, kind: DamageKind, amount: f32, at_m: [f32; 2]) {
        let hit = Hit {
            piece: PieceId(1),
            kind,
            amount,
            position: [at_m[0], at_m[1], 0.0],
            direction: [1.0, 0.0, 0.0],
            source: 1,
        };
        let id = self.view.id();
        self.journal
            .extend(self.set.damage(id, self.tick, &hit).unwrap());
    }
    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick += 1;
            self.set.tick(self.units);
            let events = self.set.settle(self.tick);
            self.view.apply(&mut self.world, &events).unwrap();
            self.journal.extend(events);
            self.world.step();
            self.view.tick(&mut self.world).unwrap();
        }
    }
    /// Bonds broken by overload, not by a hit, in journal order.
    fn broken_by_load(&self) -> Vec<(u64, u32)> {
        let hits: Vec<u64> = self
            .journal
            .iter()
            .filter_map(|e| match e {
                JournalEvent::Damage { tick, .. } => Some(*tick),
                _ => None,
            })
            .collect();
        self.journal
            .iter()
            .filter_map(|e| match e {
                JournalEvent::BondBroken { tick, bond, .. } if !hits.contains(tick) => {
                    Some((*tick, bond.0))
                }
                _ => None,
            })
            .collect()
    }
}

#[test]
fn the_dollhouse_stands_until_a_support_is_cut_then_fails_and_settles_into_rubble() {
    let def = dollhouse();
    assert!(def.validate().is_empty(), "{:#?}", def.validate());
    let structural = Preset::Structural.budgets_2d(false);
    let mut g = Game::new(&def, structural);
    // Standing: nothing breaks, nothing falls, everything is a fixed piece.
    g.run(120);
    assert!(g.journal.is_empty(), "{:?}", g.journal);
    assert_eq!((g.view.active(), g.view.rubble()), (0, 0));
    assert!(g.world.state("destruct-42-p1").is_some());

    // One sledgehammer blow through the left ground-floor column, at its middle joint.
    g.hit(DamageKind::Melee, 400.0, [-2.2, 1.0]);
    assert_eq!(
        g.journal
            .iter()
            .filter(|e| matches!(e, JournalEvent::BondBroken { .. }))
            .count(),
        1,
        "one joint in reach: {:?}",
        g.journal
    );
    g.run(1800);
    // The cut left the floor and roof cantilevered off the right column. They failed under
    // load one joint per analysis, the floor's first, and then the left side came loose.
    assert_eq!(
        g.broken_by_load(),
        [(121, 12), (122, 26)],
        "{:?}",
        g.journal
    );
    let detached: Vec<&Vec<PieceId>> = g
        .journal
        .iter()
        .filter_map(|e| match e {
            JournalEvent::Detached { island, .. } => Some(island),
            _ => None,
        })
        .collect();
    assert!(!detached.is_empty(), "sections came loose");
    // Everything that came loose has settled; nothing is still falling or waiting.
    assert_eq!((g.view.active(), g.view.waiting()), (0, 0));
    assert_eq!(
        g.view.rubble(),
        u32::try_from(detached.len()).unwrap(),
        "each section settled as one rubble body"
    );
    // The right ground-floor column still stands, and rubble lies lower than it was built.
    for p in 5..9 {
        assert_eq!(
            g.view.state(PieceId(p)),
            Some(PieceState::Intact),
            "piece {p}"
        );
    }
    let mut fell = 0;
    for (id, kind) in g.view.sections() {
        assert_eq!(kind, BodyKind::Fixed, "{id} is rubble");
        let y = g.world.state(id).unwrap().position[1];
        let top_of_house = ORIGIN[1] - 32.0 * 4.4;
        assert!(
            y > top_of_house && y <= ORIGIN[1],
            "{id} at y {y} is between roof and ground"
        );
        fell += 1;
    }
    assert!(fell >= 1);
    // The roof's left end came down; its right end still sits on the right column.
    assert_eq!(g.view.state(PieceId(22)), Some(PieceState::Rubble));
    assert_eq!(g.view.state(PieceId(26)), Some(PieceState::Intact));
}

#[test]
fn over_the_cap_sections_wait_their_turn_in_journal_order_and_never_vanish() {
    let planks = CookSpec {
        recipe: Recipe::Grid {
            size_m: [0.8, 0.8, 0.8],
            cells: [4, 1, 1],
        },
        material: MaterialPreset::Wood,
        origin: [0.0; 3],
    }
    .cook(StructureId(9))
    .unwrap();
    let one = Budgets {
        active_bodies: Some(1),
        analysis_units_per_tick: 4096,
    };
    let mut g = Game::new(&planks, one);
    g.hit(DamageKind::Explosive, 1.0e6, [0.0, 0.4]);
    g.run(1);
    assert_eq!((g.view.active(), g.view.waiting()), (1, 3));
    // Waiting planks keep their fixed bodies.
    let waiting: Vec<u32> = (1..5)
        .filter(|p| g.view.state(PieceId(*p)) == Some(PieceState::Waiting))
        .collect();
    assert_eq!(waiting.len(), 3);
    for p in &waiting {
        assert!(g.world.state(&format!("destruct-9-p{p}")).is_some());
    }
    let mut order = Vec::new();
    for _ in 0..2400 {
        g.run(1);
        for (id, kind) in g.view.sections() {
            if kind == BodyKind::Dynamic && !order.iter().any(|o: &String| o == id) {
                order.push(id.to_owned());
            }
        }
        assert!(g.view.active() <= 1, "the cap holds");
    }
    assert_eq!(
        (g.view.active(), g.view.waiting(), g.view.rubble()),
        (0, 0, 4)
    );
    // The planks that waited fell in journal order.
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted, "{order:?}");
}

#[test]
fn a_cap_of_zero_drops_loose_pieces_from_collision() {
    let def = dollhouse();
    let zero = Budgets {
        active_bodies: Some(0),
        analysis_units_per_tick: 4096,
    };
    let mut g = Game::new(&def, zero);
    g.hit(DamageKind::Melee, 400.0, [-2.2, 1.0]);
    g.run(600);
    let gone: Vec<u32> = (1..u32::try_from(def.pieces.len()).unwrap())
        .filter(|p| g.view.state(PieceId(*p)) == Some(PieceState::Gone))
        .collect();
    assert!(!gone.is_empty());
    for p in gone {
        assert!(g.world.state(&format!("destruct-42-p{p}")).is_none());
    }
    assert_eq!(g.view.active(), 0);
}

#[test]
fn bad_structures_and_repeated_events_are_refused_without_side_effects() {
    let mut world = world();
    let budgets = Preset::Structural.budgets_2d(false);
    let mut shapeless = dollhouse();
    shapeless.pieces[3].shape = None;
    let e = SideView2d::build(&mut world, &shapeless, ORIGIN, budgets)
        .err()
        .unwrap();
    assert_eq!(
        (e.code, e.path.as_str()),
        ("destruction.shapeless_piece", "pieces[3].shape")
    );
    let far = SideView2d::build(&mut world, &dollhouse(), [2.0e6, 0.0], budgets)
        .err()
        .unwrap();
    assert_eq!(far.code, "destruction.out_of_range_2d");
    assert_eq!(
        world.ids().count(),
        1,
        "only the ground: nothing half-built"
    );

    let mut view = SideView2d::build(&mut world, &dollhouse(), ORIGIN, budgets).unwrap();
    let event = JournalEvent::Detached {
        tick: 1,
        structure: StructureId(42),
        island: vec![PieceId(3), PieceId(4)],
    };
    view.apply(&mut world, std::slice::from_ref(&event))
        .unwrap();
    let again = view.apply(&mut world, &[event]).err().unwrap();
    assert_eq!(again.code, "destruction.piece_not_intact");
    // Another structure's events are not ours.
    let other = JournalEvent::Detached {
        tick: 1,
        structure: StructureId(7),
        island: vec![PieceId(1)],
    };
    view.apply(&mut world, &[other]).unwrap();
    assert_eq!(view.state(PieceId(1)), Some(PieceState::Intact));
    view.remove(&mut world);
    assert_eq!(world.ids().count(), 1, "remove takes every body it spawned");
}

#[test]
fn the_same_cut_gives_the_same_ruin_on_every_target() {
    let run = || {
        let mut g = Game::new(&dollhouse(), Preset::Structural.budgets_2d(false));
        g.hit(DamageKind::Melee, 400.0, [-2.2, 1.0]);
        g.run(900);
        let bytes = encode_journal(&g.journal).unwrap();
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |b: &[u8]| {
            for x in b {
                h = (h ^ u64::from(*x)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        eat(&bytes);
        let ids: Vec<String> = g.view.sections().map(|(id, _)| id.to_owned()).collect();
        for id in ids {
            eat(id.as_bytes());
            let s = g.world.state(&id).unwrap();
            for v in [s.position[0], s.position[1], s.rotation] {
                eat(&v.to_bits().to_le_bytes());
            }
        }
        (g.journal.len(), h)
    };
    let first = run();
    assert_eq!(first, run());
    assert_eq!(first, RUIN_PIN, "{:#x}", first.1);
}
/// Pinned from native x86_64; `wasm32-wasip1` must give the same.
const RUIN_PIN: (usize, u64) = (5, 0x7d78_9d79_0db1_8b26);
