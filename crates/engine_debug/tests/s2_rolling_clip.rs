#![cfg(not(target_arch = "wasm32"))]
use engine_core::{App, AppConfig, DebugPause, ViewportConfig};
use engine_debug::{
    DebugPinsConfig, DebugPinsController, DebugPinsPlugin, MemoryClipboard,
    debug_pins::rolling::{RollingCaptureConfig, capture_error},
};
use engine_render::{RenderPlugin, RenderSettings, Renderer};
use glam::UVec2;
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
#[test]
#[ignore = "requires cargo build -p patina-debug-capture, FFmpeg, and a Vulkan or GL adapter"]
fn gpu_readback_f9_freeze_video_artifact_and_zip() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let helper = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!(
            "patina-debug-capture{}",
            std::env::consts::EXE_SUFFIX
        ));
    assert!(helper.is_file());
    let clock = Duration::from_millis(33);
    let size = UVec2::new(48, 32);
    let mut app = App::new(AppConfig {
        viewport: ViewportConfig {
            internal_size: size,
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(RenderPlugin {
        settings: RenderSettings {
            present_to_window: false,
            ..Default::default()
        },
    });
    app.insert_resource(RollingCaptureConfig { helper });
    app.add_plugin(DebugPinsPlugin::new(DebugPinsConfig {
        data_root_override: Some(root.join("debug-s2-test")),
        session_id: format!("gpu-{}", std::process::id()),
        fallback_surface_size: size * 2,
        clipboard: Arc::new(MemoryClipboard::new()),
        ..Default::default()
    }));
    for _ in 0..6 {
        app.tick_frame_with_dt(clock);
        std::thread::sleep(clock);
    }
    assert!(app.render_resources.contains::<Renderer>());
    app.resources.get_mut::<DebugPause>().unwrap().pause(None);
    app.tick_frame_with_dt(clock);
    let ctrl = app.resources.get::<DebugPinsController>().unwrap().clone();
    ctrl.request_save();
    let t = Instant::now();
    let pin = loop {
        app.tick_frame_with_dt(clock);
        if let Some(error) = capture_error(&app.resources) {
            panic!("{error}");
        }
        if let Some(pin) = ctrl.saved_receipts().first() {
            break pin.clone();
        }
        assert!(t.elapsed() < Duration::from_secs(15));
        std::thread::sleep(clock);
    };
    let artifact = pin
        .comment
        .artifacts
        .iter()
        .find(|a| a.filename == "clip_30s.mp4")
        .unwrap();
    let file = pin.comment_dir.join(&artifact.filename);
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(artifact.sha256, engine_debug::sha256_hex(&bytes));
    let out = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,codec_name",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "h264,96,64");
    let zip = ctrl.export_pin_zip(&pin.comment_id).unwrap();
    assert!(zip.included_files.contains(&artifact.filename));
    drop(app);
    let _ = std::fs::remove_dir_all(pin.session_dir);
}
