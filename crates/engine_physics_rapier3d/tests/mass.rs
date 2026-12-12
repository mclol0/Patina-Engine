//! Our deterministic hulls and mass properties against closed forms.
use engine_physics_rapier3d::mass::{hull, mass_props};
use engine_physics_rapier3d::{Part3, Shape3};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0e-5 * (1.0 + b.abs())
}

fn cube_points() -> Vec<[f32; 3]> {
    let mut p = Vec::new();
    for x in [-0.5, 0.5] {
        for y in [-0.5, 0.5] {
            for z in [-0.5, 0.5] {
                p.push([x, y, z]);
            }
        }
    }
    p
}

#[test]
fn a_cube_hull_drops_inner_and_face_points_and_weighs_like_a_box() {
    let mut points = cube_points();
    // An inside point, a face centre and an edge midpoint are not hull vertices.
    points.insert(3, [0.0, 0.1, 0.0]);
    points.push([0.5, 0.0, 0.0]);
    points.push([0.5, 0.5, 0.0]);
    let h = hull(&points, "points").unwrap();
    assert_eq!(h.points.len(), 8, "{h:?}");
    assert_eq!(h.triangles.len(), 12, "{h:?}");
    let as_hull = mass_props(
        &[Part3 {
            shape: Shape3::Hull { points },
            offset: [0.0; 3],
            mass_kg: 6.0,
        }],
        &[Some(h)],
    )
    .unwrap();
    let as_box = mass_props(
        &[Part3 {
            shape: Shape3::Box {
                half: [0.5, 0.5, 0.5],
            },
            offset: [0.0; 3],
            mass_kg: 6.0,
        }],
        &[None],
    )
    .unwrap();
    // A 1 m cube of 6 kg: I = m s² / 6 = 1 about every axis.
    for props in [as_hull, as_box] {
        assert!(props.com.iter().all(|c| c.abs() < 1.0e-6), "{props:?}");
        assert!(props.principal.iter().all(|i| close(*i, 1.0)), "{props:?}");
    }
}

#[test]
fn a_wedge_has_its_centre_at_the_triangle_centroid() {
    let points = vec![
        [-0.3, -0.2, -0.25],
        [0.3, -0.2, -0.25],
        [-0.3, 0.25, -0.25],
        [-0.3, -0.2, 0.25],
        [0.3, -0.2, 0.25],
        [-0.3, 0.25, 0.25],
    ];
    let h = hull(&points, "points").unwrap();
    assert_eq!((h.points.len(), h.triangles.len()), (6, 8));
    let props = mass_props(
        &[Part3 {
            shape: Shape3::Hull { points },
            offset: [1.0, 0.0, 0.0],
            mass_kg: 45.0,
        }],
        &[Some(h)],
    )
    .unwrap();
    assert!(
        close(props.com[0], 0.9) && close(props.com[1], -0.05),
        "{props:?}"
    );
    assert!(props.com[2].abs() < 1.0e-6, "{props:?}");
    // Along z the prism is a slab of thickness 0.5 over the triangle: principal moments are
    // positive, and the frame is a unit quaternion.
    assert!(props.principal.iter().all(|i| *i > 0.0), "{props:?}");
    let n: f32 = props.frame.iter().map(|x| x * x).sum();
    assert!(close(n, 1.0));
}

#[test]
fn two_boxes_combine_by_the_parallel_axis_rule() {
    let b = |offset: [f32; 3]| Part3 {
        shape: Shape3::Box {
            half: [0.5, 0.5, 0.5],
        },
        offset,
        mass_kg: 6.0,
    };
    let props = mass_props(&[b([-1.0, 0.0, 0.0]), b([1.0, 0.0, 0.0])], &[None, None]).unwrap();
    assert!(props.com.iter().all(|c| c.abs() < 1.0e-6), "{props:?}");
    // About x: 2 × 1. About y and z: 2 × (1 + 6 × 1²) = 14.
    let mut p = props.principal;
    p.sort_by(f32::total_cmp);
    assert!(
        close(p[0], 2.0) && close(p[1], 14.0) && close(p[2], 14.0),
        "{props:?}"
    );
}

#[test]
fn out_of_limit_hulls_and_parts_are_refused_never_truncated() {
    let code = |r: Result<_, engine_physics_rapier3d::Refusal>| r.map(|_: ()| ()).unwrap_err().code;
    let h = |p: &[[f32; 3]]| code(hull(p, "points").map(|_| ()));
    assert_eq!(
        h(&[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0]
        ]),
        "physics3d.flat_hull"
    );
    assert_eq!(h(&[[0.0; 3]; 5]), "physics3d.flat_hull");
    assert_eq!(h(&[]), "physics3d.bad_shape");
    assert_eq!(h(&[[0.0, 0.0, f32::NAN]; 4]), "physics3d.bad_shape");
    // 65 points is one over the cap: refused, not cut down to 64.
    let mut many = cube_points();
    while many.len() < 65 {
        many.push([0.0, 0.0, 0.0]);
    }
    let refusal = hull(&many, "points").unwrap_err();
    assert_eq!(
        (refusal.code, refusal.got.as_str()),
        ("physics3d.bad_shape", "65 points")
    );
    let cube = || Part3 {
        shape: Shape3::Box { half: [0.5; 3] },
        offset: [0.0; 3],
        mass_kg: 1.0,
    };
    let m = |parts: &[Part3], hulls: &[Option<engine_physics_rapier3d::mass::Hull>]| {
        code(mass_props(parts, hulls).map(|_| ()))
    };
    assert_eq!(m(&[], &[]), "physics3d.bad_parts");
    assert_eq!(m(&[cube()], &[]), "physics3d.bad_parts");
    assert_eq!(m(&vec![cube(); 65], &vec![None; 65]), "physics3d.bad_parts");
    let mut light = cube();
    light.mass_kg = -1.0;
    assert_eq!(m(&[light], &[None]), "physics3d.bad_part");
    let mut far = cube();
    far.offset = [1.0e9, 0.0, 0.0];
    assert_eq!(m(&[far], &[None]), "physics3d.bad_part");
    let wrong = hull(&cube_points(), "points").unwrap();
    assert_eq!(m(&[cube()], &[Some(wrong)]), "physics3d.bad_parts");
    let hull_part = Part3 {
        shape: Shape3::Hull {
            points: cube_points(),
        },
        offset: [0.0; 3],
        mass_kg: 1.0,
    };
    assert_eq!(m(&[hull_part], &[None]), "physics3d.bad_parts");
}
