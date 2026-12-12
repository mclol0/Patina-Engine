//! Analysis timing against the plan's gates, on whatever machine runs it. Ignored by default;
//! run with `cargo test --release -p engine_destruction --test measure -- --ignored --nocapture`
//! and report the machine with the numbers.
use engine_destruction::{
    BondDef, BondId, MaterialPreset, PieceDef, PieceId, Role, Structure, StructureDef, StructureId,
    StructureSet,
};
use std::time::Instant;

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

#[test]
#[ignore = "timing; run in release and report the machine"]
fn analysis_time_against_the_gates() {
    // One ground anchor holds at most MAX_BONDS_PER_PIECE (64) bricks, so walls stay 64 wide.
    for (w, h) in [(16, 16), (64, 64), (64, 256)] {
        let mut s = Structure::new(&wall(w, h)).unwrap();
        s.break_bond(BondId(1)).unwrap();
        let runs = 20;
        let mut best = f64::MAX;
        let mut total = 0.0;
        for _ in 0..runs {
            let t = Instant::now();
            let a = s.analyze();
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            std::hint::black_box(a);
            best = best.min(ms);
            total += ms;
        }
        // Spread over ticks at the default unit budget.
        let mut world = StructureSet::default();
        world.insert(s.clone());
        let mut worst_tick = 0.0f64;
        let mut ticks = 0;
        while world.dirty() > 0 {
            let t = Instant::now();
            world.tick(engine_destruction::preset::DEFAULT_ANALYSIS_UNITS_PER_TICK);
            worst_tick = worst_tick.max(t.elapsed().as_secs_f64() * 1000.0);
            ticks += 1;
        }
        let quiet = Instant::now();
        for _ in 0..1000 {
            world.tick(4096);
        }
        // Mean of 1000 quiet ticks, in milliseconds.
        let quiet_ms = quiet.elapsed().as_secs_f64() * 1000.0 / 1000.0;
        println!(
            "{} pieces: whole analysis best {best:.3} ms, mean {:.3} ms; at 4096 units/tick {ticks} ticks, worst tick {worst_tick:.3} ms; quiet tick {:.6} ms",
            w * h,
            total / f64::from(runs),
            quiet_ms,
        );
    }
}
