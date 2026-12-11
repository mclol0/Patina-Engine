//! A headless Studio capture larger than the GPU allows ends with an error, not a wgpu panic.
#![cfg(not(target_family = "wasm"))]

use engine_editor::runner::{StudioLaunchOptions, run_patina_studio};

#[test]
fn a_capture_over_the_gpu_texture_limit_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let result = run_patina_studio(StudioLaunchOptions {
        headless: true,
        window_logical_size: Some((40_000.0, 600.0)),
        ui_zoom_factor: Some(1.0),
        screenshot_path: Some(dir.path().join("shot.png")),
        ..Default::default()
    });
    match result {
        Err(e) if e.starts_with("No headless wgpu adapter") => eprintln!("skipped: {e}"),
        Err(e) => assert!(e.contains("texture limit"), "{e}"),
        Ok(()) => panic!("a 40000 px capture must be refused, not clamped silently"),
    }
    assert!(!dir.path().join("shot.png").exists());
}
