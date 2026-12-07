//! `egui`-free developer overlay render-phase hook (`ADR-0004`, `ADR-0011` `S1`).
//!
//! Keeps `egui` strictly inside `engine_debug` while allowing [`crate::Renderer`] to execute
//! [`crate::RenderPhase::DebugOverlay`] after `Ui` during surface presentation and still omit
//! overlay chrome during clean [`crate::Renderer::render_to_external`] captures.

use engine_core::Resources;
use glam::UVec2;

/// GPU state passed to [`OverlayPass::render`] during [`crate::RenderPhase::DebugOverlay`].
pub struct OverlayRenderContext<'a> {
    /// Active `wgpu::Device`.
    pub device: &'a wgpu::Device,
    /// Active `wgpu::Queue`.
    pub queue: &'a wgpu::Queue,
    /// Frame command encoder recording the output pass sequence.
    pub encoder: &'a mut wgpu::CommandEncoder,
    /// Target output texture view (window surface or overlay-enabled test target).
    pub output_view: &'a wgpu::TextureView,
    /// Texture format of `output_view`.
    pub output_format: wgpu::TextureFormat,
    /// Physical pixel dimensions of `output_view`.
    pub output_size: UVec2,
    /// Window DPI scale factor (`1.0` when headless).
    pub scale_factor: f32,
}

/// UI-framework-agnostic hook invoked at [`crate::RenderPhase::DebugOverlay`].
pub trait OverlayPass: Send + Sync + 'static {
    /// Records overlay GPU draw commands onto `ctx.output_view` (preserving prior scene + UI
    /// contents via `LoadOp::Load`) and returns the number of draw calls recorded.
    fn render(
        &mut self,
        render_world: &Resources,
        sim_resources: &Resources,
        ctx: OverlayRenderContext<'_>,
    ) -> u32;
}

/// Render-domain resource consumed by [`crate::render_system`] to install an [`OverlayPass`] on
/// [`crate::Renderer`] once GPU initialization finishes.
pub struct OverlayPassHook(pub Box<dyn OverlayPass>);

impl OverlayPassHook {
    /// Wraps `pass` for insertion into `App::render_resources`.
    pub fn new<P: OverlayPass>(pass: P) -> Self {
        Self(Box::new(pass))
    }
}
