//! Analysis timing against the plan's gates, on whatever machine runs it. Ignored by default;
//! run with `cargo test --release -p engine_destruction --test measure -- --ignored --nocapture`
//! (and the same binary on `wasm32-wasip1` and in a browser, `tools/destruction_verify`) and
//! report the machine with the numbers. Each wall's analysis digest is pinned, so every timed
//! target analyses the same thing.
use engine_destruction::{
    BondDef, BondId, MaterialPreset, PieceDef, PieceId, Role, Structure, StructureDef, StructureId,
    StructureSet,
    preset::{DEFAULT_ANALYSIS_UNITS_PER_TICK, WEAK_DEVICE_ANALYSIS_UNITS_PER_TICK, gates},
};
#[path = "support/timing.rs"]
mod timing;
use timing::{RUNS, Samples, report, report_once, time};

/// A brick wall `w` x `h`, each brick bonded to the one below and the one beside it, on a
/// ground anchor.
fn wall(w: u32, h: u32) -> StructureDef {
    let mut pieces = vec![PieceDef {
        id: PieceId(0),
        role: Role::Anchor,
        material: 0,
        mass_kg: 0.0,
        centre_of_mass: [0.0, -0.5, 0.0],
        shape: None,
    }];
    let mut bonds = Vec::new();
    let id = |x: u32, y: u32| 1 + y * w + x;
    let mut next = 0;
    let mut bond = |a: u32, b: u32, contact: [f64; 3], normal: [f64; 3]| {
        next += 1;
        bonds.push(BondDef {
            id: BondId(next),
            a: PieceId(a),
            b: PieceId(b),
            contact,
            normal,
            area_m2: 0.02,
            material: 0,
        });
    };
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (f64::from(x) * 0.2 + 0.1, f64::from(y) * 0.1 + 0.05);
            pieces.push(PieceDef {
                id: PieceId(id(x, y)),
                role: Role::Structural,
                material: 0,
                mass_kg: 4.0,
                centre_of_mass: [cx, cy, 0.0],
                shape: None,
            });
            let below = if y == 0 { 0 } else { id(x, y - 1) };
            bond(id(x, y), below, [cx, cy - 0.05, 0.0], [0.0, -1.0, 0.0]);
            if x > 0 {
                bond(
                    id(x, y),
                    id(x - 1, y),
                    [cx - 0.1, cy, 0.0],
                    [-1.0, 0.0, 0.0],
                );
            }
        }
    }
    StructureDef {
        id: StructureId(1),
        gravity: [0.0, -9.81, 0.0],
        materials: vec![MaterialPreset::Brick.material()],
        pieces,
        bonds,
    }
}

/// Analysis digests of the three walls with one bottom bond broken, pinned on native x86_64;
/// `wasm32-wasip1` and the browser must give the same.
const WALL_PINS: [u64; 3] = [
    0xac3c_7af2_3e93_2831,
    0x696f_eb94_877a_42d2,
    0x14b3_60dc_0402_aed2,
];

#[test]
fn the_measured_walls_analyse_the_same_on_every_target() {
    for ((w, h), pin) in [(16, 16), (64, 64), (64, 256)].into_iter().zip(WALL_PINS) {
        let mut s = Structure::new(&wall(w, h)).unwrap();
        s.break_bond(BondId(1)).unwrap();
        let d = s.analyze().digest();
        assert_eq!(d, pin, "{} pieces: {d:#018x}", w * h);
    }
}

#[test]
#[ignore = "timing; run in release and report the machine"]
fn analysis_time_against_the_gates() {
    // One ground anchor holds at most MAX_BONDS_PER_PIECE (64) bricks, so walls stay 64 wide.
    for ((w, h), pin) in [(16, 16), (64, 64), (64, 256)].into_iter().zip(WALL_PINS) {
        let scene = format!("wall {} pieces", w * h);
        let mut s = Structure::new(&wall(w, h)).unwrap();
        s.break_bond(BondId(1)).unwrap();
        // Whole analysis in one go: best and median of 20.
        let mut whole = Vec::new();
        for _ in 0..20 {
            let (a, ms) = time(|| s.analyze());
            assert_eq!(a.digest(), pin);
            whole.push(ms);
        }
        report_once(
            &scene,
            "whole analysis",
            &whole,
            Some(("analysis cap", gates::ANALYSIS_CAP_MS)),
        );
        // Spread over ticks at the desktop and weak-device budgets.
        for (units, normal, cap) in [
            (
                DEFAULT_ANALYSIS_UNITS_PER_TICK,
                gates::ANALYSIS_NORMAL_MS,
                gates::ANALYSIS_CAP_MS,
            ),
            (
                WEAK_DEVICE_ANALYSIS_UNITS_PER_TICK,
                gates::ANALYSIS_NORMAL_MS_WEAK,
                gates::ANALYSIS_CAP_MS_WEAK,
            ),
        ] {
            let mut runs = Vec::new();
            for _ in 0..RUNS {
                let mut world = StructureSet::default();
                world.insert(s.clone());
                let mut ticks = Samples::default();
                while world.dirty() > 0 {
                    let (_, ms) = time(|| world.tick(units));
                    ticks.push(ms);
                }
                assert_eq!(world.analysis(StructureId(1)).unwrap().digest(), pin);
                runs.push(ticks);
            }
            let metric = format!("analysis at {units} units/tick");
            report(
                &scene,
                &format!("{metric}, normal"),
                &runs,
                Some(("normal", normal, "mean")),
            );
            report(
                &scene,
                &format!("{metric}, cap"),
                &runs,
                Some(("cap", cap, "worst")),
            );
        }
        // A quiet tick: nothing dirty. Timed 10,000 at a time; the mean per tick.
        let mut world = StructureSet::default();
        world.insert(s.clone());
        while world.dirty() > 0 {
            world.tick(DEFAULT_ANALYSIS_UNITS_PER_TICK);
        }
        let quiet: Vec<f64> = (0..RUNS)
            .map(|_| {
                let (_, ms) = time(|| {
                    for _ in 0..10_000 {
                        std::hint::black_box(world.tick(DEFAULT_ANALYSIS_UNITS_PER_TICK));
                    }
                });
                ms / 10_000.0
            })
            .collect();
        report_once(
            &scene,
            "quiet analysis tick",
            &quiet,
            Some(("idle check", gates::IDLE_CHECK_MS)),
        );
    }
}
