//! Per-frame orchestration of the look stack (ADR-0006). GPU objects are created lazily the first
//! time their effect is active; with everything off nothing is allocated or recorded.

use engine_assets::AssetServer;
use glam::IVec2;

use crate::composite::OutputPlan;
use crate::extract::ExtractedSprite;
use crate::gpu::GpuContext;
use crate::look::{
    ActiveLook, ExtractedLight, ExtractedLook, ExtractedShadowCaster, LookFrameStats,
};
use crate::math::SceneView;
use crate::scene_target::SceneTarget;
use crate::sprite_batch::SpriteBatcher;

/// Everything the look needs from `Renderer::draw`, built once per frame.
#[allow(dead_code)]
pub(crate) struct LookFrame<'a> {
    pub plan: &'a OutputPlan,
    pub output_format: wgpu::TextureFormat,
    pub view: &'a SceneView,
    pub shift: IVec2,
    pub look: Option<&'a ExtractedLook>,
    pub active: ActiveLook,
    pub casters: &'a [ExtractedShadowCaster],
    pub lights: &'a [ExtractedLight],
    pub sprites: &'a [ExtractedSprite],
    pub assets: &'a AssetServer,
}

#[derive(Debug, Default)]
pub(crate) struct LookPasses {
    pub(crate) stats: LookFrameStats,
}

impl LookPasses {
    /// Uploads every uniform, instance and LUT before the encoder is created. Returns whether the
    /// native post stack runs (CompositeUpscale then targets the PostTarget).
    pub(crate) fn prepare(
        &mut self,
        gpu: &GpuContext,
        f: &LookFrame<'_>,
        batcher: &SpriteBatcher,
        scene: &SceneTarget,
    ) -> bool {
        self.stats = LookFrameStats {
            active: f.active,
            ..LookFrameStats::default()
        };
        let _ = (gpu, batcher, scene);
        false
    }

    pub(crate) fn invalidate_image(&mut self, image: u64) {
        let _ = image;
    }

    pub(crate) fn invalidate_palette(&mut self, palette: u64) {
        let _ = palette;
    }
}
