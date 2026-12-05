//! The (X, Y, H) pose contract: `center == (look_at.x, look_at.y − look_at.z)`.

mod common;

use common::{Driver, XorShift, view};
use engine_camera::{CameraRigConfig, CameraTarget, FollowConfig, FollowMode};
use glam::{Vec2, Vec3};

#[test]
fn pose_center_is_projection_of_look_at() {
    let mut rng = XorShift(0x3D3D_0008);
    for density in [1u32, 2, 4] {
        for mode in [FollowMode::Lock, FollowMode::Spring { omega: 11.0 }] {
            let cfg = CameraRigConfig {
                follow: FollowConfig {
                    mode,
                    offset: Vec2::new(0.0, -16.0),
                    ..FollowConfig::default()
                },
                ..CameraRigConfig::default()
            };
            let mut d = Driver::new(cfg, view(640, 360, 4, density));
            let mut p = Vec3::new(100.0, 200.0, 0.0);
            d.cut(Vec2::new(100.0, 200.0));
            for _ in 0..3000 {
                p += Vec3::new(
                    rng.range(-900, 900) as f32 / 256.0,
                    rng.range(-900, 900) as f32 / 256.0,
                    rng.range(-300, 300) as f32 / 256.0,
                );
                let t = CameraTarget {
                    position: p,
                    ..CameraTarget::default()
                };
                let pose = d.step(&[t]);
                assert_eq!(pose.center.x.to_bits(), pose.look_at.x.to_bits());
                // Exact (IEEE equality; only the sign of a zero could differ).
                assert_eq!(
                    pose.center.y,
                    pose.look_at.y - pose.look_at.z,
                    "D {density} {mode:?}: {pose:?}"
                );
                if pose.center.y != 0.0 {
                    assert_eq!(
                        pose.center.y.to_bits(),
                        (pose.look_at.y - pose.look_at.z).to_bits()
                    );
                }
                assert_eq!(pose.focus, p, "focus is the raw target");
                assert_eq!(pose.prefetch_point(), Vec2::new(p.x, p.y - p.z) + pose.lead);
            }
        }
    }
}
