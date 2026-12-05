//! Light and surface components and resources of lighting v1 (ADR-0007 §1-§2).
//!
//! Space and units follow ADR-0008 (`engine_core::world_space`): lighting space is (X, Y, H) in
//! world px, directions are unit vectors toward the light. Rig terms (directional colour, sky,
//! bounce, reference) are **linear** RGB and may exceed 1; light-source colours (`PointLight2d`,
//! [`SpotLight`], the [`SpriteEmissive`] tint) stay sRGB [`Color`]s that the consumer decodes
//! through the exact sRGB table.

use std::sync::Arc;

use engine_core::{Color, RenderLayer, world_space};
use glam::{IVec2, Vec2, Vec3};

use super::settings::LightingSettings;

/// A sun or moon (component). Its entity needs no transform.
///
/// Which lights cast shadows is picked by the engine from the visible lights with `shadows` set
/// (planned, ADR-0007 L7a).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectionalLight {
    /// Unit vector **toward** the light, in lighting space (ADR-0008 §2).
    pub direction: Vec3,
    /// Linear RGB; may exceed 1.
    pub color: Vec3,
    pub intensity: f32,
    /// Eligible to cast shadows.
    pub shadows: bool,
}

impl DirectionalLight {
    /// White, intensity 1, casting shadows.
    pub fn new(direction: Vec3) -> Self {
        Self {
            direction,
            color: Vec3::ONE,
            intensity: 1.0,
            shadows: true,
        }
    }

    /// From a compass azimuth (clockwise from screen-up north) and an elevation:
    /// [`world_space::light_direction`].
    pub fn from_angles(azimuth_deg: f32, elevation_deg: f32) -> Self {
        Self::new(world_space::light_direction(azimuth_deg, elevation_deg))
    }

    /// From the on-screen ground-shadow angle below the horizontal and an elevation:
    /// [`world_space::from_shadow_screen_angle`].
    pub fn from_shadow_screen_angle(deg_below_horizontal: f32, elevation_deg: f32) -> Self {
        Self::new(world_space::from_shadow_screen_angle(
            deg_below_horizontal,
            elevation_deg,
        ))
    }

    #[must_use]
    pub fn with_color(mut self, color: Vec3) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub fn with_intensity(mut self, intensity: f32) -> Self {
        self.intensity = intensity;
        self
    }

    #[must_use]
    pub fn with_shadows(mut self, shadows: bool) -> Self {
        self.shadows = shadows;
        self
    }

    /// Ground shadow offset per unit height, `None` at or below the horizon:
    /// [`world_space::shadow_offset_per_height`].
    pub fn shadow_offset_per_height(&self) -> Option<Vec2> {
        world_space::shadow_offset_per_height(self.direction)
    }
}

/// Hemispherical sky light (resource):
/// `Sky(N) = mix(ground_bounce, sky, 0.5 + 0.5 * N.h) * intensity`, linear RGB.
///
/// `Default` is "no sky" (both colours zero).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyLight {
    /// Light from straight above (linear RGB; may exceed 1).
    pub sky: Vec3,
    /// Light from straight below (linear RGB).
    pub ground_bounce: Vec3,
    pub intensity: f32,
}

impl Default for SkyLight {
    fn default() -> Self {
        Self {
            sky: Vec3::ZERO,
            ground_bounce: Vec3::ZERO,
            intensity: 1.0,
        }
    }
}

impl SkyLight {
    /// Intensity 1.
    pub fn new(sky: Vec3, ground_bounce: Vec3) -> Self {
        Self {
            sky,
            ground_bounce,
            intensity: 1.0,
        }
    }

    #[must_use]
    pub fn with_intensity(mut self, intensity: f32) -> Self {
        self.intensity = intensity;
        self
    }
}

/// The rig under which the art reads as painted (resource). Lighting is relative to it: a
/// receiver whose light equals the reference keeps its painted bytes (ADR-0007 §2). The
/// extract compares the live rig with it bit for bit (`ExtractedLighting::rig_is_reference`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightReference {
    pub sun_direction: Vec3,
    /// Linear RGB.
    pub sun_color: Vec3,
    pub sun_intensity: f32,
    pub sky: SkyLight,
}

impl LightReference {
    /// The reference made of one directional light and a sky.
    pub fn new(sun: &DirectionalLight, sky: SkyLight) -> Self {
        Self {
            sun_direction: sun.direction,
            sun_color: sun.color,
            sun_intensity: sun.intensity,
            sky,
        }
    }

    /// The reference sun as a [`DirectionalLight`] (casting shadows).
    pub fn sun(&self) -> DirectionalLight {
        DirectionalLight::new(self.sun_direction)
            .with_color(self.sun_color)
            .with_intensity(self.sun_intensity)
    }
}

/// Where a light's entity position sits relative to its 3D centre.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LightAnchor {
    /// The position is where the light **appears** on the 2D world plane: the centre is
    /// `world_space::from_plane(pos, height)` = (x, y + height, height).
    #[default]
    Screen,
    /// The position is the ground point under the light: the centre is (x, y, height).
    Ground,
}

/// Height of a `PointLight2d` (side component; also replaces a [`SpotLight`]'s own height and
/// anchor when present). Without it a point light sits at
/// `LightingSettings::default_point_height` with the `Screen` anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct LightHeight {
    /// World px above the ground.
    pub height: f32,
    pub anchor: LightAnchor,
}

impl LightHeight {
    /// `height` above the point where the light appears.
    pub fn screen(height: f32) -> Self {
        Self {
            height,
            anchor: LightAnchor::Screen,
        }
    }

    /// `height` above the entity position taken as a ground point.
    pub fn ground(height: f32) -> Self {
        Self {
            height,
            anchor: LightAnchor::Ground,
        }
    }

    /// Lighting-space centre for an entity at plane position `plane_pos`.
    pub fn center(&self, plane_pos: Vec2) -> Vec3 {
        match self.anchor {
            LightAnchor::Screen => world_space::from_plane(plane_pos, self.height),
            LightAnchor::Ground => plane_pos.extend(self.height),
        }
    }
}

/// Halo drawn by `PostLights` for a light whose source is itself visible (a flame, a lamp head,
/// a glowing insect). In the `Lit` tier only these halos are drawn after the grade; surface light
/// comes from `World2d` (planned, ADR-0007 L6). Lights that only illuminate (a window pool) carry
/// no glow.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct LightGlow {
    pub intensity: f32,
    /// World px.
    pub radius: f32,
    /// Radial quantisation steps (`>= 1`).
    pub bands: u32,
}

impl Default for LightGlow {
    fn default() -> Self {
        Self {
            intensity: 0.55,
            radius: 9.0,
            bands: 3,
        }
    }
}

impl LightGlow {
    /// A halo of `radius` world px at `intensity`, 3 bands.
    pub fn new(intensity: f32, radius: f32) -> Self {
        Self {
            intensity,
            radius,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_bands(mut self, bands: u32) -> Self {
        self.bands = bands.max(1);
        self
    }
}

/// Unshadowed cone light (component; lighting v1 casts no shadows from point or spot lights).
/// Its entity position follows the [`LightHeight`] rule with `LightHeight::screen(height)`; a
/// `LightHeight` on the same entity replaces `height` and the anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct SpotLight {
    /// sRGB, like `PointLight2d::color`.
    pub color: Color,
    pub intensity: f32,
    /// World px.
    pub radius: f32,
    /// World px above the ground.
    pub height: f32,
    /// Unit vector the cone points along (lighting space).
    pub direction: Vec3,
    /// Full-intensity half-angle in degrees.
    pub inner_deg: f32,
    /// Zero-intensity half-angle in degrees.
    pub outer_deg: f32,
    /// Radial quantisation steps (`>= 1`).
    pub bands: u32,
}

impl SpotLight {
    /// Intensity 1, height 0, cone 20°/30°, 4 bands.
    pub fn new(color: Color, radius: f32, direction: Vec3) -> Self {
        Self {
            color,
            intensity: 1.0,
            radius,
            height: 0.0,
            direction,
            inner_deg: 20.0,
            outer_deg: 30.0,
            bands: 4,
        }
    }

    #[must_use]
    pub fn with_intensity(mut self, intensity: f32) -> Self {
        self.intensity = intensity;
        self
    }

    #[must_use]
    pub fn with_height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    #[must_use]
    pub fn with_cone(mut self, inner_deg: f32, outer_deg: f32) -> Self {
        self.inner_deg = inner_deg;
        self.outer_deg = outer_deg;
        self
    }

    #[must_use]
    pub fn with_bands(mut self, bands: u32) -> Self {
        self.bands = bands.max(1);
        self
    }
}

/// How a sprite receives light (ADR-0007 §2, §5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LitMode {
    /// Chosen by layer and proxy: see [`LitMode::resolve`].
    #[default]
    Auto,
    /// A flat receiver at `LitSurface::base_height` with an up normal.
    Ground,
    /// An upright card: height from its plane, card normal.
    Card,
    /// Height and normal reconstructed from the sprite's `LightProxy`.
    Proxy,
    /// Lit by `N·L` against an up-facing reference (meshes and normal-mapped art).
    Absolute,
    /// Never lit (ratio 1).
    Unlit,
}

impl LitMode {
    /// The mode actually used. `Auto`: a layer below `ground_layers_below` gives `Ground`, a layer
    /// at or above `unlit_from` gives `Unlit`, otherwise `Proxy` with a proxy and `Card` without.
    /// An explicit `Proxy` without a proxy falls back to `Card`. Never returns `Auto`.
    pub fn resolve(self, layer: RenderLayer, has_proxy: bool, s: &LightingSettings) -> LitMode {
        match self {
            LitMode::Auto if layer < s.ground_layers_below => LitMode::Ground,
            LitMode::Auto if layer >= s.unlit_from => LitMode::Unlit,
            LitMode::Auto | LitMode::Proxy if has_proxy => LitMode::Proxy,
            LitMode::Auto | LitMode::Proxy => LitMode::Card,
            other => other,
        }
    }
}

/// Per-sprite receiver settings (component). A sprite without it behaves as `LitSurface::default()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LitSurface {
    pub mode: LitMode,
    /// Ground height in world px of a `Ground` receiver (raised floors).
    pub base_height: f32,
    /// Lowest visibility of the directional term, `0..=1`, so a shadowed sprite stays readable.
    /// The passthrough test still uses the raw visibility.
    pub readability_floor: f32,
}

impl Default for LitSurface {
    fn default() -> Self {
        Self {
            mode: LitMode::Auto,
            base_height: 0.0,
            readability_floor: 0.0,
        }
    }
}

impl LitSurface {
    pub fn new(mode: LitMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_base_height(mut self, base_height: f32) -> Self {
        self.base_height = base_height;
        self
    }

    #[must_use]
    pub fn with_readability_floor(mut self, floor: f32) -> Self {
        self.readability_floor = floor;
        self
    }
}

/// Half-open rectangle in world px relative to the sprite pivot (the foot), in the unflipped
/// sprite's frame: an offset `(x, y)` is inside iff `min.x <= x < max.x && min.y <= y < max.y`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EmissiveRect {
    pub min: IVec2,
    pub max: IVec2,
}

impl EmissiveRect {
    pub fn new(min: IVec2, max: IVec2) -> Self {
        Self { min, max }
    }

    /// Half-open containment of a world-px offset from the pivot.
    pub fn contains(&self, offset: Vec2) -> bool {
        let (min, max) = (self.min.as_vec2(), self.max.as_vec2());
        min.x <= offset.x && offset.x < max.x && min.y <= offset.y && offset.y < max.y
    }
}

/// Self-lit texels of a sprite (component; ADR-0007 §2).
///
/// On texels inside `rects`, `e = strength × g` with `g` the global light scale
/// (`LookSettings::lights.intensity`, the ADR-0006 [`LightSettings`](crate::LightSettings), not
/// [`LightingSettings`](crate::LightingSettings)); elsewhere `e = 0`.
/// - `tint: None`: the ratio floor `lin = a × max(ratio, e)`.
/// - `tint: Some(c)`: the texel mixes toward `emissive_tint_gain × luma709(a) × tint_u` by
///   `clamp(e, 0, 1)`, with `tint_u` the unit-luma linear decode of `c`'s bytes.
///
/// With `g = 0` (the reference hour) both rules are the identity.
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteEmissive {
    pub rects: Arc<[EmissiveRect]>,
    pub strength: f32,
    /// sRGB; `None` selects the untinted floor rule.
    pub tint: Option<Color>,
    /// World px per texture texel used at spawn (`1.0`), with the same meaning as
    /// `LightProxy::texel_scale`; set both to the same value on a sprite that has both.
    pub texel_scale: f32,
}

impl SpriteEmissive {
    /// Strength 1, no tint, texel scale 1.
    pub fn new(rects: impl Into<Arc<[EmissiveRect]>>) -> Self {
        Self {
            rects: rects.into(),
            strength: 1.0,
            tint: None,
            texel_scale: 1.0,
        }
    }

    #[must_use]
    pub fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    #[must_use]
    pub fn with_tint(mut self, tint: Color) -> Self {
        self.tint = Some(tint);
        self
    }

    #[must_use]
    pub fn with_texel_scale(mut self, texel_scale: f32) -> Self {
        self.texel_scale = texel_scale;
        self
    }

    /// Whether the texture texel at `texel_offset` = `(col, row) − pivot` (texels, unflipped
    /// frame) lies in a rect, after scaling the offset to world px by `texel_scale`. At scale 1
    /// this is the integer test `x0 <= col − px < x1 && y0 <= row − py < y1`.
    pub fn contains_texel(&self, texel_offset: IVec2) -> bool {
        let offset = texel_offset.as_vec2() * self.texel_scale;
        self.rects.iter().any(|r| r.contains(offset))
    }
}

/// Occluder key shared by sprites that form one object (component), e.g. the lower and upper
/// halves of a split tree, so a card texel is never shadowed by its own object (ADR-0007 §5).
///
/// It is an opaque key: the engine maps the keys present in a frame, together with the
/// per-instance ids of sprites without one, to dense 16-bit map ids (planned, ADR-0007 L4), so
/// any `u32` is valid and games never pick raw map ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LightGroup(pub u32);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_height_centres_follow_world_space() {
        let p = Vec2::new(10.0, 20.0);
        assert_eq!(
            LightHeight::screen(6.0).center(p),
            world_space::from_plane(p, 6.0)
        );
        assert_eq!(
            LightHeight::screen(6.0).center(p),
            Vec3::new(10.0, 26.0, 6.0)
        );
        assert_eq!(
            LightHeight::ground(6.0).center(p),
            Vec3::new(10.0, 20.0, 6.0)
        );
        // The screen anchor draws the centre back where the light appears.
        let c = LightHeight::screen(6.0).center(p);
        assert_eq!(world_space::to_plane(c), p);
        assert_eq!(LightAnchor::default(), LightAnchor::Screen);
    }

    #[test]
    fn directional_light_constructors_reuse_world_space() {
        let a = DirectionalLight::from_angles(135.0, 40.0);
        assert_eq!(a.direction, world_space::light_direction(135.0, 40.0));
        assert_eq!(a.color, Vec3::ONE);
        assert_eq!(a.intensity, 1.0);
        assert!(a.shadows);

        let s = DirectionalLight::from_shadow_screen_angle(14.0, 60.0);
        let expected = world_space::from_shadow_screen_angle(14.0, 60.0);
        assert_eq!(
            s.direction.to_array().map(f32::to_bits),
            expected.to_array().map(f32::to_bits)
        );
        assert_eq!(
            s.shadow_offset_per_height(),
            world_space::shadow_offset_per_height(expected)
        );
        let d = s.shadow_offset_per_height().unwrap();
        assert!((d.x - 0.5602).abs() < 1e-3 && (d.y - 0.1397).abs() < 1e-3);

        let below = DirectionalLight::new(Vec3::new(0.0, 0.0, -1.0));
        assert_eq!(below.shadow_offset_per_height(), None);

        let built = DirectionalLight::new(Vec3::Z)
            .with_color(Vec3::new(1.0, 0.5, 2.0))
            .with_intensity(0.25)
            .with_shadows(false);
        assert_eq!(built.color, Vec3::new(1.0, 0.5, 2.0));
        assert_eq!(built.intensity, 0.25);
        assert!(!built.shadows);

        let sky = SkyLight::new(Vec3::splat(0.5), Vec3::splat(0.25));
        let r = LightReference::new(&built, sky);
        assert_eq!(r.sun(), built.with_shadows(true));
        assert_eq!(r.sky, sky);
    }

    #[test]
    fn lit_mode_auto_resolves_by_layer_and_proxy() {
        let s = LightingSettings::default();
        let auto = LitMode::Auto;
        assert_eq!(auto.resolve(RenderLayer::GROUND, true, &s), LitMode::Ground);
        assert_eq!(auto.resolve(RenderLayer(-1), false, &s), LitMode::Ground);
        assert_eq!(auto.resolve(RenderLayer::ACTORS, true, &s), LitMode::Proxy);
        assert_eq!(auto.resolve(RenderLayer::ACTORS, false, &s), LitMode::Card);
        assert_eq!(
            auto.resolve(RenderLayer::OVERHEAD, true, &s),
            LitMode::Proxy
        );
        assert_eq!(auto.resolve(RenderLayer::VFX, true, &s), LitMode::Unlit);
        assert_eq!(auto.resolve(RenderLayer(30), false, &s), LitMode::Unlit);

        assert_eq!(
            LitMode::Proxy.resolve(RenderLayer::GROUND, false, &s),
            LitMode::Card
        );
        assert_eq!(
            LitMode::Proxy.resolve(RenderLayer::VFX, true, &s),
            LitMode::Proxy
        );
        for explicit in [
            LitMode::Ground,
            LitMode::Card,
            LitMode::Absolute,
            LitMode::Unlit,
        ] {
            for layer in [RenderLayer::GROUND, RenderLayer::ACTORS, RenderLayer::VFX] {
                for has_proxy in [false, true] {
                    assert_eq!(explicit.resolve(layer, has_proxy, &s), explicit);
                }
            }
        }

        let custom = LightingSettings {
            ground_layers_below: RenderLayer(-5),
            unlit_from: RenderLayer::OVERHEAD,
            ..LightingSettings::default()
        };
        assert_eq!(auto.resolve(RenderLayer(-5), false, &custom), LitMode::Card);
        assert_eq!(
            auto.resolve(RenderLayer::OVERHEAD, true, &custom),
            LitMode::Unlit
        );
    }

    #[test]
    fn glow_sky_spot_and_surface_defaults() {
        let g = LightGlow::default();
        assert_eq!((g.intensity, g.radius, g.bands), (0.55, 9.0, 3));
        let g2 = LightGlow::new(0.4, 6.0).with_bands(0);
        assert_eq!((g2.intensity, g2.radius, g2.bands), (0.4, 6.0, 1));

        let sky = SkyLight::default();
        assert_eq!(sky.sky, Vec3::ZERO);
        assert_eq!(sky.ground_bounce, Vec3::ZERO);
        assert_eq!(sky.intensity, 1.0);
        assert_eq!(
            SkyLight::new(Vec3::ONE, Vec3::ZERO)
                .with_intensity(2.0)
                .intensity,
            2.0
        );

        let spot = SpotLight::new(Color::WHITE, 40.0, Vec3::NEG_Z)
            .with_intensity(0.5)
            .with_height(12.0)
            .with_cone(10.0, 25.0)
            .with_bands(0);
        assert_eq!(spot.radius, 40.0);
        assert_eq!(spot.intensity, 0.5);
        assert_eq!(spot.height, 12.0);
        assert_eq!((spot.inner_deg, spot.outer_deg), (10.0, 25.0));
        assert_eq!(spot.bands, 1);
        let fresh = SpotLight::new(Color::WHITE, 1.0, Vec3::X);
        assert_eq!(
            (
                fresh.intensity,
                fresh.height,
                fresh.inner_deg,
                fresh.outer_deg,
                fresh.bands
            ),
            (1.0, 0.0, 20.0, 30.0, 4)
        );

        let surface = LitSurface::default();
        assert_eq!(surface.mode, LitMode::Auto);
        assert_eq!(surface.base_height, 0.0);
        assert_eq!(surface.readability_floor, 0.0);
        let actor = LitSurface::new(LitMode::Card)
            .with_base_height(2.0)
            .with_readability_floor(0.15);
        assert_eq!(
            actor,
            LitSurface {
                mode: LitMode::Card,
                base_height: 2.0,
                readability_floor: 0.15
            }
        );
    }

    #[test]
    fn emissive_rects_are_half_open_world_px() {
        let r = EmissiveRect::new(IVec2::new(-3, -10), IVec2::new(2, -4));
        assert!(r.contains(Vec2::new(-3.0, -10.0)));
        assert!(r.contains(Vec2::new(1.5, -4.5)));
        assert!(!r.contains(Vec2::new(2.0, -5.0)));
        assert!(!r.contains(Vec2::new(0.0, -4.0)));
        assert!(!r.contains(Vec2::new(-3.5, -5.0)));

        let e = SpriteEmissive::new(vec![r]);
        assert_eq!(e.strength, 1.0);
        assert_eq!(e.tint, None);
        assert_eq!(e.texel_scale, 1.0);
        // Scale 1: the integer rule x0 <= col - px < x1.
        assert!(e.contains_texel(IVec2::new(-3, -10)));
        assert!(e.contains_texel(IVec2::new(1, -5)));
        assert!(!e.contains_texel(IVec2::new(2, -5)));
        assert!(!e.contains_texel(IVec2::new(1, -4)));
        // Two texels per world px: texel offsets 2..4 map to world px 1.0..2.0.
        let hd = e
            .clone()
            .with_texel_scale(0.5)
            .with_strength(1.5)
            .with_tint(Color::from_rgba8(255, 190, 110, 255));
        assert!(hd.contains_texel(IVec2::new(3, -9)));
        assert!(!hd.contains_texel(IVec2::new(4, -9)));
        assert!(hd.contains_texel(IVec2::new(-6, -20)));
        assert!(!hd.contains_texel(IVec2::new(-7, -20)));
        assert_eq!(hd.strength, 1.5);
        assert!(hd.tint.is_some());
    }
}
