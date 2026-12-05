//! The per-frame renderer stored in `RenderResources`, its output targets and the render system.

use std::sync::{Arc, Mutex};

use engine_assets::{AssetEvent, AssetServer, ImageAsset, PaletteAsset};
use engine_core::{Color, EventReader, RenderLayer, Resources, ViewportConfig};
use engine_platform::{WindowLifecycleEvent, WindowResource};
use glam::{IVec2, UVec2};

use crate::DEFAULT_INTERNAL_SIZE;
use crate::composite::{CompositePass, CompositeUniform, OutputPlan};
use crate::extract::{ExtractedCamera, ExtractedSprites, ExtractedView};
use crate::gpu::{GpuContext, RenderInitError, RenderSettings, SurfaceState};
use crate::lighting::LightingFrameStats;
use crate::look::{
    ActiveLook, ExtractedLights, ExtractedLook, ExtractedShadowCasters, LookFrameStats,
};
use crate::look_passes::{LookFrame, LookPasses};
use crate::math::{SceneView, ViewportLayout, sub_pixel_shift};
use crate::phases::{RenderPhase, UiTarget};
use crate::post::PostTarget;
use crate::scene_target::SceneTarget;
use crate::shadow::ShadowPass;
use crate::sprite_batch::{SpriteBatcher, SpritePrepareStats};
use crate::ui_pass::{ExtractedUi, UiCompositeUniform, UiLayer};

/// Where `CompositeUpscale` writes. Insert into `RenderResources` to switch (default `Surface`).
#[derive(Debug, Clone, Default)]
pub enum RenderTarget {
    /// The platform window's swapchain.
    #[default]
    Surface,
    /// An external texture created on [`Renderer::gpu`]'s device (editor viewport, capture).
    External(ExternalTarget),
}

/// An external colour target. Integer scaling is computed from `size` and the sRGB-aware
/// conversion follows `format`, independent of the window.
#[derive(Debug, Clone)]
pub struct ExternalTarget {
    /// View to render into (needs `RENDER_ATTACHMENT` usage).
    pub view: wgpu::TextureView,
    /// Size of the view in pixels.
    pub size: UVec2,
    /// Format of the view (`Rgba8Unorm[Srgb]` or `Bgra8Unorm[Srgb]`).
    pub format: wgpu::TextureFormat,
}

/// What the last frame did, stored in `RenderResources` after every render.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RenderFrameStats {
    /// `false` when the frame was skipped (no GPU yet, hidden window, surface unavailable).
    pub rendered: bool,
    /// Backend in use.
    pub backend: Option<wgpu::Backend>,
    /// Output size in pixels.
    pub output_size: UVec2,
    /// Output format.
    pub output_format: Option<wgpu::TextureFormat>,
    /// Logical scene size `W × H`.
    pub logical_size: UVec2,
    /// Integer upscale factor.
    pub scale: u32,
    /// Sub-pixel composite shift in physical pixels.
    pub shift: IVec2,
    /// Sprite counters.
    pub sprites: SpritePrepareStats,
    /// UI quad counters of the `Ui` phase ([`ExtractedUi`]).
    pub ui: SpritePrepareStats,
    /// Draw calls recorded (sprite batches + shadow mask/resolve + grade + composite + post passes + UI batches and composite).
    pub draw_calls: u32,
}

/// Records the `World2d` phase: clears `scene` (colour to `clear`, raw sRGB; depth to `1.0`)
/// and draws the prepared sprite batches. Returns the number of draw calls.
fn begin_world_2d_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    scene: &SceneTarget,
    clear: Color,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("world_2d_pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: scene.color_view(),
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                // The scene stores raw bytes, so the clear colour is used as-is.
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: f64::from(clear.r),
                    g: f64::from(clear.g),
                    b: f64::from(clear.b),
                    a: f64::from(clear.a),
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: scene.depth_view(),
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

pub fn encode_world_2d_pass(
    encoder: &mut wgpu::CommandEncoder,
    scene: &SceneTarget,
    sprites: &SpriteBatcher,
    clear: Color,
) -> u32 {
    let mut pass = begin_world_2d_pass(encoder, scene, clear);
    sprites.draw(&mut pass)
}

/// Like [`encode_world_2d_pass`], but records `between` after the receiver batches
/// (`..sprites.split_batch()`) and before the rest, in the same pass. `between` must use
/// `SceneTarget::COLOR_FORMAT` and a non-testing, non-writing `SceneTarget::DEPTH_FORMAT` state.
pub fn encode_world_2d_pass_split(
    encoder: &mut wgpu::CommandEncoder,
    scene: &SceneTarget,
    sprites: &SpriteBatcher,
    clear: Color,
    between: impl FnOnce(&mut wgpu::RenderPass<'_>) -> u32,
) -> u32 {
    let mut pass = begin_world_2d_pass(encoder, scene, clear);
    let split = sprites.split_batch();
    let mut draws = sprites.draw_batches(&mut pass, 0..split);
    draws += between(&mut pass);
    draws + sprites.draw_batches(&mut pass, split..usize::MAX)
}

/// GPU state for the whole pipeline, stored in `RenderResources`.
pub struct Renderer {
    gpu: GpuContext,
    surface: Option<SurfaceState>,
    scene: SceneTarget,
    sprites: SpriteBatcher,
    look: LookPasses,
    composites: Vec<CompositePass>,
    ui_target: Option<UiTarget>,
    ui_layer: Option<UiLayer>,
    lifecycle_reader: EventReader<WindowLifecycleEvent>,
    image_reader: EventReader<AssetEvent<ImageAsset>>,
    palette_reader: EventReader<AssetEvent<PaletteAsset>>,
    pending_size: Option<UVec2>,
    fallback_assets: AssetServer,
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("backend", &self.gpu.backend())
            .field("surface", &self.surface)
            .field("scene", &self.scene)
            .field(
                "composite_formats",
                &self
                    .composites
                    .iter()
                    .map(CompositePass::format)
                    .collect::<Vec<_>>(),
            )
            .field("ui_target", &self.ui_target)
            .finish_non_exhaustive()
    }
}

impl Renderer {
    /// Builds the renderer on `gpu`, optionally presenting to `surface`.
    ///
    /// Embedders that own their device can wrap it in a [`GpuContext`], insert
    /// `Renderer::new(gpu, None, &viewport)` into `RenderResources` and render with
    /// [`RenderTarget::External`].
    pub fn new(gpu: GpuContext, surface: Option<SurfaceState>, viewport: &ViewportConfig) -> Self {
        let size = surface
            .as_ref()
            .map_or(viewport.internal_size, SurfaceState::size);
        let layout = ViewportLayout::compute_clamped(viewport, size, gpu.max_texture_dimension());
        let scene = SceneTarget::new(&gpu.device, layout.scene_size());
        let sprites = SpriteBatcher::new(&gpu);
        Self {
            gpu,
            surface,
            scene,
            sprites,
            look: LookPasses::default(),
            composites: Vec::new(),
            ui_target: None,
            ui_layer: None,
            lifecycle_reader: EventReader::default(),
            image_reader: EventReader::default(),
            palette_reader: EventReader::default(),
            pending_size: None,
            fallback_assets: AssetServer::new(""),
        }
    }

    /// Device context (create external targets on `gpu().device`).
    pub fn gpu(&self) -> &GpuContext {
        &self.gpu
    }

    /// Window surface, if presenting to one.
    pub fn surface(&self) -> Option<&SurfaceState> {
        self.surface.as_ref()
    }

    /// The low-resolution scene target.
    pub fn scene_target(&self) -> &SceneTarget {
        &self.scene
    }

    /// What the look did last frame.
    pub fn look_stats(&self) -> LookFrameStats {
        self.look.stats
    }

    /// The R8 shadow mask of the last frame that drew shadows (tests).
    pub fn shadow_mask(&self) -> Option<&wgpu::Texture> {
        self.look.shadow.as_ref().and_then(ShadowPass::mask_texture)
    }

    /// The native-resolution intermediate, once allocated (tests).
    pub fn post_target(&self) -> Option<&PostTarget> {
        self.look.post.target()
    }

    #[doc(hidden)]
    pub fn bloom_level0(&self) -> Option<&wgpu::Texture> {
        self.look.post.bloom_level0()
    }

    /// The sprite batcher (instances and batches of the last frame).
    pub fn sprite_batcher(&self) -> &SpriteBatcher {
        &self.sprites
    }

    /// UI canvas used by the last frame's `Ui` phase.
    pub fn ui_target(&self) -> Option<UiTarget> {
        self.ui_target
    }

    /// Consumes window resize / scale-factor events and image / palette change events.
    pub fn handle_events(&mut self, res: &Resources) {
        if let Some(events) = res.events::<WindowLifecycleEvent>() {
            for event in self.lifecycle_reader.read(events) {
                match event {
                    WindowLifecycleEvent::Created { physical_size, .. }
                    | WindowLifecycleEvent::Resized { physical_size, .. }
                    | WindowLifecycleEvent::ScaleFactorChanged { physical_size, .. } => {
                        self.pending_size = Some(*physical_size);
                    }
                    _ => {}
                }
            }
        }
        if let Some(events) = res.events::<AssetEvent<ImageAsset>>() {
            for event in self.image_reader.read(events) {
                match event {
                    AssetEvent::Loaded(handle) | AssetEvent::Modified(handle) => {
                        invalidate_image(
                            &mut self.sprites,
                            &mut self.ui_layer,
                            &mut self.look,
                            handle.id().raw(),
                        );
                    }
                    AssetEvent::Unloaded(id) => {
                        invalidate_image(
                            &mut self.sprites,
                            &mut self.ui_layer,
                            &mut self.look,
                            id.raw(),
                        );
                    }
                    AssetEvent::Failed { .. } => {}
                }
            }
        }
        if let Some(events) = res.events::<AssetEvent<PaletteAsset>>() {
            for event in self.palette_reader.read(events) {
                match event {
                    AssetEvent::Loaded(handle) | AssetEvent::Modified(handle) => {
                        self.sprites.invalidate_palette(handle.id().raw());
                        self.look.invalidate_palette(handle.id().raw());
                    }
                    AssetEvent::Unloaded(id) => {
                        self.sprites.invalidate_palette(id.raw());
                        self.look.invalidate_palette(id.raw());
                    }
                    AssetEvent::Failed { .. } => {}
                }
            }
        }
    }

    /// Renders one frame to `target` (window surface or external texture).
    pub fn render_frame(
        &mut self,
        render_world: &Resources,
        res: &Resources,
        target: &RenderTarget,
    ) -> RenderFrameStats {
        self.handle_events(res);
        match target {
            RenderTarget::External(external) => self.draw(
                render_world,
                res,
                &external.view,
                external.size,
                external.format,
            ),
            RenderTarget::Surface => self.render_to_surface(render_world, res),
        }
    }

    /// Renders one frame into `target` only (no surface acquire / present).
    pub fn render_to_external(
        &mut self,
        render_world: &Resources,
        res: &Resources,
        target: &ExternalTarget,
    ) -> RenderFrameStats {
        self.handle_events(res);
        self.draw(render_world, res, &target.view, target.size, target.format)
    }

    fn render_to_surface(&mut self, render_world: &Resources, res: &Resources) -> RenderFrameStats {
        let window = res.get::<WindowResource>();
        if window.is_some_and(|w| !w.visible) {
            return RenderFrameStats::default();
        }
        let Some(surface) = self.surface.as_mut() else {
            return RenderFrameStats::default();
        };
        match (self.pending_size.take(), window) {
            (Some(size), _) => {
                surface.resize(&self.gpu, size);
            }
            (None, Some(w)) if w.physical_size != surface.size() => {
                surface.resize(&self.gpu, w.physical_size);
            }
            _ => {}
        }
        let (size, format) = (surface.size(), surface.format());
        let Some(frame) = surface.acquire(&self.gpu) else {
            return RenderFrameStats::default();
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let stats = self.draw(render_world, res, &view, size, format);
        self.gpu.queue.present(frame);
        stats
    }

    fn composite_index(&mut self, format: wgpu::TextureFormat) -> usize {
        if let Some(i) = self.composites.iter().position(|c| c.format() == format) {
            return i;
        }
        self.composites
            .push(CompositePass::new(&self.gpu.device, format));
        self.composites.len() - 1
    }

    fn draw(
        &mut self,
        render_world: &Resources,
        res: &Resources,
        output: &wgpu::TextureView,
        output_size: UVec2,
        output_format: wgpu::TextureFormat,
    ) -> RenderFrameStats {
        let (camera, viewport) = match render_world.get::<ExtractedView>() {
            Some(view) => (view.camera, view.viewport.clone()),
            None => (
                ExtractedCamera {
                    position: glam::Vec2::ZERO,
                    zoom: 1,
                },
                res.get::<ViewportConfig>()
                    .cloned()
                    .unwrap_or_else(|| ViewportConfig {
                        internal_size: DEFAULT_INTERNAL_SIZE,
                        ..ViewportConfig::default()
                    }),
            ),
        };
        let plan = OutputPlan::new(
            &viewport,
            output_size,
            output_format,
            self.gpu.max_texture_dimension(),
        );
        let scene_size = plan.layout.scene_size();
        let density = plan.layout.scene_density.max(1);
        self.scene.ensure_size(&self.gpu.device, scene_size);
        let view = SceneView::new(
            camera.position,
            camera.zoom.saturating_mul(density),
            scene_size,
        );
        let shift = plan
            .layout
            .texel_upscale()
            .map_or(IVec2::ZERO, |ts| sub_pixel_shift(view.snap.frac, ts));

        let sprites = render_world
            .get::<ExtractedSprites>()
            .map_or(&[][..], |s| s.sprites.as_slice());
        let assets = res.get::<AssetServer>().unwrap_or(&self.fallback_assets);
        let look = render_world.get::<ExtractedLook>();
        let active = look.map_or_else(ActiveLook::default, |l| {
            ActiveLook::resolve(l, Some(self.gpu.backend()))
        });
        let casters = render_world
            .get::<ExtractedShadowCasters>()
            .map_or(&[][..], |c| c.casters.as_slice());
        let lights = render_world
            .get::<ExtractedLights>()
            .map_or(&[][..], |l| l.lights.as_slice());
        let lighting = LightingFrameStats::from_extracted(render_world.get(), render_world.get());
        let shadow_split = (active.shadows && !casters.is_empty()).then(|| {
            look.map_or(RenderLayer::ACTORS.0, |l| {
                l.settings.shadows.receivers_below.0
            })
        });
        let sprite_stats =
            self.sprites
                .prepare_split(&self.gpu, &view, sprites, assets, shadow_split);
        let use_post = self.look.prepare(
            &self.gpu,
            &LookFrame {
                plan: &plan,
                output_format,
                view: &view,
                shift,
                look,
                active,
                casters,
                lights,
                sprites,
                assets,
                lighting,
            },
            &self.sprites,
            &self.scene,
        );
        // `assets` must not be used below this line: `composite_index` takes `&mut self`.

        // Into the PostTarget the composite writes raw bytes and the raw bar colour (ADR-0006).
        let composite_plan = if use_post {
            OutputPlan {
                srgb_output: false,
                ..plan
            }
        } else {
            plan
        };
        let ci = self.composite_index(if use_post {
            PostTarget::FORMAT
        } else {
            output_format
        });
        let uniform = CompositeUniform::new(
            &composite_plan.layout,
            shift,
            composite_plan.srgb_output,
            viewport.clear_color,
        )
        .with_sub_texel_frac(view.snap.frac);
        self.composites[ci].prepare(
            &self.gpu.device,
            &self.gpu.queue,
            &self.scene,
            &uniform,
            composite_plan.clear_color(viewport.clear_color),
        );

        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("engine_render_frame"),
            });
        let mut draw_calls = 0;
        let mut ui_stats = SpritePrepareStats::default();
        for phase in RenderPhase::ORDERED {
            match phase {
                RenderPhase::World2d => {
                    let clear = viewport.clear_color;
                    draw_calls += match self.look.shadow.as_ref().filter(|s| s.has_work()) {
                        Some(shadow) => {
                            let mask = shadow.encode_mask(&mut encoder, &self.sprites);
                            self.look.stats.shadow_draws = mask + 1;
                            self.look.stats.extra_passes += 1;
                            mask + encode_world_2d_pass_split(
                                &mut encoder,
                                &self.scene,
                                &self.sprites,
                                clear,
                                |pass| shadow.encode_resolve(pass),
                            )
                        }
                        None => {
                            encode_world_2d_pass(&mut encoder, &self.scene, &self.sprites, clear)
                        }
                    };
                }
                RenderPhase::LightingAndGrade => {
                    draw_calls += self.look.encode_grade(&mut encoder, &self.scene);
                }
                RenderPhase::CompositeUpscale => {
                    let target = if use_post {
                        self.look.post.target_view().unwrap_or(output)
                    } else {
                        output
                    };
                    self.composites[ci].encode(&mut encoder, target);
                    draw_calls += 1;
                }
                RenderPhase::PostLights if use_post => {
                    draw_calls += self.look.post.encode_lights(&mut encoder);
                }
                RenderPhase::PostBloom if use_post => {
                    draw_calls += self.look.post.encode_bloom(&mut encoder);
                }
                RenderPhase::PostFog if use_post => {
                    // Bloom add + fog + vignette + the sRGB rule, fused into the resolve (D9).
                    draw_calls +=
                        self.look
                            .post
                            .encode_resolve(&mut encoder, output, output_format);
                }
                RenderPhase::Ui => {
                    let ui = render_world.get::<ExtractedUi>();
                    let ui_target = match ui.and_then(|u| u.scale) {
                        Some(scale) => UiTarget::with_scale(output_size, scale),
                        None => UiTarget::compute(&viewport, output_size, plan.layout.scale),
                    };
                    self.ui_target = Some(ui_target);
                    if let Some(ui) = ui.filter(|u| !u.quads.is_empty()) {
                        let layer = self
                            .ui_layer
                            .get_or_insert_with(|| UiLayer::new(&self.gpu, ui_target.logical_size));
                        let assets = res.get::<AssetServer>().unwrap_or(&self.fallback_assets);
                        ui_stats = layer.prepare(&self.gpu, &ui_target, ui, assets);
                        let uniform =
                            UiCompositeUniform::new(output_size, &ui_target, plan.srgb_output);
                        draw_calls +=
                            layer.encode(&self.gpu, &mut encoder, output, output_format, &uniform);
                    }
                }
                // Reserved phases record nothing yet: Opaque3d (light-space prepasses, planned;
                // ADR-0007 §8), Transition, PostContactShadows, PostDepthOfField and DebugOverlay.
                // The post phases also record nothing here without a post target.
                _ => {}
            }
        }
        self.gpu.queue.submit(std::iter::once(encoder.finish()));

        RenderFrameStats {
            rendered: true,
            backend: Some(self.gpu.backend()),
            output_size: plan.layout.surface_size,
            output_format: Some(output_format),
            logical_size: plan.layout.logical_size,
            scale: plan.layout.scale,
            shift,
            sprites: sprite_stats,
            ui: ui_stats,
            draw_calls,
        }
    }
}

fn invalidate_image(
    sprites: &mut SpriteBatcher,
    ui: &mut Option<UiLayer>,
    look: &mut LookPasses,
    image: u64,
) {
    sprites.invalidate_image(image);
    if let Some(ui) = ui.as_mut() {
        ui.invalidate_image(image);
    }
    look.invalidate_image(image);
}

type InitResult = Result<(GpuContext, Option<SurfaceState>), RenderInitError>;
type InitSlot = Arc<Mutex<Option<InitResult>>>;

/// Asynchronous initialisation state kept in `RenderResources` until the [`Renderer`] exists.
enum RendererInit {
    Pending(InitSlot),
    Failed,
}

fn spawn_init<F>(future: F)
where
    F: std::future::Future<Output = ()> + 'static,
{
    #[cfg(not(target_arch = "wasm32"))]
    pollster::block_on(future);
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(future);
}

/// Starts or completes GPU initialisation. Returns `true` once a `Renderer` is available.
fn poll_renderer_init(
    render_world: &Resources,
    res: &Resources,
    render_res: &mut Resources,
) -> bool {
    if render_res.contains::<Renderer>() {
        return true;
    }
    if render_res.get::<RendererInit>().is_none() {
        let settings = render_res
            .get::<RenderSettings>()
            .cloned()
            .unwrap_or_default();
        let slot: InitSlot = Arc::default();
        let out = Arc::clone(&slot);
        if settings.present_to_window {
            let Some(window) = res.get::<WindowResource>() else {
                return false; // The platform has not created the window yet.
            };
            let (handle, size) = (Arc::clone(&window.window), window.physical_size);
            let vsync = settings.vsync.unwrap_or(window.vsync);
            spawn_init(async move {
                let result = GpuContext::new_for_window(handle, size, vsync, &settings)
                    .await
                    .map(|(gpu, surface)| (gpu, Some(surface)));
                *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            });
        } else {
            spawn_init(async move {
                let result = GpuContext::new_headless(&settings)
                    .await
                    .map(|gpu| (gpu, None));
                *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            });
        }
        render_res.insert(RendererInit::Pending(slot));
    }

    let result = match render_res.get::<RendererInit>() {
        Some(RendererInit::Pending(slot)) => slot.lock().unwrap_or_else(|e| e.into_inner()).take(),
        _ => None,
    };
    match result {
        Some(Ok((gpu, surface))) => {
            let viewport = render_world
                .get::<ExtractedView>()
                .map(|v| v.viewport.clone())
                .or_else(|| res.get::<ViewportConfig>().cloned())
                .unwrap_or_default();
            render_res.insert(Renderer::new(gpu, surface, &viewport));
            render_res.remove::<RendererInit>();
            true
        }
        Some(Err(error)) => {
            log::error!("engine_render: GPU initialisation failed: {error}");
            render_res.insert(RendererInit::Failed);
            false
        }
        None => false,
    }
}

/// Render system registered by `RenderPlugin`: initialises the GPU on first use, then renders
/// the extracted frame to the current [`RenderTarget`] and stores [`RenderFrameStats`].
pub fn render_system(render_world: &Resources, res: &Resources, render_res: &mut Resources) {
    if !poll_renderer_init(render_world, res, render_res) {
        return;
    }
    let target = render_res
        .get::<RenderTarget>()
        .cloned()
        .unwrap_or_default();
    let Some(renderer) = render_res.get_mut::<Renderer>() else {
        return;
    };
    let stats = renderer.render_frame(render_world, res, &target);
    let look_stats = renderer.look_stats();
    render_res.insert(stats);
    render_res.insert(look_stats);
}
