//! Look stack settings (ADR-0006): what games configure (`LookSettings`, a simulation resource),
//! what `extract_look` copies into the render world, and the activation gates every pass uses.

use engine_assets::{Handle, ImageAsset};
use engine_core::{
    Color, GlobalTransform, InheritedVisibility, PreviousTransform, RenderLayer, Resources, Time,
    Transform, ViewportConfig, Visibility, World,
};
use engine_ecs::Parent;
use glam::{Vec2, Vec4};

use crate::components::{PointLight2d, ShadowCaster};
use crate::extract::interpolated_world_matrix;

/// Quality tier. Minimum tiers: shadows, grade, sway, palette cycles `Low`; lights, fog,
/// vignette `Medium`; bloom `High`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LookQuality {
    Off,
    Low,
    Medium,
    #[default]
    High,
}

/// The whole look. Games insert it into simulation `Resources` and mutate it in `Update`; it is
/// not inserted by default (no resource = no look).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LookSettings {
    pub quality: LookQuality,
    /// Caps GPU passes (not CPU effects) on `Backend::Gl` and `Backend::BrowserWebGpu`.
    pub gl_quality_cap: LookQuality,
    pub shadows: ShadowSettings,
    pub grade: GradeSettings,
    pub wind: WindSettings,
    pub lights: LightSettings,
    pub bloom: BloomSettings,
    pub fog: FogSettings,
    pub vignette: VignetteSettings,
    /// Routes the frame through the PostTarget with every effect off (identity tests).
    #[doc(hidden)]
    pub debug_force_post_target: bool,
}

/// `World2d` cast shadows.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowSettings {
    pub enabled: bool,
    /// Raw sRGB bytes, like the SceneTarget.
    pub color: Color,
    pub opacity: f32,
    /// World px of x per px of y (positive = down-right, light from the upper left).
    pub shear_x: f32,
    /// Silhouette top row relative to the foot line.
    pub anchor_offset_y: f32,
    pub contact_pad_x: f32,
    pub contact_height: f32,
    /// Top of a `contact_height` ellipse relative to the foot line; other heights keep its centre.
    pub contact_offset_y: f32,
    /// Draws with a layer below this receive shadows; this layer and above never do.
    pub receivers_below: RenderLayer,
}
impl Default for ShadowSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            color: Color::from_rgba8(0, 0, 0, 255),
            opacity: 0.35,
            shear_x: 0.9,
            anchor_offset_y: -3.0,
            contact_pad_x: 8.0,
            contact_height: 10.0,
            contact_offset_y: -6.0,
            receivers_below: RenderLayer::ACTORS,
        }
    }
}

/// `LightingAndGrade`: 3D-LUT colour grade of the world at internal resolution.
#[derive(Debug, Clone, PartialEq)]
pub struct GradeSettings {
    pub enabled: bool,
    /// LUT strip (`N*N` x `N` raw RGBA8, see `grade_lut_from_fn`). `None` skips the pass.
    pub lut: Option<Handle<ImageAsset>>,
    /// Second strip of the same `N`, mixed in by `blend` (time-of-day cross-fades).
    pub lut_b: Option<Handle<ImageAsset>>,
    /// `0` = `lut` only, `1` = `lut_b` only (clamped).
    pub blend: f32,
    /// `0` = ungraded, `1` = full grade (clamped).
    pub strength: f32,
}
impl Default for GradeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            lut: None,
            lut_b: None,
            blend: 0.0,
            strength: 1.0,
        }
    }
}

/// Foliage sway (`SpriteSway`), applied on the CPU in extract.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindSettings {
    pub enabled: bool,
    /// Rad/s.
    pub frequency: f32,
    /// Rad per world px of the sprite's pivot x.
    pub spatial_frequency: f32,
}
impl Default for WindSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            frequency: 1.3,
            spatial_frequency: 0.05,
        }
    }
}

/// `PostLights` global multiplier. `intensity <= 0` records no pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightSettings {
    pub enabled: bool,
    pub intensity: f32,
}
impl Default for LightSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            intensity: 1.0,
        }
    }
}

/// `PostBloom`: world-anchored dual-filter chain, added in PostResolve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BloomSettings {
    pub enabled: bool,
    /// Luma (Rec. 601, 0..1) a texel must exceed, measured on the graded + lit image.
    pub threshold: f32,
    pub intensity: f32,
    pub levels: u32,
    pub down_offset: f32,
    pub up_offset: f32,
}
impl Default for BloomSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold: 215.0 / 255.0,
            intensity: 0.35,
            levels: 3,
            down_offset: 2.0,
            up_offset: 0.5625,
        }
    }
}

/// `PostFog`: low-alpha tint, optionally modulated by a tileable noise image that drifts.
#[derive(Debug, Clone, PartialEq)]
pub struct FogSettings {
    pub enabled: bool,
    pub color: Color,
    pub opacity: f32,
    pub noise: Option<Handle<ImageAsset>>,
    /// World px per noise texel.
    pub noise_world_px: f32,
    /// World px per second.
    pub drift: Vec2,
}
impl Default for FogSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            color: Color::WHITE,
            opacity: 0.0,
            noise: None,
            noise_world_px: 8.0,
            drift: Vec2::ZERO,
        }
    }
}

/// Rectangular edge vignette (part of the `PostFog` resolve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VignetteSettings {
    pub enabled: bool,
    pub color: Color,
    pub edge_opacity: f32,
    /// Ramp width in logical px.
    pub width: f32,
}
impl Default for VignetteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            color: Color::BLACK,
            edge_opacity: 0.0,
            width: 40.0,
        }
    }
}

/// The single time source of the look. All zero without `Time` (deterministic tests).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameGlobals {
    pub time: f32,
    pub delta: f32,
    pub frame: u32,
}
impl FrameGlobals {
    pub fn from_time(time: Option<&Time>) -> Self {
        time.map_or_else(Self::default, |t| Self {
            time: t.elapsed_secs().rem_euclid(4096.0),
            delta: t.delta_secs(),
            frame: t.frame_count() as u32,
        })
    }
    pub fn to_vec4(self) -> Vec4 {
        Vec4::new(self.time, self.delta, self.frame as f32, 0.0)
    }
}

/// Render-world copy of the look for this frame (written by [`extract_look`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedLook {
    pub settings: LookSettings,
    pub globals: FrameGlobals,
    pub reduced_motion: bool,
}

/// A caster: `sprite` indexes `ExtractedSprites::sprites` (append-only after `extract_sprites`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractedShadowCaster {
    pub sprite: u32,
    pub caster: ShadowCaster,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtractedShadowCasters {
    pub casters: Vec<ExtractedShadowCaster>,
}

/// `color` = rgb * the light's intensity, a = 1. Not culled or snapped here (`PostStack` does).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractedLight {
    pub position: Vec2,
    pub color: [f32; 4],
    pub radius: f32,
    pub bands: u32,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtractedLights {
    pub lights: Vec<ExtractedLight>,
}

/// Which effects run this frame. Every caller uses [`ActiveLook::resolve`]; nobody re-derives gates.
/// Per-frame inputs (casters present, lights surviving culling, LUT resident) are checked by the pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActiveLook {
    pub shadows: bool,
    pub grade: bool,
    pub sway: bool,
    pub palette_cycle: bool,
    pub lights: bool,
    pub bloom: bool,
    pub fog: bool,
    pub vignette: bool,
    pub force_post_target: bool,
}
impl ActiveLook {
    /// `backend: None` (extract-time callers) skips the GL/browser cap. CPU effects (sway,
    /// palette cycles) use `quality` alone and freeze under reduced motion.
    pub fn resolve(look: &ExtractedLook, backend: Option<wgpu::Backend>) -> Self {
        let s = &look.settings;
        let cpu = s.quality;
        let gpu = match backend {
            Some(wgpu::Backend::Gl | wgpu::Backend::BrowserWebGpu) => {
                s.quality.min(s.gl_quality_cap)
            }
            _ => s.quality,
        };
        let still = look.reduced_motion;
        Self {
            shadows: s.shadows.enabled && gpu >= LookQuality::Low && s.shadows.opacity > 0.0,
            grade: s.grade.enabled
                && gpu >= LookQuality::Low
                && s.grade.lut.is_some()
                && s.grade.strength > 0.0,
            sway: s.wind.enabled && cpu >= LookQuality::Low && !still,
            palette_cycle: cpu >= LookQuality::Low && !still,
            lights: s.lights.enabled && gpu >= LookQuality::Medium && s.lights.intensity > 0.0,
            bloom: s.bloom.enabled && gpu >= LookQuality::High && s.bloom.intensity > 0.0,
            fog: s.fog.enabled && gpu >= LookQuality::Medium && s.fog.opacity > 0.0,
            vignette: s.vignette.enabled
                && gpu >= LookQuality::Medium
                && s.vignette.edge_opacity > 0.0
                && s.vignette.width > 0.0,
            force_post_target: s.debug_force_post_target,
        }
    }
    pub fn needs_post_target(&self) -> bool {
        self.lights || self.bloom || self.fog || self.vignette || self.force_post_target
    }
}

/// What the look did last frame. `render_system` inserts it into `RenderResources` next to
/// `RenderFrameStats` (which is not extended).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LookFrameStats {
    pub active: ActiveLook,
    pub shadow_casters: u32,
    /// Silhouettes + contact rows uploaded.
    pub shadow_quads: u32,
    pub shadow_culled: u32,
    /// Mask draws + 1 resolve.
    pub shadow_draws: u32,
    pub graded: bool,
    pub post_target_used: bool,
    pub lights_drawn: u32,
    pub bloom_levels: u32,
    /// Render passes recorded on top of today's frame (mask, grade, lights, bloom, resolve).
    pub extra_passes: u32,
}

/// Extract system (register BEFORE `extract_sprites`): writes `ExtractedLook` and `ExtractedLights`.
pub fn extract_look(world: &World, res: &Resources, render_world: &mut Resources) {
    let lights = render_world.get_or_insert_default::<ExtractedLights>();
    lights.lights.clear();
    let Some(settings) = res.get::<LookSettings>() else {
        render_world.remove::<ExtractedLook>();
        return;
    };
    let look = ExtractedLook {
        settings: settings.clone(),
        globals: FrameGlobals::from_time(res.get::<Time>()),
        reduced_motion: res
            .get::<ViewportConfig>()
            .is_some_and(|v| v.reduced_motion),
    };
    if ActiveLook::resolve(&look, None).lights {
        let alpha = res.get::<Time>().map_or(1.0, Time::fixed_alpha);
        let mut query = world.query::<(
            &PointLight2d,
            Option<&Transform>,
            Option<&PreviousTransform>,
            Option<&GlobalTransform>,
            Option<&Parent>,
            Option<&Visibility>,
            Option<&InheritedVisibility>,
        )>();
        for (light, transform, previous, global, parent, vis, inherited) in query.iter() {
            if vis.is_some_and(|v| !v.visible)
                || inherited.is_some_and(|v| !v.0)
                || light.radius <= 0.0
                || light.intensity <= 0.0
            {
                continue;
            }
            let m = interpolated_world_matrix(transform, previous, global, parent, alpha);
            let i = light.intensity;
            lights.lights.push(ExtractedLight {
                position: m.w_axis.truncate().truncate(),
                color: [light.color.r * i, light.color.g * i, light.color.b * i, 1.0],
                radius: light.radius,
                bands: light.bands.max(1),
            });
        }
    }
    render_world.insert(look);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use engine_assets::AssetServer;

    use super::*;

    fn all_enabled_settings(server: &mut AssetServer) -> LookSettings {
        let lut = server.insert(ImageAsset::solid(4, 2, [0, 0, 0, 255]));
        let mut s = LookSettings::default();
        s.shadows.enabled = true;
        s.grade.enabled = true;
        s.grade.lut = Some(lut);
        s.wind.enabled = true;
        s.lights.enabled = true;
        s.bloom.enabled = true;
        s.fog.enabled = true;
        s.fog.opacity = 0.2;
        s.vignette.enabled = true;
        s.vignette.edge_opacity = 0.165;
        s
    }

    #[test]
    fn defaults_are_off() {
        let s = LookSettings::default();
        assert_eq!(s.quality, LookQuality::High);
        assert_eq!(s.gl_quality_cap, LookQuality::High);
        assert!(!s.shadows.enabled);
        assert!(!s.grade.enabled);
        assert_eq!(s.grade.strength, 1.0);
        assert!(!s.wind.enabled);
        assert!(!s.lights.enabled);
        assert!(!s.bloom.enabled);
        assert_eq!(s.bloom.levels, 3);
        assert!(!s.fog.enabled);
        assert!(!s.vignette.enabled);
        assert!(!s.debug_force_post_target);
    }

    #[test]
    fn frame_globals_from_time() {
        assert_eq!(FrameGlobals::from_time(None), FrameGlobals::default());
        assert_eq!(FrameGlobals::default().to_vec4(), Vec4::ZERO);

        let mut single = Time::new(60.0);
        single.advance_by(Duration::from_secs(4100));
        assert!((FrameGlobals::from_time(Some(&single)).time - 0.25).abs() < 1e-5);

        let mut time = Time::new(60.0);
        for _ in 0..16_400 {
            time.advance_by(Duration::from_millis(250));
        }
        let g = FrameGlobals::from_time(Some(&time));
        assert!((g.time - 4.0).abs() < 1e-4, "got {}", g.time);
        assert!((g.delta - 0.25).abs() < 1e-6);
        assert_eq!(g.frame, 16_400);
    }

    #[test]
    fn active_look_tiers() {
        let mut server = AssetServer::new("assets");
        let mut look = ExtractedLook {
            settings: all_enabled_settings(&mut server),
            globals: FrameGlobals::default(),
            reduced_motion: false,
        };

        look.settings.quality = LookQuality::Off;
        assert_eq!(ActiveLook::resolve(&look, None), ActiveLook::default());

        look.settings.quality = LookQuality::Low;
        let low = ActiveLook::resolve(&look, None);
        assert_eq!(
            low,
            ActiveLook {
                shadows: true,
                grade: true,
                sway: true,
                palette_cycle: true,
                lights: false,
                bloom: false,
                fog: false,
                vignette: false,
                force_post_target: false,
            }
        );
        assert!(!low.needs_post_target());

        look.settings.quality = LookQuality::Medium;
        let med = ActiveLook::resolve(&look, None);
        assert_eq!(
            med,
            ActiveLook {
                shadows: true,
                grade: true,
                sway: true,
                palette_cycle: true,
                lights: true,
                bloom: false,
                fog: true,
                vignette: true,
                force_post_target: false,
            }
        );
        assert!(med.needs_post_target());

        look.settings.quality = LookQuality::High;
        let high = ActiveLook::resolve(&look, None);
        assert!(high.bloom);

        // Zero opacity / strength / intensity disables its effect.
        look.settings.shadows.opacity = 0.0;
        look.settings.grade.strength = 0.0;
        look.settings.lights.intensity = 0.0;
        look.settings.bloom.intensity = 0.0;
        look.settings.fog.opacity = 0.0;
        look.settings.vignette.edge_opacity = 0.0;
        let zeroed = ActiveLook::resolve(&look, None);
        assert!(!zeroed.shadows);
        assert!(!zeroed.grade);
        assert!(!zeroed.lights);
        assert!(!zeroed.bloom);
        assert!(!zeroed.fog);
        assert!(!zeroed.vignette);
    }

    #[test]
    fn gl_cap_applies_to_gl_and_browser_webgpu() {
        let mut server = AssetServer::new("assets");
        let mut settings = all_enabled_settings(&mut server);
        settings.quality = LookQuality::High;
        settings.gl_quality_cap = LookQuality::Medium;
        let look = ExtractedLook {
            settings,
            globals: FrameGlobals::default(),
            reduced_motion: false,
        };

        assert!(!ActiveLook::resolve(&look, Some(wgpu::Backend::Gl)).bloom);
        assert!(!ActiveLook::resolve(&look, Some(wgpu::Backend::BrowserWebGpu)).bloom);
        assert!(ActiveLook::resolve(&look, Some(wgpu::Backend::Gl)).lights);
        assert!(ActiveLook::resolve(&look, Some(wgpu::Backend::Vulkan)).bloom);
        assert!(ActiveLook::resolve(&look, None).bloom);
    }

    #[test]
    fn cpu_gates_ignore_gl_cap_and_freeze_under_reduced_motion() {
        let mut server = AssetServer::new("assets");
        let mut settings = all_enabled_settings(&mut server);
        settings.quality = LookQuality::High;
        settings.gl_quality_cap = LookQuality::Off;
        let mut look = ExtractedLook {
            settings,
            globals: FrameGlobals::default(),
            reduced_motion: false,
        };

        let capped = ActiveLook::resolve(&look, Some(wgpu::Backend::Gl));
        assert!(capped.sway);
        assert!(capped.palette_cycle);
        assert!(!capped.shadows);
        assert!(!capped.grade);
        assert!(!capped.lights);
        assert!(!capped.bloom);
        assert!(!capped.fog);
        assert!(!capped.vignette);

        look.reduced_motion = true;
        let still = ActiveLook::resolve(&look, Some(wgpu::Backend::Gl));
        assert!(!still.sway);
        assert!(!still.palette_cycle);

        look.reduced_motion = false;
        look.settings.quality = LookQuality::Off;
        let off = ActiveLook::resolve(&look, None);
        assert!(!off.sway);
        assert!(!off.palette_cycle);
    }

    #[test]
    fn needs_post_target_includes_the_debug_flag() {
        let s = LookSettings {
            quality: LookQuality::Off,
            debug_force_post_target: true,
            ..LookSettings::default()
        };
        let look = ExtractedLook {
            settings: s,
            globals: FrameGlobals::default(),
            reduced_motion: false,
        };
        let active = ActiveLook::resolve(&look, Some(wgpu::Backend::Gl));
        assert!(active.force_post_target);
        assert!(active.needs_post_target());
    }
}
