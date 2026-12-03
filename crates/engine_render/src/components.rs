//! ECS components owned by the renderer: [`Camera2d`] and [`Sprite`].

use engine_assets::{Handle, ImageAsset, PaletteAsset};
use engine_core::Color;
use glam::{UVec2, Vec2};

/// 2D pixel-art camera.
///
/// Attach it to an entity (or insert it as a resource). When several entities carry a
/// `Camera2d`, the one with the lowest entity id is used; an entity camera wins over a resource.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera2d {
    /// World-space point (pixels, +Y down) shown at the centre of the view. May be fractional:
    /// the renderer snaps the scene to whole texels and applies the remainder at upscale.
    pub position: Vec2,
    /// Whole-number zoom: one world pixel covers `zoom × zoom` scene texels (`>= 1`, default `1`).
    pub zoom: u32,
}

impl Default for Camera2d {
    fn default() -> Self {
        Self {
            position: Vec2::ZERO,
            zoom: 1,
        }
    }
}

impl Camera2d {
    /// Camera centred on `position` with zoom `1`.
    pub const fn new(position: Vec2) -> Self {
        Self { position, zoom: 1 }
    }

    /// Builder: sets the integer zoom (clamped to `>= 1` when rendering).
    #[must_use]
    pub const fn with_zoom(mut self, zoom: u32) -> Self {
        self.zoom = zoom;
        self
    }
}

/// Source rectangle inside an image, in pixels (an atlas frame).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SpriteRect {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl SpriteRect {
    /// Creates a rectangle from its top-left corner and size.
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Cell `(column, row)` of a uniform grid of `cell_size` cells (fixed-grid sprite sheets).
    pub const fn grid_cell(cell_size: UVec2, column: u32, row: u32) -> Self {
        Self::new(
            column * cell_size.x,
            row * cell_size.y,
            cell_size.x,
            cell_size.y,
        )
    }

    /// Size as a vector.
    pub const fn size(&self) -> UVec2 {
        UVec2::new(self.width, self.height)
    }
}

/// Indexed palette remap for one sprite (ENGINE_REQUESTS #11, ADR-0003 §2 red-channel mode).
///
/// When a [`Sprite`] carries a `SpritePalette`, its `image` is an **index image**: the red
/// channel of every texel is a palette slot (`0..=255`), uploaded once as an `R8Unorm` texture
/// (see [`crate::decode_indexed_png`] for PNG-8 files kept as raw indices). The fragment shader
/// looks the slot up in `palette` at texel `(slot, row)`; the palette texel's alpha is the
/// slot's alpha (slot `0` is usually fully transparent). The sprite's `tint` still multiplies
/// the result.
///
/// The row is per instance, so sprites that share an index image and a palette draw in one
/// batch whatever rows they use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpritePalette {
    /// Palette strip: `colors_per_row` slots wide, one palette per row.
    pub palette: Handle<PaletteAsset>,
    /// Palette row (clamped to the strip's last row on the GPU).
    pub row: u32,
}

impl SpritePalette {
    /// Remap through `row` of `palette`.
    pub fn new(palette: Handle<PaletteAsset>, row: u32) -> Self {
        Self { palette, row }
    }
}

/// A textured quad drawn into the low-resolution scene.
///
/// The entity's `Transform` / `GlobalTransform` places the [`pivot`](Self::pivot) pixel; the
/// sprite's top-left corner is snapped to whole world pixels so art never changes texel phase.
#[derive(Debug, Clone)]
pub struct Sprite {
    /// Straight-alpha `RGBA8` image (raw sRGB bytes, uploaded as `Rgba8Unorm`), or the index
    /// image when [`palette`](Self::palette) is set.
    pub image: Handle<ImageAsset>,
    /// Optional atlas frame; `None` draws the whole image.
    pub source_rect: Option<SpriteRect>,
    /// Mirror horizontally around the pivot.
    pub flip_x: bool,
    /// Mirror vertically around the pivot.
    pub flip_y: bool,
    /// Multiplied with every texel (in the same raw sRGB space as the art). `WHITE` is exact.
    pub tint: Color,
    /// Anchor in pixels from the top-left of the (unflipped) frame. Flipping mirrors the pivot
    /// too, so the pivot pixel stays at the transform position. Default `(0, 0)`.
    pub pivot: Vec2,
    /// Optional indexed palette remap; `None` draws `image` as plain RGBA.
    pub palette: Option<SpritePalette>,
}

impl Sprite {
    /// Whole-image sprite with a top-left pivot and white tint.
    pub fn new(image: Handle<ImageAsset>) -> Self {
        Self {
            image,
            source_rect: None,
            flip_x: false,
            flip_y: false,
            tint: Color::WHITE,
            pivot: Vec2::ZERO,
            palette: None,
        }
    }

    /// Index-image sprite remapped through `row` of `palette` (see [`SpritePalette`]).
    pub fn indexed(
        index_image: Handle<ImageAsset>,
        palette: Handle<PaletteAsset>,
        row: u32,
    ) -> Self {
        Self::new(index_image).with_palette(SpritePalette::new(palette, row))
    }

    /// Builder: draws only `rect` of the image.
    #[must_use]
    pub fn with_source_rect(mut self, rect: SpriteRect) -> Self {
        self.source_rect = Some(rect);
        self
    }

    /// Builder: sets the pivot in pixels from the frame's top-left corner.
    #[must_use]
    pub fn with_pivot(mut self, pivot: Vec2) -> Self {
        self.pivot = pivot;
        self
    }

    /// Builder: sets the tint colour.
    #[must_use]
    pub fn with_tint(mut self, tint: Color) -> Self {
        self.tint = tint;
        self
    }

    /// Builder: draws `image` as an index image remapped through `palette`.
    #[must_use]
    pub fn with_palette(mut self, palette: SpritePalette) -> Self {
        self.palette = Some(palette);
        self
    }

    /// Builder: sets horizontal and vertical flipping.
    #[must_use]
    pub fn with_flip(mut self, flip_x: bool, flip_y: bool) -> Self {
        self.flip_x = flip_x;
        self.flip_y = flip_y;
        self
    }
}

/// Casts a World2d shadow while `LookSettings::shadows` is active. Presence of the component
/// enables it. The silhouette is the current frame cropped to its opaque texels, flipped at the
/// foot line (the pivot row), `length` of its height, sheared by `ShadowSettings::shear_x`. A
/// contact ellipse sits at the foot. Both write one R8 mask with `Max`, so overlaps never darken
/// twice. Shadows land only on draws whose `RenderLayer` is below
/// `ShadowSettings::receivers_below`, never on sprites. Tiles never cast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowCaster {
    /// Shadow rows = max(2, floor(opaque rows above the pivot * length)). `0` = contact only.
    pub length: f32,
    /// Draw the contact ellipse.
    pub contact: bool,
    /// Ellipse width before `ShadowSettings::contact_pad_x`, centred on the pivot. `None` = the
    /// current frame's opaque width and left edge ("bbox width + pad"). Set it on animated
    /// casters, or the ellipse follows each frame's width.
    pub contact_width: Option<f32>,
    /// Ellipse height; `None` = `ShadowSettings::contact_height`. Any height keeps the default
    /// ellipse's centre.
    pub contact_height: Option<f32>,
    /// A texel is in the silhouette when its own alpha (palette alpha for indexed sprites) is
    /// `> alpha_cutoff` (`0.0` = any non-zero alpha). The sprite tint does not change the
    /// silhouette; a caster with `tint.a <= 0` casts nothing.
    pub alpha_cutoff: f32,
}

impl ShadowCaster {
    pub const fn new(length: f32) -> Self {
        Self {
            length,
            contact: true,
            contact_width: None,
            contact_height: None,
            alpha_cutoff: 0.0,
        }
    }
    pub const fn contact_only() -> Self {
        Self::new(0.0)
    }
    #[must_use]
    pub const fn without_contact(mut self) -> Self {
        self.contact = false;
        self
    }
    #[must_use]
    pub const fn with_contact_width(mut self, w: f32) -> Self {
        self.contact_width = Some(w);
        self
    }
    #[must_use]
    pub const fn with_contact_height(mut self, h: f32) -> Self {
        self.contact_height = Some(h);
        self
    }
    #[must_use]
    pub const fn with_alpha_cutoff(mut self, a: f32) -> Self {
        self.alpha_cutoff = a;
        self
    }
}

/// Wind sway for upright foliage. While `LookSettings::wind` is active the sprite is sheared so
/// its top row moves `round(amplitude * sin(..))` whole texels and its pivot row stays put.
/// Needs `pivot.y > 0`, no `flip_y`, and an upright, unrotated transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpriteSway {
    /// Peak horizontal displacement of the top row, world pixels.
    pub amplitude: f32,
}
impl SpriteSway {
    pub const fn new(amplitude: f32) -> Self {
        Self { amplitude }
    }
}

/// 2D point light drawn additively at native resolution by `PostLights`, quantised to `bands`
/// radial steps evaluated per art texel. The entity's world position is the centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointLight2d {
    pub color: Color,
    pub intensity: f32,
    pub radius: f32,
    pub bands: u32,
}
impl PointLight2d {
    pub fn new(color: Color, radius: f32) -> Self {
        Self {
            color,
            intensity: 1.0,
            radius,
            bands: 4,
        }
    }
    #[must_use]
    pub fn with_intensity(mut self, i: f32) -> Self {
        self.intensity = i;
        self
    }
    #[must_use]
    pub fn with_bands(mut self, b: u32) -> Self {
        self.bands = b.max(1);
        self
    }
}
