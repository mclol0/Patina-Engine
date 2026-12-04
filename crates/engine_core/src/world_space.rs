//! Lighting space: the shared, 3D-ready (X, Y, H) world-space contract (ADR-0008).
//!
//! Every system that needs a height (lights, shadows, particles, weather volumes, audio
//! emitters, camera targets and the future mesh path) speaks this one contract. The functions
//! here are pure, GPU-free maths, usable from server code.
//!
//! # Axes and units
//!
//! - **X** = world x (east, screen right).
//! - **Y** = ground depth (+Y toward the viewer, screen down).
//! - **H** = height above the ground, in world px.
//!
//! A [`glam::Vec3`] in lighting space holds `.x = X`, `.y = Y`, `.z = H`.
//!
//! **H is never `Transform.position.z`.** `Transform.z` keeps its depth-only meaning (the
//! renderer's `DEPTH_RANGE`).
//!
//! # The 2D world plane
//!
//! "Plane" below means the renderer's 2D world plane: `Transform` x/y, `Camera2d::position`
//! and the input of `SceneView::world_to_target`. It is in world px with +Y down, before the
//! camera and the zoom are applied. It is **not** physical surface pixels. (Design documents
//! call this plane "screen"; the function names here avoid that word.)
//!
//! # Camera contract
//!
//! - A point (X, Y, H) is drawn on the plane at (X, Y − H) ([`to_plane`]).
//! - A texel drawn at plane y `y_s` with height H has ground Y = `y_s + H` ([`ground_under`]).
//! - The depth key is Y + H; larger means nearer the viewer ([`depth_key`]).
//!
//! # Sprites and pivots
//!
//! A sprite's `Transform` (x, y) is its pivot on the plane. The pivot is at the feet only if the
//! game sets `Sprite.pivot` that way (the default pivot is the top-left of the frame).
//! `YSort::foot_offset_y` moves the ground contact away from `Transform.y`, and
//! `YSort::elevation` is a draw-order tier only, never H. An entity standing on raised ground
//! of height `base_h` (a ledge or a bridge deck) therefore has its lighting-space foot at
//! `from_plane((x, y + foot_offset_y), base_h)`, i.e. ground Y = `y + foot_offset_y + base_h`.
//!
//! # Light directions
//!
//! Directions are unit vectors **toward** the light.
//! - The azimuth is a compass bearing in degrees, clockwise from north, where north is screen
//!   up (−Y): 0 = north (−Y), 90 = east (+X), 180 = toward the viewer (+Y), 270 = west (−X).
//! - The elevation is in degrees above the ground plane; negative means below the horizon.
//! - A light at elevation `e` makes every unit of height cast a ground shadow offset by
//!   `d = −horiz(L) / tan(e)` ([`shadow_offset_per_height`]). For example, elevation 60° with
//!   shadows falling 14° below the screen horizontal gives d ≈ (0.56, 0.14); 48° below the
//!   horizontal at the same elevation gives d ≈ (0.39, 0.43).
//!
//! Trigonometry is evaluated in `f64` and returned as `f32`. It is not guaranteed to be
//! bit-identical across platforms, so keep it out of lockstep simulation state.

use glam::{DVec3, Vec2, Vec3};

/// Plane position (2D world plane, world px, +Y down; not surface pixels) where the
/// lighting-space point `p` is drawn: `(X, Y − H)`.
#[inline]
pub fn to_plane(p: Vec3) -> Vec2 {
    Vec2::new(p.x, p.y - p.z)
}

/// Lighting-space point drawn at plane position `plane` (2D world plane, world px; not surface
/// pixels) with height `h`: `(x, y + h, h)`. Inverse of [`to_plane`] for a known height.
#[inline]
pub fn from_plane(plane: Vec2, h: f32) -> Vec3 {
    Vec3::new(plane.x, plane.y + h, h)
}

/// Ground point `(X, Y)` under a texel drawn at plane position `plane` (2D world plane, world
/// px; not surface pixels) with height `h`: `(x, y + h)`.
#[inline]
pub fn ground_under(plane: Vec2, h: f32) -> Vec2 {
    Vec2::new(plane.x, plane.y + h)
}

/// Depth key `Y + H` of a lighting-space point (larger = nearer the viewer). Points on one
/// camera ray `(x, y_s + t, t)` share their plane position and differ only in this key.
#[inline]
pub fn depth_key(p: Vec3) -> f32 {
    p.y + p.z
}

/// Unit vector toward a light at compass `azimuth_deg` (clockwise from screen-up north) and
/// `elevation_deg` above the ground: `(sin a·cos e, −cos a·cos e, sin e)`.
///
/// Non-finite angles give a non-finite vector.
pub fn light_direction(azimuth_deg: f32, elevation_deg: f32) -> Vec3 {
    let (sa, ca) = f64::from(azimuth_deg).to_radians().sin_cos();
    let (se, ce) = f64::from(elevation_deg).to_radians().sin_cos();
    DVec3::new(sa * ce, -ca * ce, se).as_vec3()
}

/// Unit vector toward a light whose ground shadows fall `deg_below_horizontal` below the
/// screen's +X axis (measured clockwise on screen, i.e. turning toward +Y), at
/// `elevation_deg`: `(−cos θ·cos e, −sin θ·cos e, sin e)`.
///
/// Identical to `light_direction(270 + θ, e)`. For `θ` in (0, 90) the light sits up-left on
/// screen and shadows fall down-right.
pub fn from_shadow_screen_angle(deg_below_horizontal: f32, elevation_deg: f32) -> Vec3 {
    let (st, ct) = f64::from(deg_below_horizontal).to_radians().sin_cos();
    let (se, ce) = f64::from(elevation_deg).to_radians().sin_cos();
    DVec3::new(-ct * ce, -st * ce, se).as_vec3()
}

/// Compass azimuth in degrees, in `[0, 360)`, of a direction toward a light (the inverse of
/// [`light_direction`]; the vector need not be normalised).
///
/// Returns `0.0` when the azimuth is undefined: for a vertical light (horizontal part about
/// zero relative to its length), a zero vector, or a non-finite vector.
pub fn light_azimuth_deg(toward_light: Vec3) -> f32 {
    let l = toward_light.as_dvec3();
    if !l.is_finite() {
        return 0.0;
    }
    let horizontal = l.x.hypot(l.y);
    if horizontal <= f64::from(f32::EPSILON) * l.length() {
        return 0.0;
    }
    let deg = l.x.atan2(-l.y).to_degrees().rem_euclid(360.0) as f32;
    // A tiny negative angle wraps to 360 after rounding; fold it back to 0.
    if deg >= 360.0 { 0.0 } else { deg }
}

/// Elevation in degrees, in `[−90, 90]`, of a direction toward a light (the vector need not be
/// normalised). Returns `0.0` for a zero or non-finite vector.
pub fn light_elevation_deg(toward_light: Vec3) -> f32 {
    let l = toward_light.as_dvec3();
    let len = l.length();
    if !l.is_finite() || len == 0.0 {
        return 0.0;
    }
    (l.z / len).clamp(-1.0, 1.0).asin().to_degrees() as f32
}

/// Ground shadow offset per unit of height for a light in direction `toward_light`:
/// `d = −(L.x, L.y) / L.z`, which equals `−unit_horizontal(L) / tan(elevation)` for a unit `L`.
///
/// Returns `None` when the light is at or below the horizon (`L.z <= 0`) or `L` is not
/// finite. The length of `d` is `cot(elevation)`, so it grows without bound as the light
/// approaches the horizon; callers bound it with a minimum shadow elevation.
///
/// Example: `from_shadow_screen_angle(14.0, 60.0)` gives d ≈ (0.5602, 0.1397) and
/// `from_shadow_screen_angle(48.0, 60.0)` gives d ≈ (0.3863, 0.4291).
pub fn shadow_offset_per_height(toward_light: Vec3) -> Option<Vec2> {
    let l = toward_light.as_dvec3();
    if !l.is_finite() || l.z <= 0.0 {
        return None;
    }
    Some(Vec2::new((-l.x / l.z) as f32, (-l.y / l.z) as f32))
}

/// Ground point where the shadow of lighting-space point `p` lands, for a shadow offset per
/// unit height `offset_per_height` (see [`shadow_offset_per_height`]):
/// `(X + H·d.x, Y + H·d.y)`.
#[inline]
pub fn shadow_ground_point(p: Vec3, offset_per_height: Vec2) -> Vec2 {
    Vec2::new(
        p.x + p.z * offset_per_height.x,
        p.y + p.z * offset_per_height.y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    fn angle_diff_deg(a: f32, b: f32) -> f32 {
        let d = (a - b).rem_euclid(360.0);
        d.min(360.0 - d)
    }

    #[test]
    fn to_plane_draws_height_upward() {
        assert_eq!(to_plane(Vec3::new(10.0, 50.0, 20.0)), Vec2::new(10.0, 30.0));
        // Ground points are drawn where they are.
        assert_eq!(to_plane(Vec3::new(-3.0, 7.5, 0.0)), Vec2::new(-3.0, 7.5));
    }

    #[test]
    fn plane_world_ground_round_trip_exact() {
        let values = [
            -64.0f32, -7.5, -1.0, -0.5, 0.0, 0.5, 1.0, 3.0, 12.5, 100.0, 4096.0,
        ];
        for &x in &values {
            for &y in &values {
                for &h in &values {
                    let p = Vec3::new(x, y, h);
                    let plane = to_plane(p);
                    assert_eq!(from_plane(plane, h), p, "{p:?}");
                    assert_eq!(ground_under(plane, h), Vec2::new(x, y), "{p:?}");
                    let q = from_plane(Vec2::new(x, y), h);
                    assert_eq!(to_plane(q), Vec2::new(x, y), "{p:?}");
                }
            }
        }
    }

    #[test]
    fn plane_world_ground_round_trip_tolerance() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32 * 1000.0 - 500.0
        };
        for _ in 0..1000 {
            let p = Vec3::new(next(), next(), next() * 0.25);
            let plane = to_plane(p);
            let back = from_plane(plane, p.z);
            assert!((back - p).abs().max_element() < 1e-4, "{p:?} -> {back:?}");
            let ground = ground_under(plane, p.z);
            assert!((ground - p.truncate()).abs().max_element() < 1e-4, "{p:?}");
        }
    }

    #[test]
    fn depth_key_grows_toward_viewer_along_camera_ray() {
        let (sx, sy) = (12.0f32, -40.0f32);
        let mut last = f32::NEG_INFINITY;
        for t in [-8.0f32, 0.0, 1.0, 2.5, 16.0, 300.0] {
            let p = Vec3::new(sx, sy + t, t);
            // Every point of the ray is drawn at the same plane position ...
            assert_eq!(to_plane(p), Vec2::new(sx, sy));
            // ... and the higher it is, the nearer the viewer.
            let key = depth_key(p);
            assert!(key > last, "t = {t}");
            last = key;
        }
        assert_eq!(depth_key(Vec3::new(0.0, 10.0, 5.0)), 15.0);
    }

    #[test]
    fn light_direction_is_unit_length() {
        let mut az = 0.0f32;
        while az < 360.0 {
            let mut el = -80.0f32;
            while el <= 90.0 {
                let l = light_direction(az, el);
                assert!((l.length() - 1.0).abs() < 1e-6, "az {az} el {el}: {l:?}");
                el += 10.0;
            }
            az += 15.0;
        }
    }

    #[test]
    fn light_direction_compass_quadrants() {
        let tol = 1e-6;
        let north = light_direction(0.0, 0.0);
        assert!(
            (north - Vec3::new(0.0, -1.0, 0.0)).length() < tol,
            "{north:?}"
        );
        let east = light_direction(90.0, 0.0);
        assert!((east - Vec3::new(1.0, 0.0, 0.0)).length() < tol, "{east:?}");
        let south = light_direction(180.0, 0.0);
        assert!(
            (south - Vec3::new(0.0, 1.0, 0.0)).length() < tol,
            "{south:?}"
        );
        let west = light_direction(270.0, 0.0);
        assert!(
            (west - Vec3::new(-1.0, 0.0, 0.0)).length() < tol,
            "{west:?}"
        );
        let zenith = light_direction(123.0, 90.0);
        assert!((zenith - Vec3::Z).length() < tol, "{zenith:?}");
        for az in [0.0, 45.0, 200.0, 359.0] {
            assert_eq!(light_direction(az, 0.0).z, 0.0, "az {az}");
        }
        // Quadrant signs at a mid elevation.
        let ne = light_direction(45.0, 30.0);
        assert!(ne.x > 0.0 && ne.y < 0.0 && ne.z > 0.0);
        let se = light_direction(135.0, 30.0);
        assert!(se.x > 0.0 && se.y > 0.0);
        let sw = light_direction(225.0, 30.0);
        assert!(sw.x < 0.0 && sw.y > 0.0);
        let nw = light_direction(315.0, 30.0);
        assert!(nw.x < 0.0 && nw.y < 0.0);
        // Below the horizon.
        assert!(light_direction(10.0, -20.0).z < 0.0);
    }

    #[test]
    fn light_azimuth_elevation_invert_light_direction() {
        let mut az = 0.0f32;
        while az < 360.0 {
            let mut el = -80.0f32;
            while el <= 80.0 {
                let l = light_direction(az, el);
                let back_az = light_azimuth_deg(l);
                assert!((0.0..360.0).contains(&back_az), "{back_az}");
                assert!(
                    angle_diff_deg(back_az, az) < 1e-3,
                    "az {az} el {el}: {back_az}"
                );
                assert!(close(light_elevation_deg(l), el, 1e-3), "az {az} el {el}");
                // Scale does not matter.
                assert!(angle_diff_deg(light_azimuth_deg(l * 7.0), az) < 1e-3);
                assert!(close(light_elevation_deg(l * 0.25), el, 1e-3));
                el += 10.0;
            }
            az += 15.0;
        }
    }

    #[test]
    fn light_azimuth_elevation_edge_cases() {
        // Vertical lights have no azimuth: documented as 0.
        assert_eq!(light_azimuth_deg(Vec3::Z), 0.0);
        assert_eq!(light_azimuth_deg(-Vec3::Z), 0.0);
        assert_eq!(light_azimuth_deg(light_direction(250.0, 90.0)), 0.0);
        assert!(close(light_elevation_deg(Vec3::Z), 90.0, 1e-6));
        assert!(close(light_elevation_deg(-Vec3::Z), -90.0, 1e-6));
        // Zero and non-finite vectors.
        assert_eq!(light_azimuth_deg(Vec3::ZERO), 0.0);
        assert_eq!(light_elevation_deg(Vec3::ZERO), 0.0);
        assert_eq!(light_azimuth_deg(Vec3::new(f32::NAN, 1.0, 0.0)), 0.0);
        assert_eq!(light_elevation_deg(Vec3::new(0.0, f32::INFINITY, 1.0)), 0.0);
        // A direction a hair west of north stays inside [0, 360).
        let almost_north = Vec3::new(-1.0e-7, -1.0, 0.0);
        let az = light_azimuth_deg(almost_north);
        assert!((0.0..360.0).contains(&az), "{az}");
    }

    #[test]
    fn from_shadow_screen_angle_equals_azimuth_270_plus_angle() {
        for theta in [-30.0f32, 0.0, 5.0, 14.0, 30.0, 48.0, 50.0, 89.0, 120.0] {
            for el in [10.0f32, 25.0, 50.0, 60.0, 85.0] {
                let a = from_shadow_screen_angle(theta, el);
                let b = light_direction(270.0 + theta, el);
                assert!(
                    (a - b).length() < 1e-6,
                    "theta {theta} el {el}: {a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn shadow_offset_elev60_shadow14_below_horizontal() {
        let d = shadow_offset_per_height(from_shadow_screen_angle(14.0, 60.0)).unwrap();
        assert!(
            close(d.x, 0.5602, 1e-4) && close(d.y, 0.1397, 1e-4),
            "{d:?}"
        );
        assert!(
            (d - Vec2::new(0.56, 0.14)).abs().max_element() < 0.005,
            "{d:?}"
        );
    }

    #[test]
    fn shadow_offset_elev60_shadow48_below_horizontal() {
        let d = shadow_offset_per_height(from_shadow_screen_angle(48.0, 60.0)).unwrap();
        assert!(
            close(d.x, 0.3863, 1e-4) && close(d.y, 0.4291, 1e-4),
            "{d:?}"
        );
        assert!(
            (d - Vec2::new(0.39, 0.43)).abs().max_element() < 0.005,
            "{d:?}"
        );
    }

    #[test]
    fn shadow_offset_length_is_cot_elevation() {
        for el in [25.0f32, 45.0, 60.0, 80.0] {
            for az in [0.0f32, 100.0, 290.0] {
                let d = shadow_offset_per_height(light_direction(az, el)).unwrap();
                let cot = 1.0 / f64::from(el).to_radians().tan();
                assert!(
                    (f64::from(d.length()) - cot).abs() < 1e-5,
                    "el {el} az {az}: {d:?}"
                );
                // The shadow points away from the light.
                let l = light_direction(az, el);
                assert!(d.dot(l.truncate()) < 0.0);
            }
        }
    }

    #[test]
    fn shadow_offset_none_at_or_below_horizon() {
        assert_eq!(shadow_offset_per_height(light_direction(90.0, 0.0)), None);
        assert_eq!(shadow_offset_per_height(light_direction(90.0, -10.0)), None);
        assert_eq!(
            shadow_offset_per_height(light_direction(f32::NAN, 40.0)),
            None
        );
        assert_eq!(
            shadow_offset_per_height(Vec3::new(0.0, 0.0, f32::NAN)),
            None
        );
        // Straight overhead: no offset at all.
        let d = shadow_offset_per_height(Vec3::Z).unwrap();
        assert_eq!(d, Vec2::ZERO);
    }

    #[test]
    fn upper_left_key_light_casts_down_right() {
        for theta in [1.0f32, 14.0, 30.0, 48.0, 60.0, 89.0] {
            let l = from_shadow_screen_angle(theta, 55.0);
            assert!(l.x < 0.0 && l.y < 0.0, "theta {theta}: {l:?}");
            let d = shadow_offset_per_height(l).unwrap();
            assert!(d.x > 0.0 && d.y > 0.0, "theta {theta}: {d:?}");
            // The on-screen shadow angle below the horizontal is theta.
            let angle = f64::from(d.y).atan2(f64::from(d.x)).to_degrees();
            assert!(
                (angle - f64::from(theta)).abs() < 1e-3,
                "theta {theta}: {angle}"
            );
        }
    }

    #[test]
    fn shadow_ground_point_lies_on_light_ray() {
        let points = [
            Vec3::new(0.0, 0.0, 10.0),
            Vec3::new(-25.0, 140.0, 64.0),
            Vec3::new(300.5, -12.25, 1.0),
            Vec3::new(5.0, 5.0, 0.0),
        ];
        for l in [
            light_direction(135.0, 30.0),
            from_shadow_screen_angle(14.0, 60.0),
            light_direction(10.0, 75.0),
        ] {
            let d = shadow_offset_per_height(l).unwrap();
            for p in points {
                let g = shadow_ground_point(p, d);
                // Walk from p away from the light until H = 0.
                let hit = p - l * (p.z / l.z);
                assert!(hit.z.abs() < 1e-4, "{hit:?}");
                assert!(
                    (hit.truncate() - g).length() < 1e-3,
                    "{p:?}: {g:?} vs {hit:?}"
                );
            }
            // Ground points cast onto themselves.
            assert_eq!(
                shadow_ground_point(Vec3::new(4.0, 9.0, 0.0), d),
                Vec2::new(4.0, 9.0)
            );
        }
    }
}
