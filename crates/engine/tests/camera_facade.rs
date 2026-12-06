//! Facade smoke test: the camera rig (ADR-0009) is reachable through `engine::camera`, its ECS
//! adapter through `engine::render`, and the reduced-motion query through the prelude.
#![cfg(feature = "render")]

use engine::camera::{
    CameraCommand, CameraMotionPrefs, CameraRig, CameraRigConfig, CameraTarget, RigInput,
    StampedCommand, ViewInfo,
};
use engine::glam::Vec2;
use engine::render::{
    CameraCommandQueue, CameraFollow, CameraRigComponent, CameraRigPlugin, CameraZoom,
    ViewportLayout, camera_view_info,
};

#[test]
fn camera_types_are_reachable_through_the_facade() {
    let t0 = std::time::Instant::now();
    let first = engine::prelude::prefers_reduced_motion();
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(500),
        "prefers_reduced_motion took {:?}",
        t0.elapsed()
    );
    assert_eq!(engine::platform::prefers_reduced_motion(), first);

    let mut rig = CameraRig::new(CameraRigConfig::hard_lock());
    rig.command(StampedCommand::now(CameraCommand::Cut {
        focus: Vec2::new(10.4, 20.6).extend(0.0),
    }));
    let layout =
        ViewportLayout::compute(&engine::core::ViewportConfig::default(), (1280, 720).into());
    let view: ViewInfo = camera_view_info(&layout, 1);
    let pose = rig.step(&RigInput {
        tick: 1,
        targets: &[CameraTarget::at_plane(Vec2::new(10.4, 20.6))],
        view,
        prefs: CameraMotionPrefs::FULL,
    });
    assert_eq!(pose.center, Vec2::new(10.0, 21.0));

    let mut queue = CameraCommandQueue::default();
    queue.push(CameraCommand::Cut {
        focus: Vec2::ZERO.extend(0.0),
    });
    assert_eq!(queue.0.len(), 1);
    let _ = (
        CameraRigPlugin,
        CameraFollow::default(),
        CameraZoom::default(),
        CameraRigComponent::new(CameraRigConfig::interpolated_lock()),
    );
}
