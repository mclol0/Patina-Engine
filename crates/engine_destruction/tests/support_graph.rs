//! The support-and-stress graph proof: load to anchors, compression, tension, shear and
//! bending, budgeted dirty-only analysis, validation, and the corner-pillar acceptance test.
use engine_destruction::{
    Analysis, Analyzer, BondDef, BondId, LoadMode, MaterialPreset, PieceDef, PieceId, Role,
    Structure, StructureDef, StructureId, StructureSet,
};

const G: f64 = 9.81;
const CONCRETE: u16 = 0;
const WOOD: u16 = 1;

fn materials() -> Vec<engine_destruction::Material> {
    vec![
        MaterialPreset::Concrete.material(),
        MaterialPreset::Wood.material(),
    ]
}

fn piece(id: u32, role: Role, material: u16, mass_kg: f64, at: [f64; 3]) -> PieceDef {
    PieceDef {
        id: PieceId(id),
        role,
        material,
        mass_kg,
        centre_of_mass: at,
        shape: None,
    }
}

fn bond(
    id: u32,
    a: u32,
    b: u32,
    contact: [f64; 3],
    normal: [f64; 3],
    area: f64,
    m: u16,
) -> BondDef {
    BondDef {
        id: BondId(id),
        a: PieceId(a),
        b: PieceId(b),
        contact,
        normal,
        area_m2: area,
        material: m,
    }
}

const DOWN: [f64; 3] = [0.0, -1.0, 0.0];
const CORNERS: [(f64, f64); 4] = [(-2.85, -2.85), (2.85, -2.85), (-2.85, 2.85), (2.85, 2.85)];
const SLAB: u32 = 5;
/// A 6 m x 6 m x 0.2 m concrete floor.
const SLAB_KG: f64 = 6.0 * 6.0 * 0.2 * 2400.0;

/// Ground (piece 0), four 0.3 m concrete pillars 3 m tall at the corners (pieces 1-4, bonds
/// 1-4 to the ground) and the floor on top (piece 5, bonds 11-14 to the pillars).
fn house() -> StructureDef {
    let mut pieces = vec![piece(0, Role::Anchor, CONCRETE, 0.0, [0.0, -0.5, 0.0])];
    let mut bonds = Vec::new();
    for (i, (x, z)) in (1..).zip(CORNERS) {
        pieces.push(piece(
            i,
            Role::Structural,
            CONCRETE,
            0.3 * 0.3 * 3.0 * 2400.0,
            [x, 1.5, z],
        ));
        bonds.push(bond(i, i, 0, [x, 0.0, z], DOWN, 0.09, CONCRETE));
        bonds.push(bond(10 + i, SLAB, i, [x, 3.0, z], DOWN, 0.09, CONCRETE));
    }
    pieces.push(piece(
        SLAB,
        Role::Structural,
        CONCRETE,
        SLAB_KG,
        [0.0, 3.1, 0.0],
    ));
    StructureDef {
        id: StructureId(7),
        gravity: [0.0, -G, 0.0],
        materials: materials(),
        pieces,
        bonds,
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.0e-6 * b.abs().max(1.0)
}

#[test]
fn four_pillars_hold_the_floor_and_one_corner_pillar_does_not() {
    let def = house();
    assert!(def.validate().is_empty(), "{:?}", def.validate());
    let mut s = Structure::new(&def).unwrap();
    let a = s.analyze();
    assert_eq!(a.overloaded().count(), 0);
    for i in 11..=14 {
        let l = a.load(BondId(i)).unwrap();
        assert!(close(l.compression_n, SLAB_KG * G / 4.0), "{l:?}");
        assert_eq!(l.mode, LoadMode::Compression);
        assert!(l.tension_n == 0.0 && l.moment_nm.abs() < 1.0e-6);
    }
    // Each pillar's foot carries its quarter of the floor plus its own weight.
    let foot = a.load(BondId(1)).unwrap();
    assert!(close(foot.compression_n, SLAB_KG * G / 4.0 + 648.0 * G));

    // Knock out three pillars' joints with the floor: the floor is still connected to the
    // ground through the last pillar, but that joint would have to resist the floor's weight
    // times 4 m in bending.
    for i in 12..=14 {
        assert!(s.break_bond(BondId(i)).unwrap());
    }
    let a = s.analyze();
    assert!(a.unsupported.is_empty(), "connectivity alone still holds");
    let corner = a.load(BondId(11)).unwrap();
    assert_eq!(corner.mode, LoadMode::Bending);
    let lever = (2.85f64 * 2.85 * 2.0).sqrt();
    assert!(close(corner.moment_nm, SLAB_KG * G * lever), "{corner:?}");
    assert!(corner.utilisation > 10.0, "{corner:?}");
    assert_eq!(
        a.overloaded().map(|l| l.bond).collect::<Vec<_>>(),
        [BondId(11)],
        "the corner pillar does not hold the floor"
    );
}

#[test]
fn a_light_tabletop_on_one_leg_holds_because_the_numbers_say_it_can() {
    let def = StructureDef {
        id: StructureId(1),
        gravity: [0.0, -G, 0.0],
        materials: materials(),
        pieces: vec![
            piece(0, Role::Anchor, WOOD, 0.0, [0.0, -0.5, 0.0]),
            piece(
                1,
                Role::Structural,
                WOOD,
                0.2 * 0.2 * 0.7 * 500.0,
                [0.4, 0.35, 0.4],
            ),
            piece(
                2,
                Role::Structural,
                WOOD,
                1.0 * 1.0 * 0.05 * 500.0,
                [0.0, 0.725, 0.0],
            ),
        ],
        bonds: vec![
            bond(1, 1, 0, [0.4, 0.0, 0.4], DOWN, 0.04, WOOD),
            bond(2, 2, 1, [0.4, 0.7, 0.4], DOWN, 0.04, WOOD),
        ],
    };
    assert!(def.validate().is_empty(), "{:?}", def.validate());
    let a = Structure::new(&def).unwrap().analyze();
    let joint = a.load(BondId(2)).unwrap();
    assert_eq!(joint.mode, LoadMode::Bending);
    assert!(joint.utilisation < 0.01, "{joint:?}");
}

#[test]
fn a_hanging_piece_pulls_in_tension_and_a_wall_mounted_one_shears() {
    // A wall anchored to the ground, a sign bolted to its face and a lamp hanging from the
    // sign.
    let def = StructureDef {
        id: StructureId(2),
        gravity: [0.0, -G, 0.0],
        materials: materials(),
        pieces: vec![
            piece(0, Role::Anchor, CONCRETE, 0.0, [0.0, 1.0, 0.0]),
            piece(1, Role::Structural, WOOD, 20.0, [0.1, 2.0, 0.0]),
            piece(2, Role::Structural, WOOD, 5.0, [0.1, 1.5, 0.0]),
        ],
        bonds: vec![
            bond(1, 1, 0, [0.0, 2.0, 0.0], [-1.0, 0.0, 0.0], 0.01, WOOD),
            bond(2, 2, 1, [0.1, 1.8, 0.0], [0.0, 1.0, 0.0], 0.0004, WOOD),
        ],
    };
    let a = Structure::new(&def).unwrap().analyze();
    let lamp = a.load(BondId(2)).unwrap();
    assert_eq!(lamp.mode, LoadMode::Tension);
    assert!(close(lamp.tension_n, 5.0 * G) && lamp.compression_n == 0.0);
    let sign = a.load(BondId(1)).unwrap();
    assert!(close(sign.shear_n, 25.0 * G), "{sign:?}");
    assert!(sign.compression_n.abs() < 1.0e-9 && sign.tension_n.abs() < 1.0e-9);
}

#[test]
fn a_side_view_beam_spans_two_columns_and_overhangs_one_only_so_far() {
    const BEAM_KG: f64 = 4.0 * 0.2 * 0.2 * 500.0;
    // 2D: everything in the z = 0 plane. A 4 m wooden beam on two columns; then on one.
    let def = |columns: &[f64]| {
        let mut pieces = vec![
            piece(0, Role::Anchor, WOOD, 0.0, [0.0, -0.5, 0.0]),
            piece(9, Role::Structural, WOOD, BEAM_KG, [0.0, 2.1, 0.0]),
        ];
        let mut bonds = Vec::new();
        for (i, &x) in (1..).zip(columns) {
            pieces.push(piece(i, Role::Structural, WOOD, 40.0, [x, 1.0, 0.0]));
            bonds.push(bond(i, i, 0, [x, 0.0, 0.0], DOWN, 0.04, WOOD));
            bonds.push(bond(10 + i, 9, i, [x, 2.0, 0.0], DOWN, 0.04, WOOD));
        }
        StructureDef {
            id: StructureId(3),
            gravity: [0.0, -G, 0.0],
            materials: materials(),
            pieces,
            bonds,
        }
    };
    let both = Structure::new(&def(&[-1.9, 1.9])).unwrap().analyze();
    for b in [11, 12] {
        let l = both.load(BondId(b)).unwrap();
        assert_eq!(l.mode, LoadMode::Compression);
        assert!(close(l.compression_n, BEAM_KG * G / 2.0));
    }
    // Off-centre columns: the nearer one takes more, by the lever rule.
    let skew = Structure::new(&def(&[-1.0, 1.9])).unwrap().analyze();
    let (near, far) = (
        skew.load(BondId(11)).unwrap(),
        skew.load(BondId(12)).unwrap(),
    );
    assert!(close(near.compression_n + far.compression_n, BEAM_KG * G));
    assert!(close(near.compression_n, BEAM_KG * G * 1.9 / 2.9));
    // One column at the end: the whole beam's weight 1.9 m out, in bending.
    let one = Structure::new(&def(&[1.9])).unwrap().analyze();
    let l = one.load(BondId(11)).unwrap();
    assert_eq!(l.mode, LoadMode::Bending);
    assert!(close(l.moment_nm, BEAM_KG * G * 1.9));
}

#[test]
fn detached_sections_come_loose_as_one_island_each() {
    let mut s = Structure::new(&house()).unwrap();
    for i in 1..=4 {
        s.break_bond(BondId(i)).unwrap();
    }
    let a = s.analyze();
    assert_eq!(
        a.islands,
        [vec![
            PieceId(1),
            PieceId(2),
            PieceId(3),
            PieceId(4),
            PieceId(5)
        ]]
    );
    assert!(a.loads.is_empty());
    for i in 11..=14 {
        s.break_bond(BondId(i)).unwrap();
    }
    let a = s.analyze();
    assert_eq!(a.islands.len(), 5, "now every piece falls on its own");
}

fn stepped(s: &Structure, budget: u32) -> (Analysis, u32) {
    let mut analyzer = Analyzer::new(s);
    let mut steps = 0;
    loop {
        steps += 1;
        if let Some(a) = analyzer.step(s, budget) {
            return (a, steps);
        }
    }
}

#[test]
fn budgeted_analysis_matches_the_one_shot_result_bit_for_bit() {
    let mut s = Structure::new(&house()).unwrap();
    s.break_bond(BondId(13)).unwrap();
    let whole = s.analyze();
    for budget in [1, 2, 3, 5, 100] {
        let (a, steps) = stepped(&s, budget);
        assert_eq!(a, whole);
        assert_eq!(a.digest(), whole.digest());
        if budget == 1 {
            assert!(steps > 6, "the work really was split ({steps} steps)");
        }
    }
    // A structure that changes mid-analysis starts over on the new revision.
    let mut analyzer = Analyzer::new(&s);
    assert!(analyzer.step(&s, 2).is_none());
    s.break_bond(BondId(14)).unwrap();
    let a = loop {
        if let Some(a) = analyzer.step(&s, 2) {
            break a;
        }
    };
    assert_eq!(a, s.analyze());
}

#[test]
fn only_dirty_structures_are_analysed_and_a_quiet_world_does_no_work() {
    let mut world = StructureSet::default();
    assert_eq!(world.tick(4096), 0, "no structures, no work");
    world.insert(Structure::new(&house()).unwrap());
    let mut other = house();
    other.id = StructureId(8);
    world.insert(Structure::new(&other).unwrap());
    assert_eq!(world.dirty(), 2);
    // A small budget spreads the two analyses over several ticks.
    let mut ticks = 0;
    while world.dirty() > 0 {
        let spent = world.tick(4);
        assert!(spent <= 4, "{spent}");
        ticks += 1;
    }
    assert!(ticks > 2);
    assert!(world.analysis(StructureId(7)).is_some());
    assert_eq!(world.tick(4096), 0, "nothing dirty, nothing analysed");

    // Damage re-analyses only the damaged structure.
    world.break_bond(StructureId(8), BondId(12)).unwrap();
    assert!(
        world.analysis(StructureId(8)).is_none(),
        "stale until analysed"
    );
    assert_eq!(world.dirty(), 1);
    let spent = world.tick(4096);
    let a = world.analysis(StructureId(8)).unwrap();
    assert_eq!(spent, a.work);
    assert_eq!(a.revision, 1);
    assert_eq!(world.analysis(StructureId(7)).unwrap().revision, 0);
    assert!(world.break_bond(StructureId(9), BondId(1)).is_err());
    assert!(
        !world.break_bond(StructureId(8), BondId(12)).unwrap(),
        "already broken"
    );
    assert_eq!(world.dirty(), 0, "breaking a broken bond changes nothing");
}

#[test]
fn the_analysis_digest_is_pinned() {
    // Fixed-width digest of a damaged house; the same bytes on 64-bit native and wasm32.
    let mut s = Structure::new(&house()).unwrap();
    s.break_bond(BondId(13)).unwrap();
    assert_eq!(s.analyze().digest(), GOLDEN);
}
const GOLDEN: u64 = 0x9bc4_74ef_caba_6529;

#[test]
fn validation_reports_structured_issues() {
    let codes = |def: &StructureDef| -> Vec<&'static str> {
        def.validate().iter().map(|i| i.code).collect()
    };
    let mut no_anchor = house();
    no_anchor.pieces[0].role = Role::Structural;
    no_anchor.pieces[0].mass_kg = 1.0;
    assert_eq!(codes(&no_anchor), ["destruction.no_anchor"]);

    let mut floating = house();
    floating
        .pieces
        .push(piece(6, Role::Structural, CONCRETE, 10.0, [9.0, 9.0, 9.0]));
    let issues = floating.validate();
    assert_eq!(issues[0].code, "destruction.unsupported_piece");
    assert_eq!(issues[0].path, "pieces[id=6]");

    let mut cantilever = house();
    cantilever.bonds.retain(|b| !(12..=14).contains(&b.id.0));
    let issues = cantilever.validate();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].code, "destruction.overloaded_at_rest");
    assert_eq!(issues[0].path, "bonds[id=11]");
    assert!(issues[0].got.contains("Bending"), "{:?}", issues[0]);
    assert!(!issues[0].hint.is_empty());

    let mut broken = house();
    broken.bonds[0].area_m2 = 0.0;
    broken.bonds[1].b = PieceId(99);
    broken.bonds[2].normal = [0.0, -2.0, 0.0];
    broken.pieces[1].mass_kg = f64::NAN;
    broken.materials[0].tensile_pa = -1.0;
    assert_eq!(
        codes(&broken),
        [
            "destruction.bad_material",
            "destruction.absurd_mass",
            "destruction.bad_area",
            "destruction.unknown_piece",
            "destruction.bad_bond_geometry",
        ]
    );
    assert!(Structure::new(&broken).is_err());
}

#[test]
fn cooked_structures_round_trip_and_unknown_fields_are_refused() {
    let def = house();
    let json = serde_json::to_value(&def).unwrap();
    assert_eq!(
        serde_json::from_value::<StructureDef>(json.clone()).unwrap(),
        def
    );
    let mut extra = json;
    extra["pieces"][0]["colour"] = "red".into();
    let err = serde_json::from_value::<StructureDef>(extra).unwrap_err();
    assert!(err.to_string().contains("unknown field `colour`"), "{err}");
}
