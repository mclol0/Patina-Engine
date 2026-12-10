//! `LookSettings::lighting` (ADR-0007 §7): the lighting tier gate and the global light-model
//! parameters. Every default is the engine's reference value; games own their rig and data.

use engine_core::RenderLayer;

use crate::look::LookQuality;

/// Lighting tier actually run this frame (ADR-0007 §7). Ordered `Off < ProxyMask < Lit`, so caps
/// use [`Ord::min`].
///
/// - `Off`: no lighting work at all; every frame is today's frame.
/// - `ProxyMask`: the screen-space shadow mask is filled from proxy occluders (L3).
/// - `Lit`: per-texel forward lighting in `World2d` (planned, L5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LightingTier {
    #[default]
    Off,
    ProxyMask,
    Lit,
}

/// Contact (sky) occlusion applied to the sky term only (ADR-0007 §6).
///
/// The contact ellipse itself (pad, height, vertical offset) is owned by
/// [`ShadowSettings`](crate::ShadowSettings)`::contact_pad_x / contact_height /
/// contact_offset_y` in every tier, so one setting describes one ellipse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AoSettings {
    /// Height in world px over which the occlusion fades out. The default sits off the integer
    /// grid so band edges never coincide with whole-pixel part faces or half-pixel card heights.
    pub reach: f32,
    /// Occlusion at the ground inside the contact ellipse, `0..=1`.
    pub strength: f32,
    /// Quantisation steps of the height fade (`>= 1`).
    pub bands: u32,
}

impl Default for AoSettings {
    fn default() -> Self {
        Self {
            reach: 7.75,
            strength: 0.5,
            bands: 2,
        }
    }
}

/// Game-authored period key for reduced-motion shadows. Change it at the
/// transition between two authored lighting periods (for example dawn and day).
/// Without this resource, the renderer uses the current environment day.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
pub struct LightingPeriod(pub i64);

/// Lighting v1 settings: the `lighting` field of [`LookSettings`](crate::LookSettings).
///
/// `Default` is **disabled**, so a game that never touches this field renders exactly today's
/// frame. The Low tier uses these settings for light-projected shadows.
///
/// Not to be confused with [`LightSettings`](crate::LightSettings) (`LookSettings::lights`, the
/// ADR-0006 `PostLights` pass), whose `intensity` is the lamp scale `g` of the light model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightingSettings {
    /// Master switch (`false`).
    pub enabled: bool,
    /// Highest tier allowed regardless of quality (`Lit` = no cap).
    pub mode_cap: LightingTier,
    /// Quantisation steps of the directional (sun/moon) term (`3`).
    pub sun_bands: u32,
    /// Wrap factor `w` of `wrap(x) = clamp((x + w) / (1 + w), 0, 1)` (`0.5`) for every receiver
    /// without a [`LightProxy`](super::LightProxy): ground tiles and `Ground`- and `Card`-mode
    /// sprites. Proxy receivers use [`LightProxy::wrap`](super::LightProxy::wrap). The reference
    /// rig's up-facing ground ratio (k and exposure) is computed with this value.
    pub wrap: f32,
    /// Divides the lit/reference ratio (`1.0`). A game that changes it folds the same factor into
    /// its grade.
    pub exposure: f32,
    /// Upper bound of the lit/reference ratio (`4.0`).
    pub max_gain: f32,
    /// Shadow depth bias in world px (`15/32`): half a 1/16-px depth step below 0.5, so the
    /// quantised ground test equals the unquantised one.
    pub shadow_bias_px: f32,
    /// Lowest elevation a shadow-casting light may take (`50°`); the only bound on shadow length
    /// (`|d| <= cot(min elevation)`).
    pub min_shadow_elevation_deg: f32,
    /// Quantisation of the shadow-casting direction in degrees (`1.0`).
    pub shadow_step_deg: f32,
    /// Contact (sky) occlusion.
    pub ao: AoSettings,
    /// Gain `G_t` of the emissive tint mix (`2.5`).
    pub emissive_tint_gain: f32,
    /// Height in world px of a `PointLight2d` without a `LightHeight` (`16.0`). Provisional:
    /// ADR-0007 L6 settles it; small lights should author a `LightHeight` of at most half their
    /// radius.
    pub default_point_height: f32,
    /// Sprites in a layer below this resolve `LitMode::Auto` to `Ground` (`ACTORS`).
    pub ground_layers_below: RenderLayer,
    /// Sprites in this layer and above resolve `LitMode::Auto` to `Unlit` (`VFX`).
    pub unlit_from: RenderLayer,
    /// Point and spot lights per lit instance (`32`, one 32-bit mask; larger values clamp to 32).
    pub max_lights: u32,
    /// How far lamp-dominated texels skip the grade LUT (`1.0`).
    pub light_grade_bypass: f32,
}

impl Default for LightingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode_cap: LightingTier::Lit,
            sun_bands: 3,
            wrap: 0.5,
            exposure: 1.0,
            max_gain: 4.0,
            shadow_bias_px: 15.0 / 32.0,
            min_shadow_elevation_deg: 50.0,
            shadow_step_deg: 1.0,
            ao: AoSettings::default(),
            emissive_tint_gain: 2.5,
            default_point_height: 16.0,
            ground_layers_below: RenderLayer::ACTORS,
            unlit_from: RenderLayer::VFX,
            max_lights: 32,
            light_grade_bypass: 1.0,
        }
    }
}

impl LightingSettings {
    /// The tier for a GPU quality: `Off` unless `enabled`; `Low` gives `ProxyMask`, `Medium` and
    /// `High` give `Lit`; then capped by `mode_cap`.
    ///
    /// `quality` is the GPU quality, already capped by `LookSettings::gl_quality_cap` where that
    /// applies ([`ActiveLook::resolve`](crate::ActiveLook::resolve) does this).
    pub fn tier(&self, quality: LookQuality) -> LightingTier {
        if !self.enabled {
            return LightingTier::Off;
        }
        let by_quality = match quality {
            LookQuality::Off => LightingTier::Off,
            LookQuality::Low => LightingTier::ProxyMask,
            LookQuality::Medium | LookQuality::High => LightingTier::Lit,
        };
        by_quality.min(self.mode_cap)
    }

    /// `max_lights` clamped to the 32 lights one instance mask can hold.
    pub fn max_lights_clamped(&self) -> u32 {
        self.max_lights.min(32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::LookSettings;

    #[test]
    fn lighting_settings_defaults() {
        let s = LightingSettings::default();
        assert!(!s.enabled);
        assert_eq!(s.mode_cap, LightingTier::Lit);
        assert_eq!(s.sun_bands, 3);
        assert_eq!(s.wrap, 0.5);
        assert_eq!(s.exposure, 1.0);
        assert_eq!(s.max_gain, 4.0);
        assert_eq!(s.shadow_bias_px.to_bits(), (15.0f32 / 32.0).to_bits());
        assert_eq!(s.shadow_bias_px, 0.468_75);
        assert_eq!(s.min_shadow_elevation_deg, 50.0);
        assert_eq!(s.shadow_step_deg, 1.0);
        assert_eq!(
            s.ao,
            AoSettings {
                reach: 7.75,
                strength: 0.5,
                bands: 2
            }
        );
        assert_eq!(s.emissive_tint_gain, 2.5);
        assert_eq!(s.default_point_height, 16.0);
        assert_eq!(s.ground_layers_below, RenderLayer::ACTORS);
        assert_eq!(s.unlit_from, RenderLayer::VFX);
        assert_eq!(s.max_lights, 32);
        assert_eq!(s.light_grade_bypass, 1.0);
        assert_eq!(LookSettings::default().lighting, s);
    }

    #[test]
    fn tier_table() {
        let qualities = [
            LookQuality::Off,
            LookQuality::Low,
            LookQuality::Medium,
            LookQuality::High,
        ];
        let caps = [
            LightingTier::Off,
            LightingTier::ProxyMask,
            LightingTier::Lit,
        ];
        for cap in caps {
            for q in qualities {
                let disabled = LightingSettings {
                    mode_cap: cap,
                    ..LightingSettings::default()
                };
                assert_eq!(disabled.tier(q), LightingTier::Off, "{q:?} {cap:?}");
                let enabled = LightingSettings {
                    enabled: true,
                    ..disabled
                };
                let by_quality = match q {
                    LookQuality::Off => LightingTier::Off,
                    LookQuality::Low => LightingTier::ProxyMask,
                    _ => LightingTier::Lit,
                };
                assert_eq!(enabled.tier(q), by_quality.min(cap), "{q:?} {cap:?}");
            }
        }
        assert!(LightingTier::Off < LightingTier::ProxyMask);
        assert!(LightingTier::ProxyMask < LightingTier::Lit);
        let many = LightingSettings {
            max_lights: 100,
            ..LightingSettings::default()
        };
        assert_eq!(many.max_lights_clamped(), 32);
    }
}
