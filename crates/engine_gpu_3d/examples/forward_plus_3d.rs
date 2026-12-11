//! Dual-target native + browser Wasm proof for `engine_gpu_3d` (Clustered Forward+ PBR + Cel).
//!
//! - Native (`cargo run -p engine_gpu_3d --example forward_plus_3d -- [out.png]`):
//!   renders `320x180` split-style showcase (left: Clean GGX PBR, right: Cel-Banded, shared
//!   directional 2x2 PCF shadow map + 4 clustered dynamic point lights + procedural sky),
//!   verifies camera-relative `f64` shift parity, prints stats + timings, and optionally saves PNG.
//! - Browser Wasm (`wasm32-unknown-unknown`):
//!   presents onto `#engine-canvas` (`320x180`) using WebGPU primary or WebGL2 fallback and
//!   publishes `data-patina-gpu-ready`, `data-patina-3d-stats`, and `data-patina-gpu-report`
//!   for automated verification by `crates/engine_gpu/scripts/verify_browser.py --scene forward_plus_3d`.

use engine_gpu_3d::{
    Camera3d, DirectionalLight3d, DrawItem3d, Material3d, MeshHandle3d, PointLight3d, Renderer3d,
    Scene3d, TonemapMode, generate_box, generate_ground_plane, generate_uv_sphere,
};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 180;

fn upload_showcase_meshes(
    renderer: &mut Renderer3d,
    gpu: &mut engine_gpu::GpuDevice,
) -> Result<(MeshHandle3d, MeshHandle3d, MeshHandle3d, MeshHandle3d), engine_gpu::GpuError> {
    let floor = renderer.upload_mesh(gpu, "floor", &generate_ground_plane(8.5, 8.5))?;
    let pedestal = renderer.upload_mesh(gpu, "pedestal", &generate_box([1.05, 0.15, 1.05]))?;
    let hero = renderer.upload_mesh(gpu, "hero_sphere", &generate_uv_sphere(0.88, 32, 20))?;
    let accent = renderer.upload_mesh(gpu, "accent_sphere", &generate_uv_sphere(0.42, 24, 16))?;
    Ok((floor, pedestal, hero, accent))
}

fn build_showcase_scene(
    floor: MeshHandle3d,
    pedestal: MeshHandle3d,
    hero: MeshHandle3d,
    accent: MeshHandle3d,
) -> Scene3d {
    let mut floor_mat = Material3d::pbr([0.36, 0.39, 0.44], 0.05, 0.72);
    floor_mat.checker_scale = 12.0;

    Scene3d {
        camera: Camera3d {
            position_world: [0.0, 2.05, 6.2],
            target_world: [0.0, 0.92, 0.0],
            up: [0.0, 1.0, 0.0],
            fov_y_radians: 42.0_f32.to_radians(),
            near: 0.2,
            far: 80.0,
        },
        sun: DirectionalLight3d {
            direction_to_light: [0.55, 0.92, 0.36],
            color: [1.0, 0.96, 0.88],
            intensity: 2.5,
            shadow_extent: 6.0,
            shadow_distance: 12.0,
            shadow_focus_world: [0.0, 0.6, 0.0],
        },
        sky_horizon: [0.46, 0.68, 0.95],
        sky_zenith: [0.08, 0.22, 0.60],
        ground_ambient: [0.12, 0.13, 0.17],
        exposure: 1.05,
        tonemap_mode: TonemapMode::AcesFitted,
        point_lights: vec![
            PointLight3d {
                position_world: [-2.7, 1.35, 1.4],
                color: [1.0, 0.56, 0.22],
                intensity: 5.5,
                radius: 3.4,
            },
            PointLight3d {
                position_world: [2.7, 1.35, 1.4],
                color: [0.24, 0.82, 1.0],
                intensity: 5.5,
                radius: 3.4,
            },
            PointLight3d {
                position_world: [-0.8, 0.65, 2.0],
                color: [0.98, 0.25, 0.68],
                intensity: 3.6,
                radius: 2.6,
            },
            PointLight3d {
                position_world: [0.9, 0.65, 2.0],
                color: [0.30, 0.98, 0.52],
                intensity: 3.6,
                radius: 2.6,
            },
        ],
        items: vec![
            DrawItem3d {
                mesh: floor,
                position_world: [0.0, 0.0, 0.0],
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: floor_mat,
                casts_shadow: false,
            },
            DrawItem3d {
                mesh: pedestal,
                position_world: [-1.85, 0.15, 0.0],
                rotation_y_radians: 0.15,
                scale: [1.0, 1.0, 1.0],
                material: Material3d::pbr([0.28, 0.30, 0.36], 0.65, 0.32),
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: pedestal,
                position_world: [1.85, 0.15, 0.0],
                rotation_y_radians: -0.15,
                scale: [1.0, 1.0, 1.0],
                material: Material3d::cel([0.32, 0.36, 0.48], [0.65, 0.85, 1.0], 0.25),
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: hero,
                position_world: [-1.85, 1.18, 0.0],
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: Material3d::pbr([0.84, 0.28, 0.22], 0.18, 0.22),
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: hero,
                position_world: [1.85, 1.18, 0.0],
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: Material3d::cel([0.22, 0.64, 0.92], [0.85, 0.95, 1.0], 0.55),
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: accent,
                position_world: [-0.68, 0.42, 1.15],
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: Material3d::pbr([0.96, 0.76, 0.26], 0.92, 0.18),
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: accent,
                position_world: [0.68, 0.42, 1.15],
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: Material3d::cel([0.24, 0.84, 0.48], [0.95, 1.0, 0.75], 0.50),
                casts_shadow: true,
            },
        ],
    }
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    env_logger::init();
    let mut gpu =
        engine_gpu::GpuDevice::new_headless_blocking(&engine_gpu::NegotiationPolicy::default())
            .expect("headless GpuDevice init failed");
    println!("{}", gpu.diagnostic_report());

    let mut renderer = Renderer3d::new(
        &mut gpu,
        engine_gpu_3d::Renderer3dConfig {
            width: WIDTH,
            height: HEIGHT,
            shadow_map_size: 512,
            enable_shadows: true,
            force_cpu_clusters: false,
            present_format: None,
        },
    )
    .expect("Renderer3d::new failed");

    let (floor, pedestal, hero, accent) =
        upload_showcase_meshes(&mut renderer, &mut gpu).expect("mesh upload failed");
    let scene = build_showcase_scene(floor, pedestal, hero, accent);

    let (stats, timings) = renderer
        .render_frame(&mut gpu, &scene, None)
        .expect("render_frame failed");
    println!(
        "3D frame stats: {}",
        serde_json::to_string_pretty(&stats).unwrap()
    );
    if let Some(t) = timings {
        println!("3D frame timings: {t:?}");
    }

    let rgba = gpu
        .readback_rgba8(renderer.ldr_output_texture())
        .expect("readback failed");

    if let Some(out_path) = std::env::args().nth(1) {
        let file = std::fs::File::create(&out_path).expect("failed to create output PNG");
        let w = std::io::BufWriter::new(file);
        let mut enc = png::Encoder::new(w, WIDTH, HEIGHT);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("PNG header write failed");
        writer
            .write_image_data(&rgba)
            .expect("PNG data write failed");
        println!("Saved {out_path} ({WIDTH}x{HEIGHT})");
    }

    renderer.destroy(&mut gpu).expect("renderer destroy failed");
}

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
fn main() {}

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod wasm_entry {
    use engine_gpu::{GpuDevice, NegotiationPolicy, SurfaceConfig};
    use engine_gpu_3d::{Renderer3d, Renderer3dConfig};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;

    use super::{HEIGHT, WIDTH, build_showcase_scene, upload_showcase_meshes};

    #[wasm_bindgen(start)]
    pub fn start() {
        console_error_panic_hook::set_once();
        let _ = console_log::init_with_level(log::Level::Info);
        wasm_bindgen_futures::spawn_local(async {
            if let Err(err) = run_browser_proof().await {
                log::error!("forward_plus_3d browser error: {err}");
                if let Some(canvas) = find_canvas() {
                    let _ = canvas.set_attribute("data-patina-gpu-error", &err);
                }
            }
        });
    }

    fn find_canvas() -> Option<web_sys::HtmlCanvasElement> {
        let doc = web_sys::window()?.document()?;
        doc.get_element_by_id("engine-canvas")?
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .ok()
    }

    async fn run_browser_proof() -> Result<(), String> {
        let canvas = find_canvas().ok_or_else(|| "missing #engine-canvas".to_owned())?;
        let surface_cfg = SurfaceConfig {
            width: WIDTH,
            height: HEIGHT,
            vsync: true,
            prefer_srgb: false,
        };
        let (mut gpu, mut surface) =
            GpuDevice::new_for_canvas(canvas.clone(), &surface_cfg, &NegotiationPolicy::default())
                .await
                .map_err(|e| e.to_string())?;

        let mut renderer = Renderer3d::new(
            &mut gpu,
            Renderer3dConfig {
                width: WIDTH,
                height: HEIGHT,
                shadow_map_size: 512,
                enable_shadows: true,
                force_cpu_clusters: false,
                present_format: Some(surface.format()),
            },
        )
        .map_err(|e| e.to_string())?;

        let (floor, pedestal, hero, accent) =
            upload_showcase_meshes(&mut renderer, &mut gpu).map_err(|e| e.to_string())?;
        let scene = build_showcase_scene(floor, pedestal, hero, accent);

        let frame = surface
            .acquire(&gpu)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "surface did not return a frame".to_owned())?;
        let (stats, _) = renderer
            .render_frame(&mut gpu, &scene, Some(&frame))
            .map_err(|e| e.to_string())?;
        gpu.present(frame);

        let stats_json = serde_json::to_string(&stats).map_err(|e| e.to_string())?;
        let report_json =
            serde_json::to_string(gpu.diagnostic_report()).map_err(|e| e.to_string())?;
        let _ = canvas.set_attribute("data-patina-3d-stats", &stats_json);
        let _ = canvas.set_attribute("data-patina-gpu-report", &report_json);
        let _ = canvas.set_attribute("data-patina-gpu-ready", "1");
        Ok(())
    }
}
