//! Gates for the 3D rigid-body boundary (docs/destruction.md, decision 1): determinism with
//! pins shared by native, wasm32-wasip1 and browsers, plus physical sanity and refusals.
#![cfg(feature = "solver")]
#[path = "../examples/common/gate.rs"]
mod gate;

use engine_physics_rapier3d::{Bodies3d, Part3, Piece3, Pose3, Settings3, Shape3};

/// Pinned from native x86_64; wasm32-wasip1 and browsers must give the same.
const GATE_PIN: gate::Outcome = gate::Outcome {
    last: 0x05ad_45b7_369c_7cf4,
    trail: 0x6314_dc07_3540_ecb2,
    entered: 229,
    asleep: 41,
};

#[test]
fn the_gate_scene_gives_the_same_state_on_every_target() {
    let a = gate::run();
    assert_eq!(a, gate::run(), "two runs in one process differ");
    assert_eq!(a, GATE_PIN, "{a:#x?}");
}

#[test]
fn loose_sections_land_on_the_ground_and_the_standing_wall_stays_quiet() {
    let mut w = gate::build();
    for _ in 0..gate::TICKS {
        w.step();
        // Fixed bricks touch each other but never report it.
        assert!(
            w.contacts()
                .iter()
                .all(|p| !(p.first.starts_with("wall-") && p.second.starts_with("wall-"))),
            "{:?}",
            w.contacts()
        );
    }
    for i in 0..gate::LOOSE {
        let s = w.state(&format!("destruct-3-c{i}")).unwrap();
        // Resting on the slab or the pile, never through it, and still on the slab.
        assert!(s.pose.position[1] > 0.0, "c{i} fell through: {s:?}");
        assert!(
            s.pose.position[0].abs() < 20.0 && s.pose.position[2].abs() < 20.0,
            "c{i}: {s:?}"
        );
    }
    let wall = w.state("wall-5").unwrap();
    assert_eq!(
        wall.pose,
        Pose3::at([-1.0, 0.75, -3.0]),
        "fixed pieces never move"
    );
    assert!(
        w.contacts()
            .iter()
            .any(|p| p.first == "destruct-3-c0" || p.second == "destruct-3-c0")
    );
}

fn brick(id: &str) -> Piece3 {
    Piece3 {
        id: id.into(),
        parts: vec![Part3 {
            shape: Shape3::Box {
                half: [0.5, 0.5, 0.5],
            },
            offset: [0.0; 3],
            mass_kg: 10.0,
        }],
        fixed: false,
        friction: 0.5,
    }
}

#[test]
fn bad_bodies_are_refused_with_a_code_and_path_and_change_nothing() {
    let mut w = Bodies3d::new(Settings3::default()).unwrap();
    w.spawn(&brick("a"), Pose3::at([0.0, 1.0, 0.0]), [0.0; 3])
        .unwrap();
    let before = w.digest();
    let code = |r: Result<(), engine_physics_rapier3d::Refusal>| r.unwrap_err().code;
    assert_eq!(
        code(w.spawn(&brick("a"), Pose3::at([0.0; 3]), [0.0; 3])),
        "physics3d.duplicate_body"
    );
    assert_eq!(
        code(w.spawn(&brick("bad id!"), Pose3::at([0.0; 3]), [0.0; 3])),
        "physics3d.bad_id"
    );
    let tilted = Pose3 {
        position: [0.0; 3],
        rotation: [1.0, 1.0, 0.0, 0.0],
    };
    assert_eq!(
        code(w.spawn(&brick("b"), tilted, [0.0; 3])),
        "physics3d.bad_pose"
    );
    assert_eq!(
        code(w.spawn(&brick("b"), Pose3::at([f32::NAN, 0.0, 0.0]), [0.0; 3])),
        "physics3d.bad_pose"
    );
    assert_eq!(
        code(w.spawn(&brick("b"), Pose3::at([1.0e6, 0.0, 0.0]), [0.0; 3])),
        "physics3d.bad_pose"
    );
    // A flat hull is refused by the solver after a good part was built: nothing is added.
    let mut flat = brick("b");
    flat.parts.push(Part3 {
        shape: Shape3::Hull {
            points: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
        },
        offset: [0.0; 3],
        mass_kg: 1.0,
    });
    let refusal = w.spawn(&flat, Pose3::at([0.0; 3]), [0.0; 3]).unwrap_err();
    assert_eq!(refusal.code, "physics3d.flat_hull");
    assert_eq!(refusal.path, "bodies[b].parts[1].shape.points");
    let mut heavy = brick("b");
    heavy.parts[0].mass_kg = 0.0;
    assert_eq!(
        code(w.spawn(&heavy, Pose3::at([0.0; 3]), [0.0; 3])),
        "physics3d.bad_part"
    );
    let mut many = brick("b");
    many.parts = vec![many.parts[0].clone(); 65];
    assert_eq!(
        code(w.spawn(&many, Pose3::at([0.0; 3]), [0.0; 3])),
        "physics3d.bad_parts"
    );
    assert_eq!(w.ids().collect::<Vec<_>>(), ["a"]);
    assert_eq!(w.digest(), before);
    // Impulses: unknown, non-finite and fixed targets are refused.
    assert_eq!(
        code(w.apply_impulse("nope", [0.0; 3])),
        "physics3d.unknown_body"
    );
    assert_eq!(
        code(w.apply_impulse("a", [f32::INFINITY, 0.0, 0.0])),
        "physics3d.bad_impulse"
    );
    let mut fixed = brick("f");
    fixed.fixed = true;
    w.spawn(&fixed, Pose3::at([3.0, 0.0, 0.0]), [0.0; 3])
        .unwrap();
    assert_eq!(
        code(w.apply_impulse("f", [1.0, 0.0, 0.0])),
        "physics3d.bad_impulse"
    );
    assert!(
        Bodies3d::new(Settings3 {
            gravity: [0.0, f32::NAN, 0.0],
            fixed_hz: 60
        })
        .is_err()
    );
    assert!(
        Bodies3d::new(Settings3 {
            gravity: [0.0; 3],
            fixed_hz: 0
        })
        .is_err()
    );
    // Removing a body forgets it.
    assert!(w.remove("a") && !w.remove("a"));
    assert!(w.state("a").is_none());
}

#[test]
fn a_pushed_section_moves_by_its_impulse_over_its_mass() {
    let mut w = Bodies3d::new(Settings3 {
        gravity: [0.0; 3],
        fixed_hz: 60,
    })
    .unwrap();
    w.spawn(&brick("a"), Pose3::at([0.0; 3]), [0.0; 3]).unwrap();
    w.apply_impulse("a", [20.0, 0.0, 0.0]).unwrap();
    w.step();
    let s = w.state("a").unwrap();
    assert!(
        (s.velocity[0] - 2.0).abs() < 1.0e-4,
        "10 kg, 20 kg m/s: {s:?}"
    );
}

/// Diagnosis: per-tick digests and, on request, every body's state bits at one tick.
#[test]
#[ignore = "diagnosis; run with --ignored --nocapture"]
fn dump_trail() {
    let at: Option<u64> = std::env::var("GATE_AT").ok().and_then(|s| s.parse().ok());
    let mut w = gate::build();
    println!("t0 {:016x}", w.digest());
    for tick in 1..=gate::TICKS {
        if tick % 120 == 0 {
            for i in (0..gate::LOOSE).step_by(7) {
                let _ = w.apply_impulse(&format!("destruct-3-c{i}"), [40.0, 120.0, -25.0]);
            }
        }
        w.step();
        println!("t{tick} {:016x}", w.digest());
        if Some(tick) == at || (at.is_none() && tick == 1) {
            let ids: Vec<String> = w.ids().map(str::to_owned).collect();
            for id in ids {
                let s = w.state(&id).unwrap();
                let bits: Vec<String> = s
                    .pose
                    .position
                    .iter()
                    .chain(&s.pose.rotation)
                    .chain(&s.velocity)
                    .chain(&s.angular_velocity)
                    .map(|x| format!("{:08x}", x.to_bits()))
                    .collect();
                println!("b{tick} {id} {} {}", bits.join(" "), s.sleeping);
            }
        }
    }
}
