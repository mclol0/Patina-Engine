//! Integer composite-scale zoom maths, stepping and reduced motion.

mod common;

use common::{Driver, view};
use engine_camera::{
    BoundsExtents, BoundsTransition, CameraCommand, CameraMotionPrefs, CameraRigConfig, Shot,
    ShotFocus, ShotId, ViewCrop, ViewInfo, ZoomConfig, ZoomMode, ZoomRequest, ZoomStop,
    allowed_zoom_scales, resolve_zoom, zoom_step_count,
};
use glam::{UVec2, Vec2, Vec3};

/// (logical, S, D, allowed S' at max 1.6, Ratio(1.25) → S', Ratio(1.5) → S').
type Row = (
    (u32, u32),
    u32,
    u32,
    &'static [u32],
    Option<u32>,
    Option<u32>,
);

const TABLE: [Row; 14] = [
    ((640, 360), 2, 1, &[3], Some(3), Some(3)),
    ((640, 360), 2, 2, &[], None, None),
    ((640, 400), 2, 1, &[3], Some(3), Some(3)),
    ((640, 400), 2, 2, &[], None, None),
    ((800, 400), 2, 1, &[3], Some(3), Some(3)),
    ((800, 400), 2, 2, &[], None, None),
    ((640, 360), 3, 1, &[4], Some(4), Some(4)),
    ((640, 360), 3, 2, &[4], Some(4), Some(4)),
    ((640, 360), 4, 1, &[5, 6], Some(5), Some(6)),
    ((640, 360), 4, 2, &[6], Some(6), Some(6)),
    ((640, 360), 6, 1, &[7, 8, 9], Some(7), Some(9)),
    ((640, 360), 6, 2, &[8], Some(8), Some(8)),
    // 13.5 ties between 13 and 14: the smaller wins.
    ((640, 360), 9, 1, &[10, 11, 12, 13, 14], Some(11), Some(13)),
    ((640, 360), 9, 2, &[10, 12, 14], Some(12), Some(14)),
];

#[test]
fn zoom_resolution_table() {
    for ((w, h), s, dd, allowed, r125, r15) in TABLE {
        let v = view(w, h, s, dd);
        let got: Vec<u32> = allowed_zoom_scales(s, dd, 1.6).collect();
        assert_eq!(got, allowed, "S {s} D {dd}");
        assert_eq!(zoom_step_count(&v, 1.6) as usize, allowed.len());
        for (ratio, want) in [(1.25f32, r125), (1.5, r15)] {
            let r = resolve_zoom(&v, 1.6, ZoomStop::Ratio(ratio));
            match want {
                Some(s2) => {
                    assert!(!r.skipped);
                    assert_eq!(r.scale, s2, "S {s} D {dd} ratio {ratio}");
                    assert_eq!(r.steps, s2 / dd - s / dd);
                }
                None => {
                    assert!(r.skipped, "S {s} D {dd} ratio {ratio}");
                    assert_eq!((r.steps, r.scale), (0, s));
                }
            }
        }
    }
    // The fractional small-window fallback never zooms.
    let frac = ViewInfo {
        fractional: true,
        texel_upscale: None,
        ..view(640, 360, 1, 1)
    };
    assert!(resolve_zoom(&frac, 1.6, ZoomStop::Ratio(1.5)).skipped);
    assert_eq!(zoom_step_count(&frac, 1.6), 0);
    // The zoomed logical sizes of the scope table.
    for ((w, h), s, dd, s2, logical) in [
        ((640, 360), 2, 1, 3, (427, 240)),
        ((640, 400), 2, 1, 3, (427, 267)),
        ((800, 400), 2, 1, 3, (534, 267)),
        ((640, 360), 3, 1, 4, (480, 270)),
        ((640, 360), 3, 2, 4, (480, 270)),
        ((640, 360), 4, 1, 5, (512, 288)),
        ((640, 360), 4, 1, 6, (427, 240)),
        ((640, 360), 6, 1, 7, (549, 309)),
        ((640, 360), 6, 1, 8, (480, 270)),
        ((640, 360), 6, 1, 9, (427, 240)),
        ((640, 360), 6, 2, 8, (480, 270)),
    ] {
        let z = view(w, h, s, dd).zoomed(s2 / dd - s / dd);
        assert_eq!(z.scale, s2);
        assert_eq!(
            z.logical_size,
            UVec2::new(logical.0, logical.1),
            "S {s} → {s2} D {dd}"
        );
        assert_eq!(z.texel_upscale, Some(s2 / dd));
        assert!(!z.fractional);
    }
    // The rig records each resolution.
    let cfg = CameraRigConfig {
        zoom: ZoomConfig {
            max_ratio: 1.6,
            ticks_per_step: 3,
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view(640, 360, 6, 1));
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Ratio(1.25),
        mode: ZoomMode::Cut,
    }));
    assert_eq!(d.step_at(Vec2::ZERO).zoom_steps, 1);
    let last = d.rig.stats().last_zoom.expect("recorded");
    assert_eq!((last.scale, last.steps, last.skipped), (7, 1, false));
    d.view = view(640, 360, 2, 2);
    d.cmd(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Ratio(1.5),
        mode: ZoomMode::Cut,
    }));
    assert_eq!(d.step_at(Vec2::ZERO).zoom_steps, 0);
    assert!(d.rig.stats().last_zoom.expect("recorded").skipped);
    assert_eq!(d.rig.stats().zooms_skipped, 1);
}

fn zoom_cfg() -> CameraRigConfig {
    CameraRigConfig {
        zoom: ZoomConfig {
            max_ratio: 1.6,
            ticks_per_step: 3,
        },
        ..CameraRigConfig::default()
    }
}

#[test]
fn zoom_stepped_walks_each_scale() {
    let mut d = Driver::new(zoom_cfg(), view(640, 360, 6, 1));
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Steps(3),
        mode: ZoomMode::Stepped { ticks_per_step: 3 },
    }));
    let walk: Vec<u32> = (0..12).map(|_| d.step_at(Vec2::ZERO).zoom_steps).collect();
    assert_eq!(walk, [1, 1, 1, 2, 2, 2, 3, 3, 3, 3, 3, 3]);
    d.cmd(CameraCommand::ZoomReset {
        mode: ZoomMode::Stepped { ticks_per_step: 3 },
    });
    let back: Vec<u32> = (0..10).map(|_| d.step_at(Vec2::ZERO).zoom_steps).collect();
    assert_eq!(back, [2, 2, 2, 1, 1, 1, 0, 0, 0, 0]);
    // D 2 at S 6 allows one step: a stepped zoom is a cut.
    let mut d = Driver::new(zoom_cfg(), view(640, 360, 6, 2));
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Steps(3),
        mode: ZoomMode::Stepped { ticks_per_step: 3 },
    }));
    let walk: Vec<u32> = (0..4).map(|_| d.step_at(Vec2::ZERO).zoom_steps).collect();
    assert_eq!(walk, [1, 1, 1, 1]);
}

#[test]
fn zoom_off_under_reduced_motion() {
    let mut d = Driver::new(zoom_cfg(), view(640, 360, 6, 1));
    d.cut(Vec2::ZERO);
    d.prefs = CameraMotionPrefs::REDUCED;
    d.cmd(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Steps(2),
        mode: ZoomMode::Cut,
    }));
    assert_eq!(d.step_at(Vec2::ZERO).zoom_steps, 0);
    d.prefs = CameraMotionPrefs::FULL;
    d.cmd(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Steps(2),
        mode: ZoomMode::Cut,
    }));
    assert_eq!(d.step_at(Vec2::ZERO).zoom_steps, 2);
    d.prefs = CameraMotionPrefs {
        zoom: false,
        ..CameraMotionPrefs::FULL
    };
    assert_eq!(d.step_at(Vec2::ZERO).zoom_steps, 0, "drops to 0 at once");
    d.prefs = CameraMotionPrefs::FULL;
    assert_eq!(d.step_at(Vec2::ZERO).zoom_steps, 0, "and stays reset");
}

#[test]
fn zoom_bounds_use_zoomed_extents() {
    let v = view(640, 360, 4, 1);
    let mut d = Driver::new(zoom_cfg(), v);
    let rect = (Vec2::ZERO, Vec2::new(2000.0, 1000.0));
    d.cmd(CameraCommand::SetBounds {
        rect: Some(rect),
        transition: BoundsTransition::Cut,
    });
    d.cut(Vec2::new(5000.0, 5000.0));
    for steps in [0u8, 1, 2] {
        d.cmd(CameraCommand::Zoom(ZoomRequest {
            stop: ZoomStop::Steps(steps),
            mode: ZoomMode::Cut,
        }));
        let pose = d.step_at(Vec2::new(5000.0, 5000.0));
        assert_eq!(pose.zoom_steps, u32::from(steps));
        let z = v.zoomed(u32::from(steps));
        let (h_lo, h_hi) = z.half_extents(BoundsExtents::Exact);
        let (lo, hi) = d.rig.snapshot().limits.expect("limits");
        assert_eq!((lo, hi), (rect.0 + h_lo, rect.1 - h_hi), "steps {steps}");
        assert_eq!(pose.center, rect.1 - h_hi, "pinned to the zoomed corner");
        // logical' = ceil(logical · S / S').
        let s2 = 4 + u32::from(steps);
        assert_eq!(
            z.logical_size,
            UVec2::new((640 * 4u32).div_ceil(s2), (360 * 4u32).div_ceil(s2))
        );
    }
}

// ---------------------------------------------------------------------- shot zoom ownership

fn zoom_shot(id: u32, priority: u8, steps: Option<u8>) -> Shot {
    Shot {
        id: ShotId(id),
        focus: ShotFocus::Point(Vec3::new(10.0 * id as f32, 0.0, 0.0)),
        zoom: steps.map(|n| ZoomRequest {
            stop: ZoomStop::Steps(n),
            mode: ZoomMode::Cut,
        }),
        priority,
        ..Shot::default()
    }
}

/// `(zoom_steps, shot)` after one step.
fn zstep(d: &mut Driver) -> (u32, Option<ShotId>) {
    let pose = d.step_at(Vec2::ZERO);
    (pose.zoom_steps, pose.shot)
}

/// Replacing a zoomed shot with an unzoomed copy lets its zoom go.
#[test]
fn shot_zoom_released_when_replaced() {
    let mut d = Driver::new(zoom_cfg(), view(640, 360, 6, 1));
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::PushShot(zoom_shot(1, 1, Some(1))));
    assert_eq!(zstep(&mut d), (1, Some(ShotId(1))));
    d.cmd(CameraCommand::PushShot(zoom_shot(1, 1, None)));
    assert_eq!(zstep(&mut d), (0, Some(ShotId(1))), "the copy has no zoom");
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    for _ in 0..10 {
        assert_eq!(zstep(&mut d), (0, None));
    }
    // A zoomed replacement takes the zoom over.
    d.cmd(CameraCommand::PushShot(zoom_shot(1, 1, Some(1))));
    assert_eq!(zstep(&mut d), (1, Some(ShotId(1))));
    d.cmd(CameraCommand::PushShot(zoom_shot(1, 1, Some(2))));
    assert_eq!(zstep(&mut d), (2, Some(ShotId(1))));
}

/// A covered zoomed shot lets its zoom go (the covering shot's zoom, or none, applies), its
/// release while covered changes nothing, and nothing outlives the stack.
#[test]
fn shot_zoom_released_when_covered_and_released() {
    let mut d = Driver::new(zoom_cfg(), view(640, 360, 6, 1));
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::PushShot(zoom_shot(1, 1, Some(1))));
    assert_eq!(zstep(&mut d), (1, Some(ShotId(1))));
    d.cmd(CameraCommand::PushShot(zoom_shot(2, 5, None)));
    assert_eq!(
        zstep(&mut d),
        (0, Some(ShotId(2))),
        "covered by an unzoomed shot"
    );
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    assert_eq!(zstep(&mut d), (0, Some(ShotId(2))));
    d.cmd(CameraCommand::ReleaseShot(ShotId(2)));
    for _ in 0..10 {
        assert_eq!(zstep(&mut d), (0, None));
    }
    assert_eq!(d.rig.snapshot().zoom_target, 0);
    // A covering shot with its own zoom applies it.
    d.cmd(CameraCommand::PushShot(zoom_shot(1, 1, Some(1))));
    d.cmd(CameraCommand::PushShot(zoom_shot(2, 5, Some(3))));
    assert_eq!(zstep(&mut d), (3, Some(ShotId(2))));
}

/// A shot revealed again (after its cover exits) or revealed for the first time (pushed under
/// the top, which then exits) applies its zoom.
#[test]
fn shot_zoom_applied_on_reveal() {
    let mut d = Driver::new(zoom_cfg(), view(640, 360, 6, 1));
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::PushShot(zoom_shot(1, 1, Some(2))));
    assert_eq!(zstep(&mut d), (2, Some(ShotId(1))));
    d.cmd(CameraCommand::PushShot(zoom_shot(2, 5, None)));
    assert_eq!(zstep(&mut d), (0, Some(ShotId(2))));
    d.cmd(CameraCommand::ReleaseShot(ShotId(2)));
    // The exit (a cut) reveals shot 1 during this step; its zoom applies from the next one.
    assert_eq!(zstep(&mut d).1, Some(ShotId(1)));
    assert_eq!(zstep(&mut d), (2, Some(ShotId(1))), "re-applied on reveal");
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    zstep(&mut d);
    assert_eq!(zstep(&mut d), (0, None));
    // First reveal of a shot pushed under the top.
    d.cmd(CameraCommand::PushShot(zoom_shot(3, 5, None)));
    d.cmd(CameraCommand::PushShot(zoom_shot(4, 1, Some(1))));
    assert_eq!(
        zstep(&mut d),
        (0, Some(ShotId(3))),
        "a pending shot does not zoom"
    );
    d.cmd(CameraCommand::ReleaseShot(ShotId(3)));
    assert_eq!(zstep(&mut d).1, Some(ShotId(4)));
    assert_eq!(zstep(&mut d), (1, Some(ShotId(4))));
}

/// A zoom the game sets with `Zoom` while no shot owns the zoom is left alone by shots
/// without a zoom.
#[test]
fn game_zoom_survives_unzoomed_shots() {
    let mut d = Driver::new(zoom_cfg(), view(640, 360, 6, 1));
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::Zoom(ZoomRequest {
        stop: ZoomStop::Steps(2),
        mode: ZoomMode::Cut,
    }));
    assert_eq!(zstep(&mut d), (2, None));
    d.cmd(CameraCommand::PushShot(zoom_shot(1, 1, None)));
    assert_eq!(zstep(&mut d), (2, Some(ShotId(1))));
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    assert_eq!(zstep(&mut d), (2, None));
}

// ------------------------------------------------------------------------ step count maths

fn counted_by_iteration(scale: u32, density: u32, max_ratio: f32) -> u32 {
    let mut it = allowed_zoom_scales(scale, density, max_ratio);
    let mut n = 0;
    while it.next().is_some() {
        n += 1;
    }
    n
}

/// The arithmetic step count equals the iterator's own count over small ranges, also part
/// way through an iteration (`size_hint`).
#[test]
fn zoom_step_count_matches_iteration() {
    let ratios = [
        0.5f32,
        1.0,
        1.25,
        1.5,
        1.6,
        2.0,
        2.5,
        3.0,
        4.75,
        8.0,
        9.0,
        f32::NAN,
        f32::INFINITY,
    ];
    for scale in 0..=48u32 {
        for density in 0..=9u32 {
            for r in ratios {
                let want = counted_by_iteration(scale, density, r);
                let v = ViewInfo {
                    scale,
                    scene_density: density,
                    ..ViewInfo::default()
                };
                let label = format!("S {scale} D {density} r {r}");
                assert_eq!(zoom_step_count(&v, r), want, "{label}");
                assert_eq!(
                    allowed_zoom_scales(scale, density, r).count() as u32,
                    want,
                    "{label}"
                );
                let mut it = allowed_zoom_scales(scale, density, r);
                for left in (0..=want).rev() {
                    assert_eq!(
                        it.size_hint(),
                        (left as usize, Some(left as usize)),
                        "{label}"
                    );
                    assert_eq!(it.next().is_some(), left > 0, "{label}");
                }
            }
        }
    }
}

/// A huge composite scale costs nothing per step (the count is arithmetic).
#[test]
fn zoom_step_count_is_arithmetic_for_huge_scales() {
    let scale = 200_000_000u32;
    let v = ViewInfo {
        scale,
        ..ViewInfo::default()
    };
    let limit = (scale as f32 * 1.5 + 1.0e-3).floor() as u32;
    assert_eq!(zoom_step_count(&v, 1.5), limit - scale);
    let v8 = ViewInfo {
        scale: 1 << 29,
        scene_density: 1,
        ..ViewInfo::default()
    };
    let limit8 = ((1u32 << 29) as f32 * 8.0 + 1.0e-3).floor() as u32;
    assert_eq!(zoom_step_count(&v8, 8.0), limit8 - (1 << 29));
    // A rig stepping with such a view (as a corrupt replay could) finishes at once.
    let mut d = Driver::new(CameraRigConfig::default(), v);
    d.cut(Vec2::ZERO);
    for _ in 0..100 {
        d.step_at(Vec2::ZERO);
    }
    assert_eq!(d.rig.stats().steps, 100);
}

/// `ViewInfo::crop` (`ViewCrop`, the renderer's `IntegerCrop` view): absent from the JSON when
/// `None` (recordings keep their bytes) and read back as `None` from streams written without
/// it, written and read back when set, sanitized, and it only changes `zoomed`. Per axis the
/// zoomed view frames `Lr = min(L2, ceil(P / S') + 1)` of the zoomed scene
/// `L2 = ceil(B · S / S')`, plus one when `(L2 − Lr) · D` is odd (the view takes the zoomed
/// scene's texel parity), also on an axis the crop view leaves whole; the crop view's own
/// logical size plays no part.
#[test]
fn view_info_crop() {
    let plain = view(640, 360, 2, 1);
    let json = serde_json::to_string(&plain).expect("json");
    // The bytes of a view without crop data, as every earlier recording wrote them.
    assert_eq!(
        json,
        r#"{"logical_size":[640,360],"scale":2,"scene_density":1,"camera_zoom":1,"texel_upscale":2,"fractional":false}"#
    );
    assert_eq!(
        serde_json::from_str::<ViewInfo>(&json).expect("back"),
        plain
    );
    // Surface 718 × 400 at S 2 of the full 640 × 360: the crop view frames
    // ceil(P / 2) + 1 = 360 × 201.
    let surface = ViewCrop {
        surface_size: UVec2::new(718, 400),
        full_logical_size: UVec2::new(640, 360),
    };
    let crop = ViewInfo {
        logical_size: UVec2::new(360, 201),
        crop: Some(surface),
        ..plain
    };
    let json = serde_json::to_string(&crop).expect("json");
    assert!(
        json.ends_with(
            r#""fractional":false,"crop":{"surface_size":[718,400],"full_logical_size":[640,360]}}"#
        ),
        "{json}"
    );
    assert_eq!(serde_json::from_str::<ViewInfo>(&json).expect("back"), crop);
    assert_eq!(
        crop.half_extents(BoundsExtents::Exact),
        ViewInfo { crop: None, ..crop }.half_extents(BoundsExtents::Exact)
    );
    // S' 3: the zoomed scene is ceil(640 · 2 / 3) × ceil(360 · 2 / 3) = 427 × 240, of which the
    // surface shows ceil(718 / 3) + 1 = 241 by ceil(400 / 3) + 1 = 135. 427 − 241 is even, but
    // 240 − 135 is odd at D 1, so y frames 136. Without crop data, ceil(L · 2 / 3) of the crop
    // view frames 240 × 134 and shows the outside.
    let z = crop.zoomed(1);
    assert_eq!((z.scale, z.logical_size), (3, UVec2::new(241, 136)));
    assert_eq!(z.crop, crop.crop);
    assert_eq!(
        ViewInfo {
            logical_size: UVec2::new(7, 9),
            ..crop
        }
        .zoomed(1),
        z
    );
    assert_eq!(
        ViewInfo { crop: None, ..crop }.zoomed(1).logical_size,
        UVec2::new(240, 134)
    );
    // An axis the surface does not crop: 300 × 360 at S 2 in 600 × 400 frames the whole zoomed
    // scene on x, min(ceil(600 / 3), ceil(600 / 3) + 1) = 200; y as above.
    let narrow = ViewInfo {
        logical_size: UVec2::new(300, 201),
        crop: Some(ViewCrop {
            surface_size: UVec2::new(600, 400),
            full_logical_size: UVec2::new(300, 360),
        }),
        ..plain
    };
    assert_eq!(narrow.zoomed(1).logical_size, UVec2::new(200, 136));
    // D 2 (S 4, S' 6), 640 × 360 in 1432 × 1400: x frames min(427, ceil(1432 / 6) + 1) = 240 and
    // y min(240, ceil(1400 / 6) + 1) = 235. 427 − 240 and 240 − 235 are odd, but the texel
    // counts differ by twice that, an even number: no step.
    let hd = ViewInfo {
        logical_size: UVec2::new(359, 351),
        scale: 4,
        scene_density: 2,
        texel_upscale: Some(2),
        crop: Some(ViewCrop {
            surface_size: UVec2::new(1432, 1400),
            full_logical_size: UVec2::new(640, 360),
        }),
        ..plain
    };
    let z = hd.zoomed(1);
    assert_eq!((z.scale, z.logical_size), (6, UVec2::new(240, 235)));
    // D 3 (S 3, S' 6), 640 × 360 in 1200 × 1000: x min(320, ceil(1200 / 6) + 1) = 201, and
    // 320 − 201 is odd at an odd D, so 202; y min(180, ceil(1000 / 6) + 1) = 168 (12, even).
    let d3 = ViewInfo {
        logical_size: UVec2::new(401, 335),
        scale: 3,
        scene_density: 3,
        texel_upscale: Some(1),
        crop: Some(ViewCrop {
            surface_size: UVec2::new(1200, 1000),
            full_logical_size: UVec2::new(640, 360),
        }),
        ..plain
    };
    let z = d3.zoomed(1);
    assert_eq!((z.scale, z.logical_size), (6, UVec2::new(202, 168)));
    // An axis the crop view leaves whole takes the step as well: 321 × 181 in 1596 × 896 at
    // S 5 (D 1) frames min(321, ceil(1596 / 5) + 1) = 321 by min(181, ceil(896 / 5) + 1) = 181,
    // the full layout. S' 6: x min(268, ceil(1596 / 6) + 1) = 267 of ceil(321 · 5 / 6) = 268, an
    // odd difference, so 268; y min(151, 151) = 151. S' 7: x min(230, 229) and y min(130, 129),
    // both one short, so 230 × 130.
    let whole = ViewInfo {
        logical_size: UVec2::new(321, 181),
        scale: 5,
        texel_upscale: Some(5),
        crop: Some(ViewCrop {
            surface_size: UVec2::new(1596, 896),
            full_logical_size: UVec2::new(321, 181),
        }),
        ..plain
    };
    assert_eq!(whole.zoomed(1).logical_size, UVec2::new(268, 151));
    assert_eq!(whole.zoomed(2).logical_size, UVec2::new(230, 130));
    assert_eq!(crop.zoomed(0), crop);
    let zero = ViewInfo {
        crop: Some(ViewCrop {
            surface_size: UVec2::new(0, 5),
            full_logical_size: UVec2::new(7, 0),
        }),
        ..crop
    };
    assert_eq!(
        zero.sanitized().crop,
        Some(ViewCrop {
            surface_size: UVec2::new(1, 5),
            full_logical_size: UVec2::new(7, 1),
        })
    );
    assert_eq!(plain.sanitized().crop, None);
}
