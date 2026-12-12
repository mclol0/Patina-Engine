#![forbid(unsafe_code)]
//! Milestone M0 acceptance example: opens a window on desktop AND runs in `<canvas>` on
//! `wasm32-unknown-unknown` (WebGPU first with automatic WebGL2 fallback), clearing to a
//! crisp sRGB-compensated colour through `Stage::Extract` -> `Stage::Render`.

use std::sync::{Arc, Mutex};

use engine::glam::UVec2;
use engine::prelude::*;

#[derive(Clone, Copy)]
struct ExtractedClearColor(Color);

struct ClearSurfaceState {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    is_srgb: bool,
}

type SharedInitSlot = Arc<Mutex<Option<ClearSurfaceState>>>;

struct ClearRenderPlugin;

impl Plugin for ClearRenderPlugin {
    fn build(&self, app: &mut App) {
        let slot: SharedInitSlot = Arc::new(Mutex::new(None));
        let slot_render = Arc::clone(&slot);
        let mut init_started = false;
        let mut lifecycle_reader = EventReader::<WindowLifecycleEvent>::default();

        // Seam (a): Extract reads `&World` & `&Resources` immutably!
        app.add_extract_system(|_world, res, render_world| {
            let color = res
                .get::<ViewportConfig>()
                .map(|v| v.clear_color)
                .unwrap_or_else(|| Color::from_rgba8(34, 52, 78, 255));
            render_world.insert(ExtractedClearColor(color));
        });

        // Seam (d): Render consumes `WindowResource` (`Arc<winit::window::Window>`) safely!
        app.add_render_system(move |render_world, res, render_res| {
            if !render_res.contains::<ClearSurfaceState>() {
                if let Some(ready) = slot_render.lock().unwrap().take() {
                    render_res.insert(ready);
                } else if !init_started && let Some(win_res) = res.get::<WindowResource>() {
                    init_started = true;
                    spawn_wgpu_init(
                        win_res.window.clone(),
                        win_res.physical_size,
                        win_res.vsync,
                        Arc::clone(&slot_render),
                    );
                }
            }

            let mut resized_to: Option<UVec2> = None;
            if let Some(events) = res.events::<WindowLifecycleEvent>() {
                for ev in lifecycle_reader.read(events) {
                    if let WindowLifecycleEvent::Resized { physical_size, .. }
                    | WindowLifecycleEvent::ScaleFactorChanged { physical_size, .. } = ev
                    {
                        resized_to = Some(*physical_size);
                    }
                }
            }

            let Some(gpu) = render_res.get_mut::<ClearSurfaceState>() else {
                return;
            };

            if let Some(sz) = resized_to
                && sz.x > 0
                && sz.y > 0
            {
                gpu.config.width = sz.x;
                gpu.config.height = sz.y;
                gpu.surface.configure(&gpu.device, &gpu.config);
            }

            let clear = render_world
                .get::<ExtractedClearColor>()
                .map(|c| c.0)
                .unwrap_or(Color::BLACK);

            let wgpu_clear = if gpu.is_srgb {
                let [r, g, b, a] = clear.to_linear_f64();
                wgpu::Color { r, g, b, a }
            } else {
                wgpu::Color {
                    r: f64::from(clear.r),
                    g: f64::from(clear.g),
                    b: f64::from(clear.b),
                    a: f64::from(clear.a),
                }
            };

            let frame = match gpu.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) => frame,
                wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                    gpu.surface.configure(&gpu.device, &gpu.config);
                    frame
                }
                wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                    gpu.surface.configure(&gpu.device, &gpu.config);
                    return;
                }
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return;
                }
                other => {
                    log::warn!("Surface acquire skipped: {other:?}");
                    return;
                }
            };

            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("m0_clear_encoder"),
                });
            {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("m0_clear_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu_clear),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            gpu.queue.submit(std::iter::once(encoder.finish()));
            gpu.queue.present(frame);
        });
    }
}

fn spawn_wgpu_init(
    window: Arc<engine::platform::WinitWindow>,
    size: UVec2,
    vsync: bool,
    slot: SharedInitSlot,
) {
    let fut = async move {
        let backends = if cfg!(target_family = "wasm") {
            wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL
        } else {
            wgpu::Backends::PRIMARY
        };
        let instance = wgpu::util::new_instance_with_webgpu_detection(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        })
        .await;
        let surface = instance
            .create_surface(window)
            .expect("Failed to create wgpu surface");

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .expect("No suitable WebGPU / WebGL2 / native GPU adapter found");

        let required_limits = if cfg!(target_family = "wasm") {
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
        } else {
            wgpu::Limits::default()
        };

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("m0_device"),
                required_features: wgpu::Features::empty(),
                required_limits,
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::Off,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
            })
            .await
            .expect("Failed to request wgpu device");

        let mut config = surface
            .get_default_config(&adapter, size.x.max(1), size.y.max(1))
            .expect("Surface incompatible with selected wgpu adapter");
        let caps = surface.get_capabilities(&adapter);
        if let Some(srgb_fmt) = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
        {
            config.format = srgb_fmt;
        }
        config.present_mode = if vsync {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes
                .iter()
                .copied()
                .find(|m| *m == wgpu::PresentMode::AutoNoVsync)
                .unwrap_or(wgpu::PresentMode::Fifo)
        };
        let format = config.format;
        surface.configure(&device, &config);
        log::info!(
            "Initialized wgpu surface ({:?}, {}x{}, backend={:?})",
            format,
            config.width,
            config.height,
            adapter.get_info().backend
        );

        *slot.lock().unwrap() = Some(ClearSurfaceState {
            surface,
            device,
            queue,
            config,
            is_srgb: format.is_srgb(),
        });
    };

    #[cfg(not(target_family = "wasm"))]
    pollster::block_on(fut);

    #[cfg(target_family = "wasm")]
    wasm_bindgen_futures::spawn_local(fut);
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Engine M0 — Clear Window".to_owned(),
        viewport: ViewportConfig {
            internal_size: UVec2::new(480, 270),
            clear_color: Color::from_hex("#22384f").unwrap(),
            ..ViewportConfig::default()
        },
        ..AppConfig::default()
    });

    app.add_plugin(HierarchyPlugin)
        .add_plugin(PlatformPlugin::default())
        .add_plugin(AssetPlugin::default())
        .add_plugin(InputPlugin)
        .add_plugin(ClearRenderPlugin);

    #[cfg(feature = "debug")]
    app.add_plugin(DebugPlugin);

    app.run();
}
