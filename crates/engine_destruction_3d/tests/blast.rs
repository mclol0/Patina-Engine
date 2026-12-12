//! The 3D view's blast push: an explosive hit throws the sections it frees away from the
//! charge, once, after the structure settles; other hits never push; the push is capped and
//! can be turned off; bad or too many blasts are refused; and the same charge gives the same
//! ruin on every target.
use engine_destruction::{
    BondId, CookSpec, Hit, JournalEvent, MaterialPreset, PieceId, Recipe, Structure, StructureDef,
    StructureId,
    graph::StructureSet,
    journal::DamageKind,
    preset::{Budgets, MAX_BLAST_SPEED_MPS, Preset},
};
use engine_destruction_3d::{MAX_PENDING_BLASTS, PieceState, StructureView3d};
use engine_physics_rapier3d::{Bodies3d, Part3, Piece3, Pose3, Settings3, Shape3};

const ROOMY: Budgets = Budgets {
    active_bodies: Some(512),
    analysis_units_per_tick: 4096,
};
/// A 4 m by 2 m concrete wall, 0.4 m thick, of 32 half-metre blocks, standing on the ground.
const CELLS: [u32; 3] = [8, 4, 1];
/// The charge: against the wall's face (0.3 m in front of it), on block 19, part way up.
const BLOCK: usize = 19;
/// About a kilogram of TNT. Blocks the charge frees beside and below it are pushed into the
/// standing wall and the ground, whose friction stops them where they are; those it frees
/// above and in front are thrown clear.
const CHARGE_J: f32 = 4.0e6;

fn wall() -> StructureDef {
    CookSpec {
        recipe: Recipe::Grid {
            size_m: [4.0, 2.0, 0.4],
            cells: CELLS,
        },
        material: MaterialPreset::Concrete,
        origin: [0.0; 3],
    }
    .cook(StructureId(3))
    .unwrap()
}

struct Game {
    set: StructureSet,
    bodies: Bodies3d,
    view: StructureView3d,
    /// This tick's journal events not yet given to the view.
    events: Vec<JournalEvent>,
    tick: u64,
    /// Sections pushed, by tick.
    pushed: Vec<(u64, Vec<String>)>,
    /// Every falling section's velocity just after the tick that pushed.
    thrown: Vec<(String, [f32; 3], [f32; 3])>,
}

impl Game {
    fn new(push: bool) -> Self {
        let def = wall();
        let mut bodies = Bodies3d::new(Settings3::default()).unwrap();
        let ground = Piece3 {
            id: "ground".into(),
            parts: vec![Part3 {
                shape: Shape3::Box {
                    half: [50.0, 0.5, 50.0],
                },
                offset: [0.0; 3],
                mass_kg: 1.0,
            }],
            fixed: true,
            friction: 0.8,
        };
        bodies
            .spawn(&ground, Pose3::at([0.0, -0.5, 0.0]), [0.0; 3])
            .unwrap();
        let mut view = StructureView3d::build(&mut bodies, &def, [0.0; 3], ROOMY).unwrap();
        if push {
            view.set_blast_push(Preset::Structural.blast_push());
        }
        let mut set = StructureSet::default();
        set.insert(Structure::new(&def).unwrap());
        Self {
            set,
            bodies,
            view,
            events: Vec::new(),
            tick: 0,
            pushed: Vec::new(),
            thrown: Vec::new(),
        }
    }

    /// The charge's position: in front of block `BLOCK`, in the structure's metres.
    fn charge_at(&self) -> (PieceId, [f32; 3]) {
        let c = &self.view.chunks(&self.bodies)[BLOCK];
        let p = c.position;
        (c.key.piece, [p[0], p[1], p[2] - 0.5])
    }

    /// Hit block `BLOCK`: a charge against its face, anything else on the block itself.
    /// Returns the bonds broken.
    fn hit(&mut self, kind: DamageKind, amount: f32) -> usize {
        let (piece, mut at) = self.charge_at();
        if kind != DamageKind::Explosive {
            at[2] += 0.5;
        }
        let hit = Hit {
            piece,
            kind,
            amount,
            position: at,
            direction: [0.0, 0.0, 1.0],
            source: 1,
        };
        let events = self.set.damage(StructureId(3), self.tick, &hit).unwrap();
        let broke = events
            .iter()
            .filter(|e| matches!(e, JournalEvent::BondBroken { .. }))
            .count();
        self.events.extend(events);
        broke
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick += 1;
            self.set.tick(4096);
            let settle = self.set.settle(self.tick);
            self.view.apply(&mut self.bodies, &settle).unwrap();
            self.events.extend(settle);
            let pushed = self
                .view
                .throw(&mut self.bodies, &self.set, &self.events)
                .unwrap();
            self.events.clear();
            if !pushed.is_empty() {
                self.thrown = self
                    .view
                    .chunks(&self.bodies)
                    .iter()
                    .filter(|c| c.state == PieceState::Falling)
                    .map(|c| {
                        let s = self.bodies.state(&c.body).unwrap();
                        (c.body.clone(), s.pose.position, s.velocity)
                    })
                    .collect();
                self.pushed.push((self.tick, pushed));
            }
            self.bodies.step();
            self.view.tick(&mut self.bodies).unwrap();
        }
    }

    /// Every falling section's speed now.
    fn speeds(&self) -> Vec<f32> {
        self.view
            .chunks(&self.bodies)
            .iter()
            .filter(|c| c.state == PieceState::Falling)
            .map(|c| {
                let v = self.bodies.state(&c.body).unwrap().velocity;
                (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
            })
            .collect()
    }
}

#[test]
fn an_explosive_hit_throws_the_sections_it_frees_away_from_the_charge() {
    let mut g = Game::new(true);
    let (_, charge) = g.charge_at();
    assert!(g.hit(DamageKind::Explosive, CHARGE_J) > 0);
    g.run(1);
    // Pushed once, on the tick the wall settled, every section that came loose.
    assert_eq!(g.pushed.len(), 1, "{:?}", g.pushed);
    let (_, pushed) = &g.pushed[0];
    assert!(pushed.len() >= 8, "{pushed:?}");
    assert!(g.view.pending_blasts().is_empty());
    let mut sorted = pushed.clone();
    sorted.sort();
    assert_eq!(&sorted, pushed, "in body-ID order");
    for (body, at, v) in &g.thrown {
        assert!(pushed.contains(body), "{body} fell but was not pushed");
        let away = [0, 1, 2].map(|a| at[a] - charge[a]);
        let outward = away[0] * v[0] + away[1] * v[1] + away[2] * v[2];
        assert!(outward > 0.0, "{body} at {at:?} thrown {v:?}");
        assert!(v[2] > 0.5, "{body} thrown back from the face: {v:?}");
        let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        assert!(speed > 1.0 && speed <= MAX_BLAST_SPEED_MPS, "{speed}");
    }
    // Without the push the same sections come loose and are not thrown.
    let mut off = Game::new(false);
    off.hit(DamageKind::Explosive, CHARGE_J);
    assert!(off.view.pending_blasts().is_empty(), "nothing waits");
    off.run(1);
    assert!(off.pushed.is_empty());
    assert_eq!(off.view.active(), g.view.active());
    assert!(off.speeds().iter().all(|s| *s < 0.01), "{:?}", off.speeds());
    // Settled, the push throws the rubble well clear of the wall's face; without it the
    // blocks fall at its foot.
    g.run(600);
    off.run(600);
    let reach = |g: &Game| {
        g.view
            .chunks(&g.bodies)
            .iter()
            .filter(|c| c.state == PieceState::Rubble)
            .map(|c| c.position[2])
            .fold(0.0_f32, f32::max)
    };
    assert_eq!((g.view.active(), off.view.active()), (0, 0));
    assert!(reach(&g) > 2.0, "{}", reach(&g));
    let clear = g
        .view
        .chunks(&g.bodies)
        .iter()
        .filter(|c| c.state == PieceState::Rubble && c.position[2] > 0.5)
        .count();
    assert!(clear >= 4, "{clear} blocks thrown clear of the face");
    assert!(reach(&off) < 0.6, "{}", reach(&off));
}

#[test]
fn melee_bullet_impact_and_debris_never_push_and_a_harmless_charge_waits_for_nothing() {
    // Every other kind, as hard as it comes: those that break the wall free blocks and throw
    // none; none waits. (Bullets chip light cover and do not break concrete.)
    let mut broke = Vec::new();
    for kind in [
        DamageKind::Melee,
        DamageKind::Bullet,
        DamageKind::Impact,
        DamageKind::Debris,
        DamageKind::Custom(7),
    ] {
        let mut g = Game::new(true);
        if g.hit(kind, 1.0e7) > 0 {
            broke.push(kind);
        }
        g.run(1);
        assert!(g.view.pending_blasts().is_empty(), "{kind:?}");
        g.run(29);
        assert!(g.pushed.is_empty(), "{kind:?} pushed {:?}", g.pushed);
        if broke.last() == Some(&kind) {
            assert!(g.view.active() > 0, "{kind:?} frees blocks");
            assert!(
                g.speeds().iter().all(|s| *s < 2.0),
                "{kind:?}: {:?}",
                g.speeds()
            );
        }
    }
    assert!(
        broke.contains(&DamageKind::Melee) && broke.contains(&DamageKind::Impact),
        "{broke:?}"
    );
    let mut g = Game::new(true);
    assert_eq!(g.hit(DamageKind::Explosive, 0.0), 0);
    g.run(1);
    assert!(g.view.pending_blasts().is_empty());
}

#[test]
fn a_spent_blast_never_pushes_what_a_later_hit_frees() {
    let mut g = Game::new(true);
    g.hit(DamageKind::Explosive, CHARGE_J);
    g.run(600);
    assert_eq!(g.pushed.len(), 1);
    let rubble = g.view.rubble();
    // A sledgehammer on the wall's far end frees more blocks: nobody throws them.
    let far = g
        .view
        .chunks(&g.bodies)
        .iter()
        .find(|c| c.state == PieceState::Intact && c.position[0] > 1.5 && c.position[1] > 1.0)
        .map(|c| (c.key.piece, c.position))
        .unwrap();
    let hit = Hit {
        piece: far.0,
        kind: DamageKind::Melee,
        amount: 1.0e7,
        position: far.1,
        direction: [0.0, 0.0, 1.0],
        source: 2,
    };
    g.events
        .extend(g.set.damage(StructureId(3), g.tick, &hit).unwrap());
    g.run(1);
    assert!(g.view.active() > 0, "the hammer frees blocks");
    assert_eq!(g.pushed.len(), 1, "{:?}", g.pushed);
    assert!(g.speeds().iter().all(|s| *s < 0.01), "{:?}", g.speeds());
    assert!(g.view.rubble() >= rubble);
}

#[test]
fn a_huge_charge_throws_no_faster_than_the_cap() {
    let mut g = Game::new(true);
    g.hit(DamageKind::Explosive, 1.0e30);
    g.run(1);
    assert!(!g.pushed.is_empty());
    for (body, _, v) in &g.thrown {
        let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        assert!(
            speed > MAX_BLAST_SPEED_MPS * 0.9 && speed <= MAX_BLAST_SPEED_MPS * 1.0001,
            "{body}: {speed}"
        );
    }
}

/// An explosive `Damage` followed by a bond it broke, as `StructureSet::damage` returns them.
fn charge(amount: f32, position: [f32; 3]) -> [JournalEvent; 2] {
    [
        JournalEvent::Damage {
            tick: 0,
            structure: StructureId(3),
            piece: PieceId(1),
            kind: DamageKind::Explosive,
            amount,
            position,
            direction: [0.0, 0.0, 1.0],
            source: 1,
        },
        JournalEvent::BondBroken {
            tick: 0,
            structure: StructureId(3),
            bond: BondId(1),
        },
    ]
}

#[test]
fn turning_the_push_off_drops_waiting_blasts_and_cosmetic_has_none() {
    assert_eq!(Preset::Cosmetic.blast_push(), None);
    let mut g = Game::new(true);
    g.hit(DamageKind::Explosive, CHARGE_J);
    // Given to the view before the wall has settled, the blast waits.
    let events = std::mem::take(&mut g.events);
    let unsettled = StructureSet::default();
    assert!(
        g.view
            .throw(&mut g.bodies, &unsettled, &events)
            .unwrap()
            .is_empty()
    );
    assert_eq!(g.view.pending_blasts().len(), 1);
    g.view.set_blast_push(None);
    assert!(g.view.pending_blasts().is_empty());
    assert_eq!(g.view.blast_push(), None);
    g.run(1);
    assert!(g.view.active() > 0);
    assert!(g.pushed.is_empty());
    assert!(g.speeds().iter().all(|s| *s < 0.01));
    // Another structure's charge, or a charge that broke nothing, never waits.
    let mut g = Game::new(true);
    let [damage, broken] = charge(CHARGE_J, [0.0; 3]);
    let other = JournalEvent::Damage {
        tick: 0,
        structure: StructureId(4),
        piece: PieceId(1),
        kind: DamageKind::Explosive,
        amount: CHARGE_J,
        position: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
        source: 1,
    };
    let other_bond = JournalEvent::BondBroken {
        tick: 0,
        structure: StructureId(4),
        bond: BondId(1),
    };
    let later_bond = JournalEvent::BondBroken {
        tick: 1,
        structure: StructureId(3),
        bond: BondId(1),
    };
    g.view
        .throw(
            &mut g.bodies,
            &unsettled,
            &[
                other,
                other_bond,
                damage.clone(),
                later_bond,
                broken.clone(),
            ],
        )
        .unwrap();
    assert!(g.view.pending_blasts().is_empty());
    g.view
        .throw(&mut g.bodies, &unsettled, &[broken, damage])
        .unwrap();
    assert!(g.view.pending_blasts().is_empty());
}

#[test]
fn bad_or_too_many_blasts_are_refused_and_change_nothing() {
    let mut g = Game::new(true);
    let unsettled = StructureSet::default();
    for (amount, position) in [
        (f32::NAN, [0.0; 3]),
        (f32::INFINITY, [0.0; 3]),
        (-1.0, [0.0; 3]),
        (CHARGE_J, [f32::NAN, 0.0, 0.0]),
        (CHARGE_J, [0.0, 2.0e5, 0.0]),
    ] {
        let err = g
            .view
            .throw(&mut g.bodies, &unsettled, &charge(amount, position))
            .unwrap_err();
        assert_eq!(err.code, "destruction.bad_blast", "{amount} {position:?}");
        assert_eq!(err.path, "events[0]");
        assert!(g.view.pending_blasts().is_empty());
    }
    let cap = usize::try_from(MAX_PENDING_BLASTS).unwrap();
    let many: Vec<JournalEvent> = (0..cap).flat_map(|_| charge(CHARGE_J, [0.0; 3])).collect();
    g.view.throw(&mut g.bodies, &unsettled, &many).unwrap();
    assert_eq!(g.view.pending_blasts().len(), cap);
    let err = g
        .view
        .throw(&mut g.bodies, &unsettled, &charge(CHARGE_J, [0.0; 3]))
        .unwrap_err();
    assert_eq!(err.code, "destruction.too_many_blasts");
    assert_eq!(g.view.pending_blasts().len(), cap);
}

/// FNV-1a over the solver digest and every chunk's key, state and pose bits.
fn fold(g: &Game) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(&g.bodies.digest().to_le_bytes());
    for c in g.view.chunks(&g.bodies) {
        eat(&c.key.piece.0.to_le_bytes());
        eat(&[c.state as u8]);
        for v in c.position.iter().chain(&c.rotation) {
            eat(&v.to_bits().to_le_bytes());
        }
    }
    h
}

/// The thrown wall once settled, pinned on native and `wasm32`.
const BLAST_PIN: u64 = 0x0f40_6d51_001b_5a0a;

#[test]
fn the_same_charge_gives_the_same_ruin_on_every_target() {
    let ruin = |push: bool| {
        let mut g = Game::new(push);
        g.hit(DamageKind::Explosive, CHARGE_J);
        g.run(600);
        assert_eq!(g.view.active(), 0);
        fold(&g)
    };
    let thrown = ruin(true);
    assert_eq!(thrown, ruin(true), "the same run twice");
    assert_ne!(thrown, ruin(false), "the push changes the ruin");
    assert_eq!(thrown, BLAST_PIN, "{thrown:#018x}");
}

#[path = "../../engine_destruction/tests/support/timing.rs"]
mod timing;

/// The 3D wall reference: the pinned charge above, timed per tick. Run in release:
/// `cargo test --release -p engine_destruction_3d --test blast -- --ignored --nocapture`, and
/// report the machine.
#[test]
#[ignore = "timing; run in release and report the machine"]
fn the_3d_wall_against_the_gates() {
    use engine_destruction::preset::gates;
    use timing::{RUNS, Samples, report, report_once, time};
    let scene = "3D wall, 32 blocks, 4 MJ charge";
    let mut analysis = Vec::new();
    let (mut physics, mut destruction, mut share) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..RUNS {
        let mut g = Game::new(true);
        g.hit(DamageKind::Explosive, CHARGE_J);
        let (mut an, mut p, mut ds, mut sh) = (
            Samples::default(),
            Samples::default(),
            Samples::default(),
            Samples::default(),
        );
        // `Game::run`, one tick at a time, with each part timed.
        for _ in 0..600 {
            g.tick += 1;
            let busy = g.set.dirty() > 0;
            let (_, a) = time(|| g.set.tick(4096));
            if busy {
                an.push(a);
            }
            let (_, b) = time(|| {
                let settle = g.set.settle(g.tick);
                g.view.apply(&mut g.bodies, &settle).unwrap();
                g.events.extend(settle);
                g.view.throw(&mut g.bodies, &g.set, &g.events).unwrap();
                g.events.clear();
            });
            let (_, c) = time(|| g.bodies.step());
            let (_, d) = time(|| g.view.tick(&mut g.bodies).unwrap());
            p.push(c);
            ds.push(a + b + d);
            sh.push(a + b + c + d);
        }
        assert_eq!(fold(&g), BLAST_PIN, "the timed run is the pinned run");
        analysis.push(an);
        physics.push(p);
        destruction.push(ds);
        share.push(sh);
    }
    report(
        scene,
        "analysis, ticks with work, normal",
        &analysis,
        Some(("analysis normal", gates::ANALYSIS_NORMAL_MS, "mean")),
    );
    report(
        scene,
        "analysis, ticks with work, cap",
        &analysis,
        Some(("analysis cap", gates::ANALYSIS_CAP_MS, "worst")),
    );
    report(scene, "solver step, all bodies", &physics, None);
    report(
        scene,
        "destruction step (analysis, settle, sections, push)",
        &destruction,
        None,
    );
    report(
        scene,
        "destruction share of physics (solver + destruction step)",
        &share,
        Some(("physics share", gates::PHYSICS_SHARE_MS, "worst")),
    );
    let quiet: Vec<f64> = (0..RUNS)
        .map(|_| {
            let mut g = Game::new(true);
            let mut total = 0.0;
            for _ in 0..1000 {
                g.tick += 1;
                total += time(|| {
                    g.set.tick(4096);
                    let settle = g.set.settle(g.tick);
                    g.view.apply(&mut g.bodies, &settle).unwrap();
                    g.view.throw(&mut g.bodies, &g.set, &settle).unwrap();
                })
                .1;
                g.bodies.step();
                total += time(|| g.view.tick(&mut g.bodies).unwrap()).1;
            }
            assert_eq!(g.view.active(), 0);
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
