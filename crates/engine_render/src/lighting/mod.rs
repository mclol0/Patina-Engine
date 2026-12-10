//! Lighting v1 (ADR-0007): a light model with directional, sky, point and spot lights, shadows
//! cast from 3D proxies standing on each sprite's foot, per-texel lit `World2d` and a
//! light-driven day/night rig.
//!
//! # Status
//!
//! The lighting subsystem includes:
//! - [`LightingSettings`] as `LookSettings::lighting` (default **disabled**);
//! - the tier gate [`LightingTier`] in `ActiveLook::lighting` (plus `ActiveLook::silhouettes`);
//! - the components and resources ([`DirectionalLight`], [`SkyLight`], [`LightReference`],
//!   [`LightHeight`], [`LightGlow`], [`SpotLight`], [`LightProxy`], [`LitSurface`],
//!   [`SpriteEmissive`], [`LightGroup`]);
//! - [`extract_lighting`], [`ExtractedLighting`], [`ExtractedLitSprites`] and
//!   `LookFrameStats::lighting` ([`LightingFrameStats`]);
//! - the [`cpu`] module, home of the float32 CPU mirror of the lighting reference.
//!
//! `ProxyMask` projects casting parts into the World2d shadow mask. The pass reads
//! sprite or palette alpha at chord midpoints and combines shadows with contact ellipses.
//!
//! # Space and units
//!
//! Lighting space is the ADR-0008 (X, Y, H) contract (`engine_core::world_space`, re-exported
//! here: [`light_direction`], [`from_shadow_screen_angle`], [`shadow_offset_per_height`],
//! [`shadow_ground_point`]). Directions point toward the light; proxy parts, emissive rects,
//! light heights and radii are world px; rig terms are linear RGB; light-source colours are sRGB
//! [`Color`](engine_core::Color)s.
//!
//! # Extract order
//!
//! `extract_look`, then [`extract_lighting`], then `extract_sprites` (which fills
//! [`ExtractedLitSprites`]). `RenderPlugin` registers them in that order.

mod components;
pub mod cpu;
mod extract;
pub(crate) mod gpu_proxy;
pub(crate) mod lit_pass;
pub(crate) mod occlusion_pass;
mod proxy;
mod settings;

pub use components::{
    DirectionalLight, EmissiveRect, LightAnchor, LightGlow, LightGroup, LightHeight,
    LightReference, LitMode, LitSurface, SkyLight, SpotLight, SpriteEmissive,
};
pub use engine_core::world_space::{
    from_shadow_screen_angle, light_direction, shadow_ground_point, shadow_offset_per_height,
};
pub(crate) use extract::extract_tier;
pub use extract::{
    ExtractedDirectionalLight, ExtractedLighting, ExtractedLitPointLight, ExtractedLitSprite,
    ExtractedLitSprites, ExtractedSpotLight, LightingFrameStats, extract_lighting,
};
pub use proxy::{
    DEFAULT_PROXY_ALPHA_CUTOFF, ExitGroup, GableAxis, LightProxy, MAX_PROXY_PARTS, PartShape,
    ProxyError, ProxyPart, ReceiverMask,
};
pub use settings::{AoSettings, LightingPeriod, LightingSettings, LightingTier};
