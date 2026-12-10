#![forbid(unsafe_code)]
//! T-9 example: retained pixel UI, bitmap text and audio in a 640x360 scene.
//!
//! - A stitched-cream dialogue box with a name tab and typewriter text that plays a blip per
//!   character, a location banner, two name / HP badges with level rings, and a five-button
//!   command dock with type-coloured buttons and icon slots.
//! - Everything is procedural: the 9-slice skins, icons, ring frames, a 5x7 pixel font (written
//!   out as a BMFont `.fnt` and parsed back), the backdrop, the sine blips and two looping
//!   music states. The look comes from `ui_audio_theme.json` (a sample `UiTheme`).
//!
//! Controls: arrows / WASD move the focus outline, Z / Enter / Space confirm, X / Esc cancel,
//! M switches the music state (600 ms crossfade), R toggles reduced motion, mouse hover and
//! click work too. "Techniques" damages the opponent, "Catch" plays a stinger, "Team" opens a
//! modal list.
//!
//! Set `UI_AUDIO_CAPTURE=frame.bmp` to save the 90th frame (native only) and exit.
//!
//! Runs natively and on `wasm32-unknown-unknown`.

use engine::assets::{AssetServer, AudioAsset, AudioFormat, AudioLoopMeta, Handle, ImageAsset};
use engine::audio::{
    Audio, AudioPlugin, AudioSettings, Fade, SfxParams, StingerParams, encode_wav,
};
use engine::glam::UVec2;
use engine::input::{InputPlugin, InputState, KeyCode};
use engine::prelude::*;
use engine::render::{Camera2d, RenderFrameStats, RenderPlugin, Sprite};
use engine::text::{BmFont, Font, Fonts, TextPlugin};
use engine::ui::{
    Anchor, Arrange, CommandDock, CommandDockConfig, CommandSpec, DialogueAdvance, DialogueBox,
    DialogueBoxConfig, Dim, Insets, Node, Placement, StatusBadge, StatusBadgeConfig, UiEvent, UiId,
    UiPlugin, UiSettings, UiTheme, UiTree,
};

#[cfg(feature = "i18n")]
#[path = "ui_audio_locales/mod.rs"]
mod ui_audio_locales;

const COMMAND_WIDTH: u32 = if cfg!(feature = "i18n") { 66 } else { 58 };
const DIALOGUE_WIDTH: u32 = if cfg!(feature = "i18n") { 254 } else { 290 };
const INTERNAL: UVec2 = UVec2::new(640, 360);
const THEME_JSON: &str = include_str!("ui_audio_theme.json");
const SAMPLE_RATE: u32 = 44_100;

// ------------------------------------------------------------------ procedural pixel canvas

type Rgba = [u8; 4];

const INK: Rgba = [0x2b, 0x28, 0x36, 255];
const CREAM: Rgba = [0xf6, 0xef, 0xdc, 255];
const STITCH: Rgba = [0xb5, 0x8a, 0x63, 255];
const SHADOW: Rgba = [0x2b, 0x28, 0x36, 0x48];
const WHITE: Rgba = [255, 255, 255, 255];
const CLEAR: Rgba = [0, 0, 0, 0];

struct Canvas {
    width: u32,
    height: u32,
    rgba8: Vec<u8>,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba8: vec![0; (width * height * 4) as usize],
        }
    }

    fn set(&mut self, x: i32, y: i32, c: Rgba) {
        if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
            let i = ((y as u32 * self.width + x as u32) * 4) as usize;
            self.rgba8[i..i + 4].copy_from_slice(&c);
        }
    }

    fn get(&self, x: i32, y: i32) -> Rgba {
        if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
            let i = ((y as u32 * self.width + x as u32) * 4) as usize;
            [
                self.rgba8[i],
                self.rgba8[i + 1],
                self.rgba8[i + 2],
                self.rgba8[i + 3],
            ]
        } else {
            CLEAR
        }
    }

    /// Fills the pixels of the `w x h` cell at `(ox, oy)` whose centre satisfies `inside`.
    fn shape(
        &mut self,
        ox: i32,
        oy: i32,
        w: i32,
        h: i32,
        c: Rgba,
        inside: impl Fn(f32, f32) -> bool,
    ) {
        for y in 0..h {
            for x in 0..w {
                if inside(x as f32 + 0.5, y as f32 + 0.5) {
                    self.set(ox + x, oy + y, c);
                }
            }
        }
    }

    /// Draws a 1 px ink outline around every opaque region inside the cell.
    fn outline(&mut self, ox: i32, oy: i32, w: i32, h: i32) {
        let mut edge = Vec::new();
        for y in oy..oy + h {
            for x in ox..ox + w {
                if self.get(x, y)[3] != 0 {
                    continue;
                }
                let touches = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
                    let (nx, ny) = (x + dx, y + dy);
                    nx >= ox && nx < ox + w && ny >= oy && ny < oy + h && self.get(nx, ny)[3] == 255
                });
                if touches {
                    edge.push((x, y));
                }
            }
        }
        for (x, y) in edge {
            self.set(x, y, INK);
        }
    }

    fn into_image(self) -> ImageAsset {
        ImageAsset {
            width: self.width,
            height: self.height,
            rgba8: self.rgba8,
        }
    }
}

fn hex(c: u32) -> Rgba {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]
}

/// A rounded 1 px ink frame of `w x h` filled with `fill`, with the outermost corner pixels
/// cut (radius 2).
fn rounded_box(c: &mut Canvas, ox: i32, oy: i32, w: i32, h: i32, fill: impl Fn(i32, i32) -> Rgba) {
    for y in 0..h {
        for x in 0..w {
            let edge_x = x == 0 || x == w - 1;
            let edge_y = y == 0 || y == h - 1;
            let near_x = x <= 1 || x >= w - 2;
            let near_y = y <= 1 || y >= h - 2;
            let color = if (edge_x && near_y) || (edge_y && near_x) {
                CLEAR
            } else if edge_x || edge_y || (near_x && near_y) {
                INK
            } else {
                fill(x, y)
            };
            c.set(ox + x, oy + y, color);
        }
    }
}

/// The UI skin atlas: the stitched cream frame, a white tab, white button (normal and
/// pressed, tinted per command by the theme) and a bar track.
fn skin_image() -> ImageAsset {
    let mut c = Canvas::new(80, 26);
    // Stitched cream frame 24x24 + a 2-row drop shadow. The dash period (4 px) divides the
    // 8 px tiled middle, so tiled edges continue the stitching seamlessly.
    rounded_box(&mut c, 0, 0, 24, 24, |_, _| CREAM);
    for t in 3..=20 {
        let dash = (t / 2) % 2 == 0;
        if dash {
            for (x, y) in [(t, 3), (t, 20), (3, t), (20, t)] {
                c.set(x, y, STITCH);
            }
        }
    }
    for x in 2..=22 {
        c.set(x, 24, SHADOW);
    }
    for x in 3..=21 {
        c.set(x, 25, [SHADOW[0], SHADOW[1], SHADOW[2], 0x24]);
    }
    // White tab 16x16 + shadow (tinted mint / tan / leaf by the theme).
    rounded_box(&mut c, 24, 0, 16, 16, |_, y| {
        if y == 1 { WHITE } else { hex(0xf4f4f4) }
    });
    for x in 26..=38 {
        c.set(x, 16, SHADOW);
    }
    // Button 16x18 with a bevel and shadow, and its pressed variant (2 px lower, no bevel).
    rounded_box(&mut c, 40, 0, 16, 18, |_, y| match y {
        1 => WHITE,
        13..=16 => hex(0xc4c0c8),
        _ => hex(0xf2f2f2),
    });
    for x in 42..=54 {
        c.set(x, 18, SHADOW);
    }
    rounded_box(&mut c, 56, 2, 16, 16, |_, y| {
        if y >= 13 {
            hex(0xd8d4dc)
        } else {
            hex(0xe6e6e6)
        }
    });
    // Bar track 8x8.
    rounded_box(&mut c, 72, 0, 8, 8, |_, _| hex(0xe4dcc7));
    c.into_image()
}

/// Level ring frames: 13 frames of 22x22, a dashed blue arc filling clockwise from the top.
fn ring_image() -> ImageAsset {
    let frames = 13;
    let mut c = Canvas::new(22 * frames, 22);
    for f in 0..frames {
        let progress = f as f32 / (frames - 1) as f32;
        for y in 0..22 {
            for x in 0..22 {
                let (dx, dy) = (x as f32 + 0.5 - 11.0, y as f32 + 0.5 - 11.0);
                let r = (dx * dx + dy * dy).sqrt();
                let angle = (dx.atan2(-dy).to_degrees() + 360.0) % 360.0;
                let color = if r < 8.0 {
                    hex(0xfffaf0)
                } else if r < 9.0 {
                    INK
                } else if r < 11.0 {
                    let dash = angle % 30.0 < 21.0;
                    if angle / 360.0 < progress && dash {
                        hex(0x3f9be0)
                    } else if dash {
                        hex(0xd9d3c4)
                    } else {
                        CLEAR
                    }
                } else {
                    CLEAR
                };
                c.set(f as i32 * 22 + x, y, color);
            }
        }
    }
    c.into_image()
}

/// Ten 12x12 icons drawn from simple shapes and outlined in ink.
fn icon_image() -> ImageAsset {
    let mut c = Canvas::new(120, 12);
    let (red, orange, yellow) = (hex(0xe5533d), hex(0xf29a3a), hex(0xffd860));
    let (brown, light, green) = (hex(0x9a5b34), hex(0xd8a06a), hex(0x6cbf4f));
    let circle = |cx: f32, cy: f32, r: f32| {
        move |x: f32, y: f32| (x - cx).powi(2) + (y - cy).powi(2) < r * r
    };
    // fire
    c.shape(0, 0, 12, 12, red, |x, y| {
        circle(6.0, 7.5, 3.6)(x, y) || (y < 7.5 && y > 1.0 && (x - 6.0).abs() < (y - 1.0) * 0.55)
    });
    c.shape(0, 0, 12, 12, orange, circle(6.0, 8.0, 2.4));
    c.shape(0, 0, 12, 12, yellow, circle(6.0, 8.6, 1.3));
    // paw
    let paw = |ox: f32, oy: f32, s: f32| {
        move |x: f32, y: f32| {
            let (x, y) = ((x - ox) / s, (y - oy) / s);
            ((x - 6.0) / 2.7).powi(2) + ((y - 8.0) / 2.2).powi(2) < 1.0
                || circle(3.0, 4.6, 1.3)(x, y)
                || circle(6.0, 3.4, 1.3)(x, y)
                || circle(9.0, 4.6, 1.3)(x, y)
        }
    };
    c.shape(12, 0, 12, 12, brown, paw(0.0, 0.0, 1.0));
    // leaf
    c.shape(24, 0, 12, 12, green, |x, y| {
        let (u, v) = ((x - 6.0 + y - 6.0) / 1.414, (x - 6.0 - (y - 6.0)) / 1.414);
        (u / 4.6).powi(2) + (v / 2.3).powi(2) < 1.0
    });
    c.shape(24, 0, 12, 12, hex(0x3f8a3a), |x, y| {
        let v = (x - 6.0 - (y - 6.0)) / 1.414;
        v.abs() < 0.45 && x > 3.0 && x < 9.5
    });
    // claw marks
    for i in 0..3 {
        let x0 = 4.5 + 2.5 * i as f32;
        c.shape(36, 0, 12, 12, red, move |x, y| {
            let t = (y - 1.5) / 9.0;
            (0.0..=1.0).contains(&t) && (x - (x0 - 3.0 * t)).abs() < 0.75
        });
    }
    // bag
    c.shape(48, 0, 12, 12, brown, |x, y| {
        x > 2.0 && x < 10.0 && y > 4.0 && y < 11.0
    });
    c.shape(48, 0, 12, 12, light, |x, y| {
        x > 3.0 && x < 9.0 && y > 4.5 && y < 6.5
    });
    c.shape(48, 0, 12, 12, brown, |x, y| {
        let r = ((x - 6.0).powi(2) + (y - 4.5).powi(2)).sqrt();
        y < 4.5 && (1.6..2.6).contains(&r)
    });
    // house
    c.shape(60, 0, 12, 12, red, |x, y| {
        y > 1.0 && y < 6.5 && (x - 6.0).abs() < (y - 0.5) * 1.05
    });
    c.shape(60, 0, 12, 12, yellow, |x, y| {
        x > 2.5 && x < 9.5 && y > 6.0 && y < 11.0
    });
    c.shape(60, 0, 12, 12, brown, |x, y| {
        x > 5.0 && x < 7.5 && y > 7.5 && y < 11.0
    });
    // paws (team)
    c.shape(72, 0, 12, 12, orange, paw(-1.0, -1.5, 0.62));
    c.shape(72, 0, 12, 12, orange, paw(4.0, 3.5, 0.62));
    // boot
    c.shape(84, 0, 12, 12, brown, |x, y| {
        (x > 3.0 && x < 7.5 && y > 1.0 && y < 10.5) || (x > 3.0 && x < 10.5 && y > 7.0 && y < 10.5)
    });
    c.shape(84, 0, 12, 12, light, |x, y| {
        x > 3.0 && x < 7.5 && y > 2.0 && y < 3.5
    });
    // next indicator (a small paw)
    c.shape(96, 0, 12, 12, brown, paw(1.5, 1.5, 0.75));
    for ox in (0..108).step_by(12) {
        c.outline(ox, 0, 12, 12);
    }
    // pointer arrow (white, outlined)
    c.shape(108, 0, 12, 12, WHITE, |x, y| {
        (y > 1.0 && y < 9.0 && x > 1.0 && x < 1.0 + (y - 1.0) * 0.7)
            || (x > 3.0 && x < 5.0 && y > 7.0 && y < 11.0)
    });
    c.outline(108, 0, 12, 12);
    c.into_image()
}

/// The backdrop: a dithered sky, hills and a meadow with an arena platform and a creature.
fn backdrop_image() -> ImageAsset {
    let (w, h) = (INTERNAL.x as i32, INTERNAL.y as i32);
    let mut c = Canvas::new(w as u32, h as u32);
    let bayer = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let mix = |a: Rgba, b: Rgba, t: f32, x: i32, y: i32| {
        let threshold = (bayer[(y & 3) as usize][(x & 3) as usize] as f32 + 0.5) / 16.0;
        if t > threshold { b } else { a }
    };
    for y in 0..h {
        for x in 0..w {
            let hill_far =
                150.0 + 18.0 * ((x as f32) * 0.012).sin() + 10.0 * ((x as f32) * 0.031).cos();
            let hill_near = 190.0 + 10.0 * ((x as f32) * 0.02 + 1.0).sin();
            let color = if (y as f32) < hill_far {
                mix(hex(0x6fb2e8), hex(0xbfe3f6), y as f32 / hill_far, x, y)
            } else if (y as f32) < hill_near {
                mix(
                    hex(0x9fd3c3),
                    hex(0x86c4ae),
                    (y as f32 - hill_far) / 40.0,
                    x,
                    y,
                )
            } else {
                let t = (y as f32 - hill_near) / (h as f32 - hill_near);
                let grass = mix(hex(0x93cf6c), hex(0x6eae53), t, x, y);
                let tuft = ((x * 7 + y * 13) % 29 == 0) && y % 3 == 0;
                if tuft { hex(0x5b9a45) } else { grass }
            };
            c.set(x, y, color);
        }
    }
    // Flowers.
    for i in 0..60 {
        let x = (i * 97 + 31) % w;
        let y = 200 + (i * 53) % (h - 205);
        let petal = [hex(0xffffff), hex(0xf7a6c4), hex(0xffd860)][(i % 3) as usize];
        for (dx, dy) in [(0, -1), (-1, 0), (1, 0), (0, 1)] {
            c.set(x + dx, y + dy, petal);
        }
        c.set(x, y, hex(0xf29a3a));
    }
    // Arena platform and a round creature on it.
    let (px, py) = (330.0, 205.0);
    c.shape(0, 0, w, h, hex(0x5e9a46), |x, y| {
        ((x - px) / 74.0).powi(2) + ((y - py - 3.0) / 17.0).powi(2) < 1.0
    });
    c.shape(0, 0, w, h, hex(0xd9c49a), |x, y| {
        ((x - px) / 66.0).powi(2) + ((y - py) / 13.0).powi(2) < 1.0
    });
    let body = |x: f32, y: f32| ((x - px) / 22.0).powi(2) + ((y - py + 26.0) / 20.0).powi(2) < 1.0;
    let ear = |x: f32, y: f32, cx: f32| {
        y > py - 58.0 && y < py - 36.0 && (x - cx).abs() < (y - (py - 58.0)) * 0.45
    };
    c.shape(0, 0, w, h, hex(0xe07a3c), move |x, y| {
        body(x, y) || ear(x, y, px - 12.0) || ear(x, y, px + 12.0)
    });
    c.shape(0, 0, w, h, hex(0xfbe6c8), move |x, y| {
        ((x - px) / 12.0).powi(2) + ((y - py + 20.0) / 9.0).powi(2) < 1.0
    });
    for ex in [px - 7.0, px + 7.0] {
        c.shape(0, 0, w, h, INK, move |x, y| {
            ((x - ex) / 2.0).powi(2) + ((y - py + 28.0) / 2.6).powi(2) < 1.0
        });
    }
    c.outline(250, 140, 160, 90);
    c.into_image()
}

// ------------------------------------------------------------------ procedural pixel font

/// 5-bit rows (bit 4 = leftmost column) for ASCII 33..=126: cap height 7, descenders in rows
/// 7 and 8. Each glyph is cropped to its used columns, so the font is proportional.
const GLYPHS: [[u8; 9]; 94] = [
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x00, 0x10, 0, 0], // !
    [0x14, 0x14, 0, 0, 0, 0, 0, 0, 0],                // "
    [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A, 0, 0], // #
    [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04, 0, 0], // $
    [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03, 0, 0], // %
    [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D, 0, 0], // &
    [0x10, 0x10, 0, 0, 0, 0, 0, 0, 0],                // '
    [0x08, 0x10, 0x10, 0x10, 0x10, 0x10, 0x08, 0, 0], // (
    [0x10, 0x08, 0x08, 0x08, 0x08, 0x08, 0x10, 0, 0], // )
    [0x00, 0x04, 0x15, 0x0E, 0x15, 0x04, 0x00, 0, 0], // *
    [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00, 0, 0], // +
    [0, 0, 0, 0, 0, 0, 0x08, 0x08, 0x10],             // ,
    [0, 0, 0, 0x1E, 0, 0, 0, 0, 0],                   // -
    [0, 0, 0, 0, 0, 0, 0x10, 0, 0],                   // .
    [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10, 0, 0], // /
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E, 0, 0], // 0
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E, 0, 0], // 1
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F, 0, 0], // 2
    [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E, 0, 0], // 3
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02, 0, 0], // 4
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E, 0, 0], // 5
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E, 0, 0], // 6
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08, 0, 0], // 7
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E, 0, 0], // 8
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C, 0, 0], // 9
    [0, 0, 0x10, 0, 0, 0x10, 0, 0, 0],                // :
    [0, 0, 0x08, 0, 0, 0x08, 0x08, 0x10, 0],          // ;
    [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02, 0, 0], // <
    [0, 0, 0x1F, 0, 0x1F, 0, 0, 0, 0],                // =
    [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08, 0, 0], // >
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04, 0, 0], // ?
    [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E, 0, 0], // @
    [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11, 0, 0], // A
    [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E, 0, 0], // B
    [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E, 0, 0], // C
    [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E, 0, 0], // D
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F, 0, 0], // E
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10, 0, 0], // F
    [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F, 0, 0], // G
    [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11, 0, 0], // H
    [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E, 0, 0], // I
    [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C, 0, 0], // J
    [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11, 0, 0], // K
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F, 0, 0], // L
    [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11, 0, 0], // M
    [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0, 0], // N
    [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E, 0, 0], // O
    [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10, 0, 0], // P
    [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D, 0, 0], // Q
    [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11, 0, 0], // R
    [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E, 0, 0], // S
    [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0, 0], // T
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E, 0, 0], // U
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04, 0, 0], // V
    [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11, 0, 0], // W
    [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11, 0, 0], // X
    [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04, 0, 0], // Y
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F, 0, 0], // Z
    [0x18, 0x10, 0x10, 0x10, 0x10, 0x10, 0x18, 0, 0], // [
    [0x10, 0x10, 0x08, 0x04, 0x02, 0x01, 0x01, 0, 0], // backslash
    [0x18, 0x08, 0x08, 0x08, 0x08, 0x08, 0x18, 0, 0], // ]
    [0x04, 0x0A, 0x11, 0, 0, 0, 0, 0, 0],             // ^
    [0, 0, 0, 0, 0, 0, 0x1F, 0, 0],                   // _
    [0x10, 0x08, 0, 0, 0, 0, 0, 0, 0],                // `
    [0, 0, 0x0E, 0x01, 0x0F, 0x11, 0x0F, 0, 0],       // a
    [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x1E, 0, 0], // b
    [0, 0, 0x0E, 0x10, 0x10, 0x10, 0x0E, 0, 0],       // c
    [0x01, 0x01, 0x0F, 0x11, 0x11, 0x11, 0x0F, 0, 0], // d
    [0, 0, 0x0E, 0x11, 0x1F, 0x10, 0x0E, 0, 0],       // e
    [0x06, 0x08, 0x1C, 0x08, 0x08, 0x08, 0x08, 0, 0], // f
    [0, 0, 0x0F, 0x11, 0x11, 0x11, 0x0F, 0x01, 0x0E], // g
    [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x11, 0, 0], // h
    [0x10, 0, 0x10, 0x10, 0x10, 0x10, 0x10, 0, 0],    // i
    [0x02, 0, 0x06, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C], // j
    [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12, 0, 0], // k
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x08, 0, 0], // l
    [0, 0, 0x1A, 0x15, 0x15, 0x15, 0x15, 0, 0],       // m
    [0, 0, 0x1E, 0x11, 0x11, 0x11, 0x11, 0, 0],       // n
    [0, 0, 0x0E, 0x11, 0x11, 0x11, 0x0E, 0, 0],       // o
    [0, 0, 0x1E, 0x11, 0x11, 0x11, 0x1E, 0x10, 0x10], // p
    [0, 0, 0x0F, 0x11, 0x11, 0x11, 0x0F, 0x01, 0x01], // q
    [0, 0, 0x16, 0x19, 0x10, 0x10, 0x10, 0, 0],       // r
    [0, 0, 0x0F, 0x10, 0x0E, 0x01, 0x1E, 0, 0],       // s
    [0x08, 0x08, 0x1C, 0x08, 0x08, 0x08, 0x06, 0, 0], // t
    [0, 0, 0x11, 0x11, 0x11, 0x11, 0x0F, 0, 0],       // u
    [0, 0, 0x11, 0x11, 0x11, 0x0A, 0x04, 0, 0],       // v
    [0, 0, 0x11, 0x15, 0x15, 0x15, 0x0A, 0, 0],       // w
    [0, 0, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0, 0],       // x
    [0, 0, 0x11, 0x11, 0x11, 0x11, 0x0F, 0x01, 0x0E], // y
    [0, 0, 0x1F, 0x02, 0x04, 0x08, 0x1F, 0, 0],       // z
    [0x06, 0x08, 0x08, 0x10, 0x08, 0x08, 0x06, 0, 0], // {
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0, 0], // |
    [0x0C, 0x02, 0x02, 0x01, 0x02, 0x02, 0x0C, 0, 0], // }
    [0, 0, 0x08, 0x15, 0x02, 0, 0, 0, 0],             // ~
];

/// Draws the glyph table into a page image (white pixels; `bold` smears one pixel right) and
/// writes the matching AngelCode BMFont text, which the engine then parses like any `.fnt`.
fn pixel_font(bold: bool) -> (ImageAsset, String) {
    let cell = UVec2::new(if bold { 7 } else { 6 }, 10);
    let columns = 16;
    let glyphs: Vec<(u32, [u8; 9])> = (33..).zip(GLYPHS.iter().copied()).collect();
    // Use the same bitmap face for the pseudolocale; every stretched vowel has an accent.
    #[cfg(feature = "i18n")]
    let mut glyphs = glyphs;
    #[cfg(feature = "i18n")]
    for (ch, base, accent) in [
        ('á', 'a', 2),
        ('ë', 'e', 10),
        ('ï', 'i', 10),
        ('ô', 'o', 4),
        ('ü', 'u', 10),
        ('［', '[', 0),
        ('］', ']', 0),
    ] {
        let mut rows = GLYPHS[base as usize - 33];
        if accent != 0 {
            rows[0] = accent;
        }
        glyphs.push((ch as u32, rows));
    }
    let mut page = Canvas::new(
        cell.x * columns,
        cell.y * (glyphs.len() as u32).div_ceil(columns),
    );
    let name = if bold { "pixel_bold" } else { "pixel" };
    let mut fnt = format!(
        "info face=\"{name}\" size=9 bold={} italic=0 charset=\"\" unicode=1 stretchH=100 smooth=0 aa=1 padding=0,0,0,0 spacing=1,1 outline=0\n\
         common lineHeight=11 base=8 scaleW={} scaleH={} pages=1 packed=0\n\
         page id=0 file=\"{name}_0.png\"\n\
         chars count={}\n\
         char id=32 x=0 y=0 width=0 height=0 xoffset=0 yoffset=0 xadvance=3 page=0 chnl=15\n",
        u8::from(bold),
        page.width,
        page.height,
        glyphs.len() + 1
    );
    for (i, (id, rows)) in glyphs.iter().enumerate() {
        let (cx, cy) = ((i as u32 % columns) * cell.x, (i as u32 / columns) * cell.y);
        let used: u8 = rows.iter().fold(0, |a, r| a | r);
        let left = (0..5).find(|b| used & (0x10 >> b) != 0).unwrap_or(0);
        let right = (0..5).rev().find(|b| used & (0x10 >> b) != 0).unwrap_or(0);
        let width = right - left + 1 + u32::from(bold);
        for (y, row) in rows.iter().enumerate() {
            for b in left..=right {
                if row & (0x10 >> b) != 0 {
                    let x = (cx + b - left) as i32;
                    page.set(x, (cy + y as u32) as i32, WHITE);
                    if bold {
                        page.set(x + 1, (cy + y as u32) as i32, WHITE);
                    }
                }
            }
        }
        fnt.push_str(&format!(
            "char id={id} x={cx} y={cy} width={width} height=9 xoffset=0 yoffset=1 xadvance={} page=0 chnl=15\n",
            width + 1
        ));
    }
    fnt.push_str("kernings count=3\nkerning first=84 second=111 amount=-1\nkerning first=89 second=111 amount=-1\nkerning first=80 second=46 amount=-1\n");
    (page.into_image(), fnt)
}

// ------------------------------------------------------------------ procedural audio

fn wav_asset(name: &str, samples: &[f32], loop_meta: Option<AudioLoopMeta>) -> AudioAsset {
    AudioAsset {
        path: format!("procedural/{name}.wav"),
        format: AudioFormat::Wav,
        bytes: encode_wav(samples, 1, SAMPLE_RATE),
        loop_meta,
    }
}

/// A short sine blip with a fast attack and exponential decay.
fn blip(freq: f32, secs: f32, volume: f32) -> Vec<f32> {
    let n = (secs * SAMPLE_RATE as f32) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let env = (t / 0.003).min(1.0) * (-t * 6.0 / secs).exp();
            (t * freq * std::f32::consts::TAU).sin() * env * volume
        })
        .collect()
}

fn note_freq(semitones_from_a4: i32) -> f32 {
    440.0 * 2f32.powf(semitones_from_a4 as f32 / 12.0)
}

/// A seamless music loop: `steps` notes per bar of an arpeggio over a bass line, triangle
/// waves with soft envelopes. Returns the samples and sample-exact loop points.
fn music_loop(
    melody: &[i32],
    bass: &[i32],
    step_secs: f32,
    volume: f32,
) -> (Vec<f32>, AudioLoopMeta) {
    let step = (step_secs * SAMPLE_RATE as f32) as usize;
    let len = step * melody.len();
    let mut out = vec![0.0f32; len];
    let tri = |phase: f32| 4.0 * (phase - (phase + 0.5).floor()).abs() - 1.0;
    for (i, semis) in melody.iter().enumerate() {
        let freq = note_freq(*semis);
        let bass_freq = note_freq(bass[i * bass.len() / melody.len()]);
        for k in 0..step {
            let t = k as f32 / SAMPLE_RATE as f32;
            let env = (t / 0.01).min(1.0) * (1.0 - k as f32 / step as f32).powf(1.5);
            let global = (i * step + k) as f32 / SAMPLE_RATE as f32;
            let lead = tri(global * freq) * env * 0.55;
            let low = (global * bass_freq * std::f32::consts::TAU).sin() * 0.35;
            out[i * step + k] = (lead + low) * volume;
        }
    }
    let meta = AudioLoopMeta {
        loop_start_samples: Some(0),
        loop_end_samples: Some(len as u64),
        ..AudioLoopMeta::default()
    };
    (out, meta)
}

fn fanfare() -> Vec<f32> {
    let mut out = Vec::new();
    for (semis, secs) in [(3, 0.12), (7, 0.12), (10, 0.12), (15, 0.45)] {
        out.extend(blip(note_freq(semis), secs, 0.5));
    }
    out
}

// ------------------------------------------------------------------ the demo

struct Sounds {
    blip: Handle<AudioAsset>,
    tick: Handle<AudioAsset>,
    confirm: Handle<AudioAsset>,
    stinger: Handle<AudioAsset>,
}

struct Demo {
    dialogue: DialogueBox,
    dock: CommandDock,
    enemy: StatusBadge,
    player: StatusBadge,
    team_modal: UiId,
    team_buttons: Vec<UiId>,
    sounds: Sounds,
    enemy_hp: u32,
    battle_music: bool,
    blips: u32,
    #[cfg(feature = "i18n")]
    replies: [engine::text::i18n::Message; 5],
}

const LINES: [(&str, &str); 5] = [
    (
        "Pip",
        "Pip's ember tip flickers. [c=red]Techniques[/c] lands a spark on Sootkit!",
    ),
    (
        "Pip",
        "You rummage through the pack... a [c=teal]Willow Berry[/c] and some string.",
    ),
    ("Nana Wren", "A catch-house! Gently now, it's watching you."),
    ("Nana Wren", "Your team is resting under the Great Willow."),
    (
        "Nana Wren",
        "Running already? The meadow will still be here tomorrow.",
    ),
];

fn setup(world: &mut World, res: &mut Resources) {
    let Some(mut assets) = res.remove::<AssetServer>() else {
        log::error!("ui_audio: AssetPlugin is required");
        return;
    };

    // Fonts: generated BMFont text parsed by engine_text.
    let mut fonts = res.remove::<Fonts>().unwrap_or_default();
    for bold in [false, true] {
        let (page, fnt) = pixel_font(bold);
        let metrics = BmFont::parse(&fnt).expect("generated .fnt parses");
        let page = assets.insert(page);
        fonts.insert(
            if bold { "pixel_bold" } else { "pixel" },
            Font::new(metrics, vec![page]),
        );
    }

    // Theme from JSON plus procedural images.
    let mut theme = UiTheme::from_json(THEME_JSON).expect("sample theme parses");
    theme.set_image("skin", assets.insert(skin_image()));
    theme.set_image("rings", assets.insert(ring_image()));
    theme.set_image("icons", assets.insert(icon_image()));
    theme.prepare(&mut assets, Some(&mut fonts));

    // Backdrop and camera.
    let backdrop = assets.insert(backdrop_image());
    world.spawn((
        Sprite::new(backdrop),
        Transform::from_xy(0.0, 0.0),
        RenderLayer::GROUND,
    ));
    world.spawn((Camera2d::new(INTERNAL.as_vec2() * 0.5),));

    // Sounds.
    let sounds = Sounds {
        blip: assets.insert(wav_asset("blip", &blip(880.0, 0.035, 0.4), None)),
        tick: assets.insert(wav_asset("tick", &blip(1320.0, 0.025, 0.3), None)),
        confirm: assets.insert(wav_asset(
            "confirm",
            &[blip(660.0, 0.05, 0.4), blip(990.0, 0.08, 0.4)].concat(),
            None,
        )),
        stinger: assets.insert(wav_asset("stinger", &fanfare(), None)),
    };
    let (calm, calm_loop) = music_loop(
        &[-9, -5, -2, 3, -2, -5, -9, -5, -7, -3, 0, 5, 0, -3, -7, -3],
        &[-21, -21, -26, -26],
        0.2,
        0.35,
    );
    let (battle, battle_loop) = music_loop(
        &[0, 3, 7, 12, 7, 3, 0, 3, -2, 2, 5, 10, 5, 2, -2, 2],
        &[-24, -24, -26, -26],
        0.13,
        0.35,
    );
    let calm = assets.insert(wav_asset("calm", &calm, Some(calm_loop)));
    let battle = assets.insert(wav_asset("battle", &battle, Some(battle_loop)));
    if let Some(audio) = res.get_mut::<Audio>() {
        audio.define_music_state("calm", calm);
        audio.define_music_state("battle", battle);
        audio.set_music("calm", Fade::NONE);
    }

    // The UI.
    let mut tree = res.remove::<UiTree>().unwrap_or_default();
    let (_place, _region) = build_banner(&mut tree);
    #[cfg(feature = "i18n")]
    let messages = ui_audio_locales::menu();
    #[cfg(feature = "i18n")]
    {
        res.insert(ui_audio_locales::catalog());
        tree.set_message(_place, messages.place);
        tree.set_message(_region, messages.region);
    }
    let enemy = StatusBadge::build(
        &mut tree,
        None,
        &StatusBadgeConfig {
            placement: Placement::new(Anchor::TopRight, 156, 60)
                .with_margin(Insets::new(0, 20, 10, 0)),
            tab_style: "creature_tab".into(),
            accent_style: Some("accent_red".into()),
            icons: vec!["fire".into(), "paw".into()],
            ..StatusBadgeConfig::default()
        },
    );
    enemy.set_name(&mut tree, "Sootkit");
    enemy.set_hp_percent(&mut tree, 18, 25);
    enemy.set_level(&mut tree, 4, 7.0, 12.0);
    let player = StatusBadge::build(
        &mut tree,
        None,
        &StatusBadgeConfig {
            placement: Placement::new(Anchor::TopRight, 156, 60)
                .with_margin(Insets::new(0, 100, 10, 0)),
            tab_style: "creature_tab".into(),
            accent_style: Some("accent_red".into()),
            icons: vec!["fire".into(), "paw".into()],
            ..StatusBadgeConfig::default()
        },
    );
    player.set_name(&mut tree, "Pip");
    player.set_hp(&mut tree, 18, 22);
    player.set_level(&mut tree, 5, 10.0, 12.0);

    let dialogue = DialogueBox::build(
        &mut tree,
        None,
        &DialogueBoxConfig {
            placement: Placement::new(Anchor::BottomLeft, DIALOGUE_WIDTH, 62)
                .with_margin(Insets::all(8)),
            accent_style: Some("accent_purple".into()),
            next_icon: Some("next".into()),
            tab_offset: engine::glam::IVec2::new(14, -13),
            typewriter: engine::text::TypewriterConfig {
                chars_per_second: 32.0,
                punctuation_pause: 0.15,
                ..Default::default()
            },
            ..DialogueBoxConfig::default()
        },
    );
    dialogue.set_speaker(&mut tree, Some("Nana Wren"));
    dialogue.set_text(
        &mut tree,
        "The Great Willow's swaying again... something's waking up! Pick a command.",
    );

    let dock = CommandDock::build(
        &mut tree,
        None,
        &CommandDockConfig {
            placement: Placement {
                anchor: Anchor::BottomRight,
                size: None,
                offset: engine::glam::IVec2::ZERO,
                margin: Insets::all(8),
            },
            commands: vec![
                CommandSpec::new("Techniques", "cmd_techniques", "claw"),
                CommandSpec::new("Pack", "cmd_pack", "bag"),
                CommandSpec::new("Catch", "cmd_catch", "house"),
                CommandSpec::new("Team", "cmd_team", "paws"),
                CommandSpec::new("Flee", "cmd_flee", "boot"),
            ],
            button_size: UVec2::new(COMMAND_WIDTH, 38),
            gap: 4,
            tab_text: Some("Pip's turn".into()),
            tab_icon: Some("leaf".into()),
            ..CommandDockConfig::default()
        },
    );

    #[cfg(feature = "i18n")]
    {
        dialogue.set_message(&mut tree, messages.welcome);
        for (label, message) in dock.labels.iter().zip(messages.commands) {
            tree.set_message(*label, message);
        }
        if let Some(tab) = dock.tab_label {
            tree.set_message(tab, messages.turn);
        }
    }

    // A modal list for "Team".
    let team_modal = tree.add_root(
        Node::panel("modal")
            .anchor(Anchor::Center)
            .size_px(170, 96)
            .arrange(Arrange::Column { gap: 4 })
            .visible(false),
    );
    let _title = tree.add(Some(team_modal), Node::label("Your team", "title"));
    #[cfg(feature = "i18n")]
    tree.set_message(_title, messages.title);
    let team_buttons = ["Pip  Lv 5", "Sootkit  Lv 4", "Back"]
        .iter()
        .map(|text| {
            let b = tree.add(
                Some(team_modal),
                Node::button("list")
                    .size(Dim::Fill, Dim::Px(18))
                    .arrange(Arrange::Row { gap: 0 }),
            );
            let _label = tree.add(Some(b), Node::label(*text, "body").anchor(Anchor::Left));
            #[cfg(feature = "i18n")]
            if *text == "Back" {
                tree.set_message(_label, messages.back.clone());
            }
            b
        })
        .collect();

    res.insert(tree);
    res.insert(theme);
    res.insert(fonts);
    res.insert(assets);
    res.insert(Demo {
        dialogue,
        dock,
        enemy,
        player,
        team_modal,
        team_buttons,
        sounds,
        enemy_hp: 18,
        battle_music: false,
        blips: 0,
        #[cfg(feature = "i18n")]
        replies: messages.replies,
    });
    log::info!(
        "ui_audio: arrows/WASD move, Z/Enter confirm, X/Esc cancel, M music, R reduced motion"
    );
}

fn build_banner(tree: &mut UiTree) -> (UiId, UiId) {
    let banner = tree.add_root(
        Node::panel("banner")
            .anchor(Anchor::TopLeft)
            .margin(Insets::all(8))
            .arrange(Arrange::Row { gap: 6 }),
    );
    tree.add(
        Some(banner),
        Node::panel("accent_green").size(Dim::Px(3), Dim::Fill),
    );
    tree.add(Some(banner), Node::icon("leaf").anchor(Anchor::Left));
    let text = tree.add(
        Some(banner),
        Node::container().arrange(Arrange::Column { gap: 1 }),
    );
    let place = tree.add(Some(text), Node::label("Willowstep", "title"));
    let region = tree.add(
        Some(text),
        Node::label("THE GREAT WILLOW GREEN", "subtitle"),
    );
    (place, region)
}

/// Reacts to UI events after `UiPlugin` updated the tree this frame.
fn demo_system() -> impl FnMut(&mut World, &mut Resources) {
    let mut reader = EventReader::<UiEvent>::default();
    move |_world, res| {
        #[cfg(feature = "i18n")]
        ui_audio_locales::input(res);
        let events: Vec<UiEvent> = res
            .events::<UiEvent>()
            .map(|e| reader.read(e).cloned().collect())
            .unwrap_or_default();
        let keys = res
            .get::<InputState>()
            .map(|i| {
                (
                    i.key_just_pressed(KeyCode::KeyM),
                    i.key_just_pressed(KeyCode::KeyR),
                )
            })
            .unwrap_or_default();
        let (Some(mut demo), Some(mut tree), Some(mut audio)) = (
            res.remove::<Demo>(),
            res.remove::<UiTree>(),
            res.remove::<Audio>(),
        ) else {
            return;
        };
        if keys.0 {
            demo.battle_music = !demo.battle_music;
            let state = if demo.battle_music { "battle" } else { "calm" };
            audio.set_music(state, Fade::DEFAULT);
            log::info!("ui_audio: music -> {state}");
        }
        if keys.1
            && let Some(settings) = res.get_mut::<UiSettings>()
        {
            settings.reduced_motion = !settings.reduced_motion;
            log::info!("ui_audio: reduced motion {}", settings.reduced_motion);
        }
        for event in events {
            handle_event(&event, &mut demo, &mut tree, &mut audio);
        }
        demo.dialogue.sync(&mut tree);
        res.insert(audio);
        res.insert(tree);
        res.insert(demo);
    }
}

fn handle_event(event: &UiEvent, demo: &mut Demo, tree: &mut UiTree, audio: &mut Audio) {
    match *event {
        UiEvent::TypewriterChar { node, ch, .. } if node == demo.dialogue.body => {
            if !ch.is_whitespace() {
                demo.blips += 1;
                if demo.blips % 2 == 1 {
                    audio.play_sfx(
                        &demo.sounds.blip,
                        SfxParams {
                            volume: 0.5,
                            pitch_variation: 0.6,
                            max_polyphony: 3,
                            ..SfxParams::default()
                        },
                    );
                }
            }
        }
        UiEvent::FocusChanged {
            to: Some(_),
            from: Some(_),
        } => {
            audio.play_sfx(
                &demo.sounds.tick,
                SfxParams {
                    volume: 0.4,
                    ..SfxParams::default()
                },
            );
        }
        UiEvent::Activated(id) => {
            audio.play_sfx(
                &demo.sounds.confirm,
                SfxParams {
                    volume: 0.5,
                    ..SfxParams::default()
                },
            );
            if let Some(i) = demo.team_buttons.iter().position(|b| *b == id) {
                if i == 2 {
                    tree.pop_modal();
                    tree.set_visible(demo.team_modal, false);
                }
                return;
            }
            let Some(index) = demo.dock.index_of(id) else {
                return;
            };
            if demo.dialogue.advance(tree) == DialogueAdvance::Revealed {
                return; // the first press only finishes the current line
            }
            let (speaker, _line) = LINES[index];
            demo.dialogue.set_speaker(tree, Some(speaker));
            #[cfg(not(feature = "i18n"))]
            demo.dialogue.set_text(tree, _line);
            #[cfg(feature = "i18n")]
            demo.dialogue.set_message(tree, demo.replies[index].clone());
            match index {
                0 => {
                    demo.enemy_hp = demo.enemy_hp.saturating_sub(4);
                    demo.enemy.set_hp_percent(tree, demo.enemy_hp, 25);
                    demo.player.set_level(tree, 5, 11.0, 12.0);
                }
                2 => audio.play_stinger(&demo.sounds.stinger, StingerParams::default()),
                3 => {
                    tree.set_visible(demo.team_modal, true);
                    tree.push_modal(demo.team_modal);
                }
                _ => {}
            }
        }
        UiEvent::Cancelled { modal: Some(modal) } if modal == demo.team_modal => {
            tree.pop_modal();
            tree.set_visible(demo.team_modal, false);
        }
        _ => {}
    }
}

/// Native-only: renders frame `at_frame` into an offscreen texture, saves it as a BMP and
/// exits (for screenshots and CI artefacts).
#[cfg(not(target_arch = "wasm32"))]
fn capture_system(
    path: String,
    at_frame: u64,
) -> impl FnMut(&Resources, &Resources, &mut Resources) {
    use engine::render::{ExternalTarget, Renderer, read_texture_rgba8, wgpu};
    let mut frame = 0u64;
    move |render_world, res, render_res| {
        frame += 1;
        if frame != at_frame {
            return;
        }
        let Some(renderer) = render_res.get_mut::<Renderer>() else {
            return;
        };
        // Same size as the window, so the UI keeps the canvas it was laid out for.
        let size = res
            .get::<WindowResource>()
            .map_or(UVec2::new(1280, 720), |w| w.physical_size);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = renderer
            .gpu()
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("ui_audio_capture"),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
        let target = ExternalTarget {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            size,
            format,
        };
        renderer.render_to_external(render_world, res, &target);
        match read_texture_rgba8(renderer.gpu(), &texture) {
            Ok(rgba) => match std::fs::write(&path, bmp(size, &rgba)) {
                Ok(()) => log::info!("ui_audio: saved {path}"),
                Err(e) => log::error!("ui_audio: cannot write {path}: {e}"),
            },
            Err(e) => log::error!("ui_audio: readback failed: {e}"),
        }
        std::process::exit(0);
    }
}

/// A 24-bit bottom-up BMP.
#[cfg(not(target_arch = "wasm32"))]
fn bmp(size: UVec2, rgba: &[u8]) -> Vec<u8> {
    let row = (size.x * 3).div_ceil(4) * 4;
    let data = row * size.y;
    let mut out = Vec::with_capacity(54 + data as usize);
    out.extend_from_slice(b"BM");
    for v in [54 + data, 0, 54, 40] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(size.x as i32).to_le_bytes());
    out.extend_from_slice(&(size.y as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, data, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..size.y).rev() {
        let start = out.len();
        for x in 0..size.x {
            let i = ((y * size.x + x) * 4) as usize;
            out.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i]]);
        }
        out.resize(start + row as usize, 0);
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_example_flags() -> (bool, Option<String>) {
    let mut muted = ["KEEPKIN_MUTE", "PATINA_MUTE"]
        .iter()
        .any(|k| std::env::var(k).is_ok_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes")));
    let mut capture = std::env::var("UI_AUDIO_CAPTURE")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mute" | "--silent" => muted = true,
            "--capture" => {
                if let Some(p) = args.next() {
                    capture = Some(p);
                }
            }
            _ => {}
        }
    }
    if capture.is_some() {
        muted = true;
    }
    (muted, capture)
}

pub fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    let (muted, capture_path) = parse_example_flags();
    #[cfg(target_arch = "wasm32")]
    let muted = false;

    let mut app = App::new(AppConfig {
        title: "Patina T-9 — UI, text and audio".to_owned(),
        viewport: ViewportConfig {
            internal_size: INTERNAL,
            scaling_mode: ScalingMode::Letterbox,
            clear_color: Color::from_hex("#1c1a26").unwrap(),
            ..ViewportConfig::default()
        },
        ..AppConfig::default()
    });

    app.add_plugin(HierarchyPlugin)
        .add_plugin(PlatformPlugin {
            window: WindowConfig {
                initial_size: UVec2::new(1280, 720),
                ..WindowConfig::default()
            },
        })
        .add_plugin(AssetPlugin::default())
        .add_plugin(InputPlugin)
        .add_plugin(RenderPlugin::default())
        .add_plugin(TextPlugin)
        .add_plugin(UiPlugin)
        .add_plugin(AudioPlugin {
            settings: AudioSettings {
                enabled: !muted,
                ..AudioSettings::default()
            },
        });

    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::Update, demo_system());

    let mut frame: u64 = 0;
    app.add_render_system(move |_render_world, res, render_res| {
        frame += 1;
        if frame.is_multiple_of(180)
            && let Some(stats) = render_res.get::<RenderFrameStats>()
            && stats.rendered
        {
            let voices = res.get::<Audio>().map_or(0, Audio::active_voices);
            let status = res.get::<Audio>().map(|a| format!("{:?}", a.status()));
            log::info!(
                "{:?}: {}x{} at x{}, {} UI quads in {} batches, {} draw calls, audio {} ({voices} voices)",
                stats.backend,
                stats.logical_size.x,
                stats.logical_size.y,
                stats.scale,
                stats.ui.drawn,
                stats.ui.batches,
                stats.draw_calls,
                status.unwrap_or_default(),
            );
        }
    });

    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = capture_path {
        app.add_render_system(capture_system(path, 90));
    }

    app.run();
}
