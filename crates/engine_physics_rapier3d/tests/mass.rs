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
    let h = hull(&points).unwrap();
    assert_eq!(h.points.len(), 8, "{h:?}");
    assert_eq!(h.triangles.len(), 12, "{h:?}");
    let as_hull = mass_props(
        &[Part3 {
            shape: Shape3::Hull { points },
            offset: [0.0; 3],
            mass_kg: 6.0,
        }],
        &[Some(h)],
    );
    let as_box = mass_props(
        &[Part3 {
            shape: Shape3::Box {
                half: [0.5, 0.5, 0.5],
            },
            offset: [0.0; 3],
            mass_kg: 6.0,
        }],
        &[None],
    );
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
    let h = hull(&points).unwrap();
    assert_eq!((h.points.len(), h.triangles.len()), (6, 8));
    let props = mass_props(
        &[Part3 {
            shape: Shape3::Hull { points },
            offset: [1.0, 0.0, 0.0],
            mass_kg: 45.0,
        }],
        &[Some(h)],
    );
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
    let props = mass_props(&[b([-1.0, 0.0, 0.0]), b([1.0, 0.0, 0.0])], &[None, None]);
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
fn flat_and_too_small_point_sets_have_no_hull() {
    assert!(
        hull(&[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0]
        ])
        .is_none()
    );
    assert!(hull(&[[0.0; 3]; 5]).is_none());
    assert!(hull(&[]).is_none());
}
