//! Drawing destruction with the destructible's own art: each piece is the crop of the
//! destructible's still frame where the piece stood when the structure was whole, posed where
//! the solver has it. Games draw these crops as sprites. Studio's Play view and MCP's
//! `capture` draw the same [`ArtQuad`]s (Studio as textured quads, MCP with [`rasterize`]),
//! with stressed pieces tinted red so the stress cue stays readable. Drawing never feeds the
//! simulation.
use crate::{DrawBody, SideView2d, issue};
use engine_destruction::{Issue, PieceId, StructureId};

/// Most pixels on one side of destructible art: a policy cap.
pub const MAX_ART_SIDE: u32 = 4096;

/// A destructible's still frame: straight-alpha RGBA8, and the pixel (from its top-left)
/// that sits at the entity's position.
#[derive(Debug, Clone, PartialEq)]
pub struct Art {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
    pub pivot: [f32; 2],
    /// FNV-1a of the size and pixels, so a renderer can cache an upload.
    pub digest: u64,
}

impl Art {
    /// Check and wrap a frame. Refuses an empty or oversized frame, a byte count that is not
    /// `width * height * 4`, or a non-finite pivot (`destruction.bad_art`).
    pub fn new(width: u32, height: u32, rgba8: Vec<u8>, pivot: [f32; 2]) -> Result<Self, Issue> {
        let bad = |expected: &str, got: String| {
            issue(
                "destruction.bad_art",
                "art".into(),
                expected,
                got,
                "Give the destructible a sprite whose frame is 1 to 4096 pixels a side.",
            )
        };
        if !(1..=MAX_ART_SIDE).contains(&width) || !(1..=MAX_ART_SIDE).contains(&height) {
            return Err(bad(
                "1 to 4096 pixels a side",
                format!("{width} by {height}"),
            ));
        }
        let want = u64::from(width) * u64::from(height) * 4;
        if u64::try_from(rgba8.len()).ok() != Some(want) {
            return Err(bad(&format!("{want} RGBA8 bytes"), rgba8.len().to_string()));
        }
        if !pivot.iter().all(|v| v.is_finite()) {
            return Err(bad("a finite pivot", format!("{pivot:?}")));
        }
        let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
        for b in width
            .to_le_bytes()
            .iter()
            .chain(&height.to_le_bytes())
            .chain(&rgba8)
        {
            digest = (digest ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
        Ok(Self {
            width,
            height,
            rgba8,
            pivot,
            digest,
        })
    }
}

/// One piece drawn from its structure's art.
#[derive(Debug, Clone, PartialEq)]
pub struct ArtQuad {
    pub structure: StructureId,
    pub piece: PieceId,
    /// World pixels: the centre of the drawn crop, its half size and rotation.
    pub centre: [f32; 2],
    pub half: [f32; 2],
    pub rotation: f32,
    /// The crop in the art, pixels: x, y, width, height.
    pub src: [u32; 4],
    /// Multiplied with the art: white, or toward red as the piece's joints near capacity.
    pub tint: [u8; 4],
}

/// The crop of a frame `size` pixels with `pivot` at the structure origin, for a piece whose
/// intact centre is `centre` and half size `half` (pixels from the origin, `y` down), and
/// where the piece centre falls inside the crop. `None` if the piece lies outside the art.
#[must_use]
pub fn crop(
    size: [u32; 2],
    pivot: [f32; 2],
    centre: [f32; 2],
    half: [f32; 2],
) -> Option<([u32; 4], [f32; 2])> {
    let c = [pivot[0] + centre[0], pivot[1] + centre[1]];
    if !c.iter().chain(&half).all(|v| v.is_finite()) {
        return None;
    }
    let mut rect = [0u32; 4];
    let mut at = [0f32; 2];
    for a in 0..2 {
        #[allow(
            clippy::cast_precision_loss,
            reason = "art is at most 4096 pixels a side"
        )]
        let side = size[a].min(MAX_ART_SIDE) as f32;
        let lo = (c[a] - half[a]).round().max(0.0);
        let hi = (c[a] + half[a]).round().min(side);
        if !(lo.is_finite() && hi.is_finite()) || hi <= lo {
            return None;
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to 0..=4096 and rounded above"
        )]
        let (l, w) = (lo as u32, (hi - lo) as u32);
        rect[a] = l;
        rect[a + 2] = w;
        at[a] = c[a] - lo;
    }
    Some((rect, at))
}

/// White, shading toward red as `stress` goes from half to full capacity.
#[must_use]
pub fn stress_tint(stress: f32) -> [u8; 4] {
    let k = ((stress - 0.5) * 2.0).clamp(0.0, 1.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "k is in 0..=1, so the channel is in 89..=255"
    )]
    let gb = (255.0 - 166.0 * k).round() as u8;
    [255, gb, gb, 255]
}

fn rotate(v: [f32; 2], radians: f32) -> [f32; 2] {
    let (s, c) = radians.sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

impl SideView2d {
    /// This structure's bodies drawn from a frame `size` pixels whose `pivot` sits at the
    /// structure origin: one quad per piece, with sag lowering it and stress tinting it.
    /// Pieces outside the frame are left out.
    #[must_use]
    pub fn art_quads(&self, bodies: &[DrawBody], size: [u32; 2], pivot: [f32; 2]) -> Vec<ArtQuad> {
        let mut out = Vec::new();
        for body in bodies {
            let at = [body.position[0], body.position[1] + body.sag_px];
            for b in &body.boxes {
                let Some((centre, half)) = self.piece_frame_px(b.piece) else {
                    continue;
                };
                let Some((src, inside)) = crop(size, pivot, centre, half) else {
                    continue;
                };
                // The crop's centre relative to the piece centre, then into the world.
                #[allow(
                    clippy::cast_precision_loss,
                    reason = "crops are at most 4096 pixels a side"
                )]
                let size = [src[2] as f32, src[3] as f32];
                let from_piece = [size[0] / 2.0 - inside[0], size[1] / 2.0 - inside[1]];
                let o = rotate(
                    [b.offset[0] + from_piece[0], b.offset[1] + from_piece[1]],
                    body.rotation,
                );
                out.push(ArtQuad {
                    structure: self.id(),
                    piece: b.piece,
                    centre: [at[0] + o[0], at[1] + o[1]],
                    half: [size[0] / 2.0, size[1] / 2.0],
                    rotation: body.rotation,
                    src,
                    tint: stress_tint(body.stress),
                });
            }
        }
        out.sort_by_key(|q| q.piece);
        out
    }
}

/// Draw `quads` into a straight-alpha RGBA8 `canvas` `width` by `height` pixels whose top-left
/// is world pixel `origin`, sampling each structure's art (nearest texel, source-over).
pub fn rasterize<'a>(
    quads: &[ArtQuad],
    art: impl Fn(StructureId) -> Option<&'a Art>,
    canvas: &mut [u8],
    width: u32,
    height: u32,
    origin: [f32; 2],
) {
    let (Ok(w), Ok(h)) = (usize::try_from(width), usize::try_from(height)) else {
        return;
    };
    if canvas.len() != w.saturating_mul(h).saturating_mul(4) {
        return;
    }
    for q in quads {
        let Some(a) = art(q.structure) else {
            continue;
        };
        let (s, c) = q.rotation.sin_cos();
        // Bounds of the rotated quad, in canvas pixels.
        let ex = q.half[0] * c.abs() + q.half[1] * s.abs();
        let ey = q.half[0] * s.abs() + q.half[1] * c.abs();
        let cx = q.centre[0] - origin[0];
        let cy = q.centre[1] - origin[1];
        #[allow(
            clippy::cast_possible_truncation,
            reason = "clamped to the canvas, which is at most 2^32 pixels a side"
        )]
        let span = |lo: f32, hi: f32, n: usize| {
            #[allow(clippy::cast_precision_loss, reason = "canvas sides are small")]
            let n = n as f32;
            (
                lo.floor().clamp(0.0, n) as usize,
                hi.ceil().clamp(0.0, n) as usize,
            )
        };
        let (x0, x1) = span(cx - ex, cx + ex, w);
        let (y0, y1) = span(cy - ey, cy + ey, h);
        for y in y0..y1 {
            for x in x0..x1 {
                #[allow(clippy::cast_precision_loss, reason = "canvas sides are small")]
                let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                // Into the quad's own frame.
                let lx = px * c + py * s + q.half[0];
                let ly = -px * s + py * c + q.half[1];
                if !(0.0..q.half[0] * 2.0).contains(&lx) || !(0.0..q.half[1] * 2.0).contains(&ly) {
                    continue;
                }
                #[allow(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "non-negative and below the crop size, checked above"
                )]
                let (tx, ty) = (lx as u32, ly as u32);
                let (sx, sy) = (q.src[0].saturating_add(tx), q.src[1].saturating_add(ty));
                if sx >= a.width || sy >= a.height {
                    continue;
                }
                let Ok(si) =
                    usize::try_from((u64::from(sy) * u64::from(a.width) + u64::from(sx)) * 4)
                else {
                    continue;
                };
                let texel = &a.rgba8[si..si + 4];
                let alpha = u32::from(texel[3]) * u32::from(q.tint[3]) / 255;
                if alpha == 0 {
                    continue;
                }
                let di = (y * w + x) * 4;
                for k in 0..3 {
                    let src = u32::from(texel[k]) * u32::from(q.tint[k]) / 255;
                    let dst = u32::from(canvas[di + k]);
                    // Both are at most 255, so the blend is too.
                    canvas[di + k] =
                        u8::try_from((src * alpha + dst * (255 - alpha)) / 255).unwrap_or(255);
                }
                canvas[di + 3] = 255;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_crops_its_own_part_of_the_frame_and_is_centred_in_its_crop() {
        // A 128 by 64 frame with its pivot at the foot centre, like a structure origin. The
        // bottom-left brick's centre is 56 px left of and 4 px above the origin.
        let (rect, at) = crop([128, 64], [64.0, 64.0], [-56.0, -4.0], [8.0, 4.0]).unwrap();
        assert_eq!(rect, [0, 56, 16, 8]);
        assert_eq!(at, [8.0, 4.0]);
        // A piece hanging past the art keeps only the part on the art.
        let (rect, at) = crop([128, 64], [64.0, 64.0], [-64.0, -4.0], [8.0, 4.0]).unwrap();
        assert_eq!((rect[0], rect[2]), (0, 8));
        assert_eq!(at, [0.0, 4.0]);
        // A piece wholly off the art, or a non-finite one, is not drawn.
        assert!(crop([128, 64], [64.0, 64.0], [-200.0, -4.0], [8.0, 4.0]).is_none());
        assert!(crop([128, 64], [f32::NAN, 64.0], [0.0, 0.0], [8.0, 4.0]).is_none());
    }

    #[test]
    fn art_is_checked_before_it_is_used() {
        let code = |r: Result<Art, Issue>| r.unwrap_err().code;
        assert_eq!(
            code(Art::new(0, 1, vec![], [0.0; 2])),
            "destruction.bad_art"
        );
        assert_eq!(
            code(Art::new(4097, 1, vec![0; 4097 * 4], [0.0; 2])),
            "destruction.bad_art"
        );
        assert_eq!(
            code(Art::new(2, 2, vec![0; 15], [0.0; 2])),
            "destruction.bad_art"
        );
        assert_eq!(
            code(Art::new(1, 1, vec![0; 4], [f32::INFINITY, 0.0])),
            "destruction.bad_art"
        );
        let a = Art::new(1, 1, vec![1, 2, 3, 4], [0.0; 2]).unwrap();
        let b = Art::new(1, 1, vec![1, 2, 3, 5], [0.0; 2]).unwrap();
        assert_ne!(a.digest, b.digest, "the digest follows the pixels");
    }

    #[test]
    fn stress_tints_toward_red_from_half_capacity() {
        assert_eq!(stress_tint(0.0), [255; 4]);
        assert_eq!(stress_tint(0.5), [255; 4]);
        assert_eq!(stress_tint(0.75), [255, 172, 172, 255]);
        assert_eq!(stress_tint(1.0), [255, 89, 89, 255]);
        assert_eq!(stress_tint(9.0), stress_tint(1.0));
    }

    /// A 4 by 2 art: the left half red, the right half blue.
    fn halves() -> Art {
        let mut px = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                px.extend(if x < 2 {
                    [200, 0, 0, 255]
                } else {
                    [0, 0, 200, 255]
                });
            }
        }
        Art::new(4, 2, px, [0.0, 0.0]).unwrap()
    }

    fn quad(rotation: f32, tint: [u8; 4]) -> ArtQuad {
        ArtQuad {
            structure: StructureId(1),
            piece: PieceId(0),
            centre: [5.0, 5.0],
            half: [2.0, 1.0],
            rotation,
            src: [0, 0, 4, 2],
            tint,
        }
    }

    fn at(canvas: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * 10 + x) * 4;
        canvas[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn quads_are_drawn_from_their_crop_rotated_and_tinted() {
        let art = halves();
        let draw = |q: ArtQuad| {
            let mut canvas = vec![0u8; 10 * 10 * 4];
            rasterize(&[q], |_| Some(&art), &mut canvas, 10, 10, [0.0, 0.0]);
            canvas
        };
        let flat = draw(quad(0.0, [255; 4]));
        // Pixels 3..7 by 4..6: red on the left, blue on the right, nothing outside.
        assert_eq!(at(&flat, 3, 4), [200, 0, 0, 255]);
        assert_eq!(at(&flat, 6, 5), [0, 0, 200, 255]);
        assert_eq!(at(&flat, 2, 4), [0; 4]);
        assert_eq!(at(&flat, 3, 6), [0; 4]);
        let filled = flat.as_chunks::<4>().0.iter().filter(|p| p[3] != 0).count();
        assert_eq!(filled, 8);
        // A quarter turn (y down, so clockwise on screen) stands it up: red above, blue below.
        let up = draw(quad(std::f32::consts::FRAC_PI_2, [255; 4]));
        assert_eq!(at(&up, 4, 3), [200, 0, 0, 255]);
        assert_eq!(at(&up, 5, 6), [0, 0, 200, 255]);
        assert_eq!(at(&up, 3, 4), [0; 4]);
        // A tint multiplies the art; a clear tint draws nothing.
        let red = draw(quad(0.0, stress_tint(1.0)));
        assert_eq!(at(&red, 6, 5), [0, 0, 69, 255]);
        let clear = draw(quad(0.0, [255, 255, 255, 0]));
        assert!(clear.iter().all(|b| *b == 0));
        // A canvas of the wrong length is left alone.
        let mut short = vec![0u8; 10];
        rasterize(
            &[quad(0.0, [255; 4])],
            |_| Some(&art),
            &mut short,
            10,
            10,
            [0.0; 2],
        );
        assert!(short.iter().all(|b| *b == 0));
    }
}
