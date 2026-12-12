//! Convex polygon colliders: what is refused, and that the solver keeps them as authored.
#![cfg(feature = "solver")]
use engine_physics_rapier2d::*;

fn body(id: &str, kind: BodyKind, shape: Shape) -> RigidBody2d {
    RigidBody2d {
        id: id.into(),
        kind,
        collider: Collider2d {
            shape,
            ..Default::default()
        },
        ..Default::default()
    }
}
fn square(h: f32) -> Vec<[f32; 2]> {
    vec![[-h, -h], [h, -h], [h, h], [-h, h]]
}
fn triangle() -> Vec<[f32; 2]> {
    // Equilateral, side 16 px, centroid at the origin.
    let r = 16. / 3f32.sqrt();
    (0..3)
        .map(|i| {
            let a = std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / 3.;
            [r * a.cos(), -r * a.sin()]
        })
        .collect()
}
fn ground() -> RigidBody2d {
    body("ground", BodyKind::Fixed, Shape::Box { half: [200., 8.] })
}
/// Drop `shape` onto the ground for `ticks` and return its trace.
fn drop_on_ground(shape: Shape, angle: f32, ticks: u32) -> Vec<BodyState> {
    let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
    sim.spawn(&ground(), [0., 100.], 0.).unwrap();
    sim.spawn(&body("piece", BodyKind::Dynamic, shape), [0., 40.], angle)
        .unwrap();
    (0..ticks)
        .map(|_| {
            sim.step();
            sim.state("piece").unwrap()
        })
        .collect()
}

#[test]
fn polygons_are_checked_before_they_reach_the_solver() {
    assert_eq!(check_polygon(&square(8.)), Ok(()));
    assert_eq!(check_polygon(&triangle()), Ok(()));
    let mut cw = square(8.);
    cw.reverse();
    assert_eq!(check_polygon(&cw), Ok(()), "either winding");
    let refuse = |points: Vec<[f32; 2]>, needle: &str| {
        let e = check_polygon(&points).unwrap_err();
        assert!(e.contains(needle), "{points:?}: {e}");
        let mut b = body("p", BodyKind::Dynamic, Shape::Polygon { points });
        assert!(b.validate().unwrap_err().contains("invalid shape for p"));
        b.collider.shape = Shape::Box { half: [1., 1.] };
        assert!(b.validate().is_ok());
    };
    refuse(vec![[0., 0.], [1., 0.]], "3 to 16");
    let n17: Vec<_> = (0..17)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / 17.;
            [10. * a.cos(), 10. * a.sin()]
        })
        .collect();
    refuse(n17, "3 to 16");
    refuse(vec![[0., 0.], [f32::NAN, 0.], [0., 1.]], "point 1");
    refuse(vec![[0., 0.], [9000., 0.], [0., 1.]], "point 1");
    refuse(vec![[0., 0.], [0.001, 0.], [0., 0.001]], "area");
    refuse(vec![[0., 0.], [0., 0.], [8., 0.], [0., 8.]], "coincide");
    // A point along an edge would be merged away by the solver.
    refuse(vec![[0., 0.], [4., 0.], [8., 0.], [0., 8.]], "straight");
    // So would a corner of one degree.
    let one_degree = 1f32.to_radians();
    refuse(
        vec![[0., 0.], [8., 0.], [16., 8. * one_degree.tan()], [0., 8.]],
        "straight",
    );
    // An arrowhead bends the wrong way at its notch.
    refuse(vec![[0., 0.], [8., 4.], [0., 8.], [3., 4.]], "wrong way");
    // A pentagram turns the same way at every corner but crosses itself.
    let star: Vec<_> = (0..5)
        .map(|i| {
            let a = std::f32::consts::TAU * (2 * i) as f32 / 5.;
            [10. * a.cos(), 10. * a.sin()]
        })
        .collect();
    refuse(star, "not convex");
}

#[test]
fn polygon_bodies_round_trip_through_the_authored_json() {
    let b = body(
        "tri",
        BodyKind::Dynamic,
        Shape::Polygon { points: triangle() },
    );
    let v = serde_json::to_value(&b).unwrap();
    assert_eq!(v["collider"]["shape"]["kind"], "polygon");
    assert_eq!(serde_json::from_value::<RigidBody2d>(v).unwrap(), b);
    let unknown = serde_json::json!({"kind":"polygon","points":[[0,0],[1,0],[0,1]],"holes":[]});
    assert!(serde_json::from_value::<Shape>(unknown).is_err());
}

#[test]
fn a_square_polygon_falls_and_rests_like_the_box_it_describes() {
    let boxed = drop_on_ground(Shape::Box { half: [8., 8.] }, 0., 240);
    let poly = drop_on_ground(Shape::Polygon { points: square(8.) }, 0., 240);
    let (b, p) = (boxed.last().unwrap(), poly.last().unwrap());
    // Ground top is y = 92, so a 16 px piece rests with its centre at y = 84.
    assert!((b.position[1] - 84.).abs() < 0.5, "{b:?}");
    assert!((p.position[1] - 84.).abs() < 0.5, "{p:?}");
    assert!((p.position[0] - b.position[0]).abs() < 0.01);
    assert!(
        p.rotation.abs() < 0.01 && p.velocity[1].abs() < 0.5,
        "{p:?}"
    );
    // Same mass: the same push gives the same speed.
    let push = |shape| {
        let mut sim = DynamicsWorld::new(Settings {
            gravity: [0., 0.],
            ..Settings::default()
        })
        .unwrap();
        sim.spawn(&body("piece", BodyKind::Dynamic, shape), [0., 0.], 0.)
            .unwrap();
        sim.apply_impulse("piece", [64., 0.]).unwrap();
        sim.step();
        sim.state("piece").unwrap().velocity[0]
    };
    let (vb, vp) = (
        push(Shape::Box { half: [8., 8.] }),
        push(Shape::Polygon { points: square(8.) }),
    );
    assert!((vb - vp).abs() < vb.abs() * 1e-4, "box {vb}, polygon {vp}");
}

#[test]
fn a_tilted_triangle_settles_on_an_edge_and_winding_does_not_matter() {
    let ccw = drop_on_ground(Shape::Polygon { points: triangle() }, 0.35, 600);
    let mut reversed = triangle();
    reversed.reverse();
    let cw = drop_on_ground(Shape::Polygon { points: reversed }, 0.35, 600);
    assert_eq!(
        ccw, cw,
        "winding only changes the order handed to the solver"
    );
    let last = ccw.last().unwrap();
    assert!(last.velocity.iter().all(|v| v.abs() < 0.5), "{last:?}");
    // Resting on an edge: the rotation is a multiple of 120 degrees.
    let third = std::f32::consts::TAU / 3.;
    let off = (last.rotation / third - (last.rotation / third).round()).abs() * third;
    assert!(off < 0.02, "rotation {} is not on an edge", last.rotation);
    // The centroid of a 16 px triangle on its edge sits one third of its height up.
    let height = 16. * 3f32.sqrt() / 2.;
    assert!(
        (last.position[1] - (92. - height / 3.)).abs() < 0.5,
        "{last:?}"
    );
}

#[test]
fn a_polygon_pile_replays_to_the_same_digest_on_every_target() {
    let run = || {
        let mut sim = DynamicsWorld::new(Settings::default()).unwrap();
        sim.spawn(&ground(), [0., 120.], 0.).unwrap();
        let mut ids = Vec::new();
        for i in 0..24u32 {
            let shape = match i % 3 {
                0 => Shape::Polygon { points: triangle() },
                1 => Shape::Polygon {
                    points: vec![
                        [-6., -3.],
                        [0., -7.],
                        [6., -3.],
                        [6., 3.],
                        [0., 7.],
                        [-6., 3.],
                    ],
                },
                _ => Shape::Polygon { points: square(5.) },
            };
            let id = format!("piece-{i:02}");
            let x = -60. + f32::from(u16::try_from(i % 8).unwrap()) * 16.;
            let y = 80. - f32::from(u16::try_from(i / 8).unwrap()) * 18.;
            sim.spawn(&body(&id, BodyKind::Dynamic, shape), [x, y], 0.1 * i as f32)
                .unwrap();
            ids.push(id);
        }
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for _ in 0..900 {
            sim.step();
            for id in &ids {
                let s = sim.state(id).unwrap();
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
    assert_eq!(digest, PILE_DIGEST, "{digest:#x}");
}
/// Pinned from native x86_64; `wasm32-wasip1` must give the same.
const PILE_DIGEST: u64 = 0x4ecc84da11531a30;
