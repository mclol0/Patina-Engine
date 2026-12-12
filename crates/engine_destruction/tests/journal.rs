//! The destruction journal and save diff: fixed-width bytes pinned, bounded decoding, and a
//! damaged structure rebuilt from cooked data plus its diff.
use engine_destruction::{
    BondDef, BondId, BondWear, DamageKind, Hit, JournalEvent, MaterialPreset, PieceDef, PieceId,
    Role, SaveDiff, Structure, StructureDef, StructureId,
    journal::{decode_journal, encode_journal},
};

fn events() -> Vec<JournalEvent> {
    vec![
        JournalEvent::Damage {
            tick: 0x0102_0304_0506_0708,
            structure: StructureId(7),
            piece: PieceId(3),
            kind: DamageKind::Explosive,
            amount: 1500.0,
            position: [1.0, 2.5, -3.0],
            direction: [0.0, -1.0, 0.0],
            source: 42,
        },
        JournalEvent::BondBroken {
            tick: 601,
            structure: StructureId(7),
            bond: BondId(12),
        },
        JournalEvent::Detached {
            tick: 601,
            structure: StructureId(7),
            island: vec![PieceId(5), PieceId(6)],
        },
        JournalEvent::Damage {
            tick: 602,
            structure: StructureId(7),
            piece: PieceId(5),
            kind: DamageKind::Custom(9),
            amount: 0.5,
            position: [0.0; 3],
            direction: [1.0, 0.0, 0.0],
            source: 0,
        },
        JournalEvent::Reset {
            tick: u64::MAX,
            structure: StructureId(u64::MAX),
        },
    ]
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn journal_bytes_round_trip_and_are_pinned() {
    let bytes = encode_journal(&events()).unwrap();
    assert_eq!(decode_journal(&bytes).unwrap(), events());
    // Fixed-width little endian: identical on 64-bit native and wasm32.
    assert_eq!(bytes.len(), JOURNAL_GOLDEN.len() / 2);
    assert_eq!(hex(&bytes), JOURNAL_GOLDEN);
    // Events also read as JSON for tools and agents.
    let json = serde_json::to_value(&events()[1]).unwrap();
    assert_eq!(json["event"], "bond_broken");
}
/// Written independently from the documented layout (Python `struct`), not by the encoder.
const JOURNAL_GOLDEN: &str = "50444a31010500000001080706050403020107000000000000000300000003000080bb440000803f00002040000040c000000000000080bf000000002a0000000000000002590200000000000007000000000000000c0000000359020000000000000700000000000000020000000500000006000000015a0200000000000007000000000000000500000009800000003f0000000000000000000000000000803f0000000000000000000000000000000004ffffffffffffffffffffffffffffffff";

#[test]
fn malformed_journals_are_refused_with_structured_issues() {
    let good = encode_journal(&events()).unwrap();
    let code = |bytes: &[u8]| decode_journal(bytes).unwrap_err().code;
    assert_eq!(
        code(&good[..good.len() - 1]),
        "destruction.decode_truncated"
    );
    let mut trailing = good.clone();
    trailing.push(0);
    assert_eq!(code(&trailing), "destruction.decode_trailing");
    let mut version = good.clone();
    version[4] = 9;
    assert_eq!(code(&version), "destruction.decode_header");
    let mut tag = good.clone();
    tag[9] = 77;
    assert_eq!(code(&tag), "destruction.decode_event");
    // A count near 2^32 is refused before anything is allocated.
    let mut huge = good[..5].to_vec();
    huge.extend_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(code(&huge), "destruction.decode_count");
    // A count within the cap but larger than the bytes left is refused the same way.
    let mut short = good[..5].to_vec();
    short.extend_from_slice(&4096u32.to_le_bytes());
    assert_eq!(code(&short), "destruction.decode_count");
    let issue = decode_journal(&huge).unwrap_err();
    assert_eq!(issue.got, u32::MAX.to_string());
    assert!(!issue.hint.is_empty());
    // Encoding refuses more events than the cap rather than truncating.
    let many = vec![events()[4].clone(); 4097];
    assert_eq!(
        encode_journal(&many).unwrap_err().code,
        "destruction.encode_too_large"
    );
}

/// Ground, two columns and a beam across them.
fn bridge() -> StructureDef {
    let down = [0.0, -1.0, 0.0];
    let piece = |id, role, mass_kg, x: f64, y| PieceDef {
        id: PieceId(id),
        role,
        material: 0,
        mass_kg,
        centre_of_mass: [x, y, 0.0],
        shape: None,
    };
    let bond = |id, a, b, x: f64, y| BondDef {
        id: BondId(id),
        a: PieceId(a),
        b: PieceId(b),
        contact: [x, y, 0.0],
        normal: down,
        area_m2: 0.04,
        material: 0,
    };
    StructureDef {
        id: StructureId(31),
        gravity: [0.0, -9.81, 0.0],
        materials: vec![MaterialPreset::Wood.material()],
        pieces: vec![
            piece(0, Role::Anchor, 0.0, 0.0, -0.5),
            piece(1, Role::Structural, 40.0, -1.9, 1.0),
            piece(2, Role::Structural, 40.0, 1.9, 1.0),
            piece(3, Role::Structural, 80.0, 0.0, 2.1),
        ],
        bonds: vec![
            bond(1, 1, 0, -1.9, 0.0),
            bond(2, 2, 0, 1.9, 0.0),
            bond(3, 3, 1, -1.9, 2.0),
            bond(4, 3, 2, 1.9, 2.0),
        ],
    }
}

#[test]
fn a_damaged_structure_is_rebuilt_from_cooked_data_and_its_diff() {
    let def = bridge();
    let mut live = Structure::new(&def).unwrap();
    let intact = live.save_diff(0);
    assert!(
        intact.broken.is_empty(),
        "an intact structure costs a version check"
    );
    live.break_bond(BondId(4)).unwrap();
    live.break_bond(BondId(2)).unwrap();
    // The right column came loose and was reported; the left one took a blow it survived.
    let analysis = live.analyze();
    assert_eq!(live.detach(5, &analysis).unwrap().len(), 1);
    let tap = Hit {
        piece: PieceId(1),
        kind: DamageKind::Melee,
        amount: 2.0,
        position: [-1.9, 0.2, 0.0],
        direction: [1.0, 0.0, 0.0],
        source: 9,
    };
    let events = live.damage(6, &tap).unwrap();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, JournalEvent::BondBroken { .. }))
    );
    let diff = live.save_diff(17);
    assert_eq!(diff.broken, [BondId(2), BondId(4)]);
    assert_eq!(diff.loose, [PieceId(2)]);
    assert_eq!(diff.wear.len(), 1, "{:?}", diff.wear);
    let worn = diff.wear[0];
    assert!(worn.damage_j > 0.0 && worn.strain == 0.0, "{worn:?}");
    let bytes = diff.encode().unwrap();
    // The v2 layout, written independently with Python struct from the fields:
    // '<4sBQQQI2II1II' + 'I d d' per wear entry.
    assert_eq!(
        hex(&bytes),
        diff_golden_v2(worn),
        "{worn:?} {:#x}",
        worn.damage_j.to_bits()
    );
    let decoded = SaveDiff::decode(&bytes).unwrap();
    assert_eq!(decoded, diff);

    let mut loaded = Structure::new(&def).unwrap();
    loaded.apply_diff(&decoded).unwrap();
    assert_eq!(loaded.analyze().loads, live.analyze().loads);
    assert_eq!(loaded.analyze().islands, live.analyze().islands);
    assert_eq!(
        loaded.save_diff(17),
        diff,
        "loose pieces and wear survive the round trip"
    );
    // A loaded structure does not report the loose column again.
    let again = loaded.analyze();
    assert_eq!(loaded.detach(18, &again).unwrap(), []);
    // Version 1 bytes (no loose pieces or wear) still load.
    let v1 = SaveDiff::decode(&unhex(DIFF_GOLDEN_V1)).unwrap();
    assert_eq!(
        (v1.broken.clone(), v1.loose.len(), v1.wear.len()),
        (diff.broken.clone(), 0, 0)
    );
    // Wear the diff also breaks, or past what the bond can take, is refused.
    for bad in [
        BondWear {
            bond: BondId(2),
            damage_j: 0.0,
            strain: 0.1,
        },
        BondWear {
            bond: BondId(1),
            damage_j: 1.0e12,
            strain: 0.0,
        },
        BondWear {
            bond: BondId(1),
            damage_j: 0.0,
            strain: 1.0,
        },
        BondWear {
            bond: BondId(1),
            damage_j: f64::NAN,
            strain: 0.0,
        },
    ] {
        let mut d = diff.clone();
        d.wear = vec![bad];
        let mut fresh = Structure::new(&def).unwrap();
        let code = fresh.apply_diff(&d).unwrap_err().code;
        assert!(
            matches!(code, "destruction.unknown_bond" | "destruction.bad_wear"),
            "{code}"
        );
        assert_eq!(
            fresh.save_diff(0),
            Structure::new(&def).unwrap().save_diff(0),
            "nothing applied"
        );
    }
    let mut d = diff.clone();
    d.loose = vec![PieceId(77)];
    assert_eq!(
        Structure::new(&def)
            .unwrap()
            .apply_diff(&d)
            .unwrap_err()
            .code,
        "destruction.unknown_piece"
    );

    // A diff for other cooked data is refused and changes nothing.
    let mut edited = def.clone();
    edited.pieces[3].mass_kg = 81.0;
    let mut other = Structure::new(&edited).unwrap();
    assert_eq!(
        other.apply_diff(&decoded).unwrap_err().code,
        "destruction.diff_mismatch"
    );
    assert_eq!(other.revision(), 0);
    let mut bad = decoded.clone();
    bad.broken.push(BondId(99));
    let mut fresh = Structure::new(&def).unwrap();
    assert_eq!(
        fresh.apply_diff(&bad).unwrap_err().code,
        "destruction.unknown_bond"
    );
    assert_eq!(fresh.is_intact(BondId(2)), Some(true), "nothing applied");

    // Unsorted or repeated IDs in the bytes are refused.
    let mut repeated = diff.clone();
    repeated.broken = vec![BondId(4), BondId(2)];
    let unsorted = repeated.encode().unwrap();
    assert_eq!(
        SaveDiff::decode(&unsorted).unwrap_err().code,
        "destruction.decode_unsorted"
    );
    let mut twice = diff.clone();
    twice.loose = vec![PieceId(2), PieceId(2)];
    assert_eq!(
        SaveDiff::decode(&twice.encode().unwrap()).unwrap_err().code,
        "destruction.decode_unsorted"
    );
    // Version 3 is refused.
    let mut future = bytes.clone();
    future[4] = 3;
    assert_eq!(
        SaveDiff::decode(&future).unwrap_err().code,
        "destruction.decode_header"
    );
}
/// A version 1 diff, as an older build wrote it.
const DIFF_GOLDEN_V1: &str =
    "50445331011f00000000000000d05d0479caf08db01100000000000000020000000200000004000000";

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// The v2 golden: header, the v1 fields, one loose piece and the one worn bond, whose
/// damage comes from the hit (its bits are printed on mismatch).
fn diff_golden_v2(w: BondWear) -> String {
    let fixed = "50445331021f00000000000000d05d0479caf08db0110000000000000002000000020000000400000001000000020000000100000001000000";
    format!(
        "{fixed}{}{}",
        hex(&w.damage_j.to_le_bytes()),
        hex(&w.strain.to_le_bytes())
    )
}

#[test]
fn the_cooked_content_hash_ignores_listing_order_and_sees_every_change() {
    let def = bridge();
    let mut shuffled = def.clone();
    shuffled.pieces.reverse();
    shuffled.bonds.reverse();
    assert_eq!(def.content_hash(), shuffled.content_hash());
    assert_eq!(def.content_hash(), CONTENT_GOLDEN);
    let mut moved = def.clone();
    moved.bonds[2].contact[0] = -1.8;
    assert_ne!(moved.content_hash(), def.content_hash());
    let mut renamed = def.clone();
    renamed.materials[0].name = "oak".into();
    assert_ne!(renamed.content_hash(), def.content_hash());
}
const CONTENT_GOLDEN: u64 = 0xb08df0ca79045dd0;
