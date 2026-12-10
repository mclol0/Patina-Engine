//! Multi-channel signed distances in a 48-pixel-em outline space. Each geometric
//! edge carries two colour channels. At sharp joins the independent edge extensions
//! preserve intersections when the renderer takes their median after filtering.
use super::Bitmap;
use cosmic_text::{CacheKey, CacheKeyFlags};
use glam::Vec2;
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};
pub(super) const EM: f32 = 48.;
const RANGE: f32 = 4.;
const PAD: i32 = 5;
const MAX_EDGES: usize = 1024;
#[derive(Default)]
struct Outline {
    scale: f32,
    current: Vec<Vec2>,
    contours: Vec<Vec<Vec2>>,
    count: usize,
    over: bool,
}
impl Outline {
    fn p(&self, x: f32, y: f32) -> Vec2 {
        Vec2::new(x, -y) * self.scale
    }
    fn push(&mut self, p: Vec2) {
        if self.count >= MAX_EDGES {
            self.over = true;
            return;
        }
        if self.current.last() != Some(&p) {
            self.current.push(p);
            self.count += 1;
        }
    }
    fn quadratic(&mut self, a: Vec2, b: Vec2, c: Vec2, depth: u8) {
        if depth == 8 || (b - (a + c) * 0.5).length_squared() <= 0.04 {
            self.push(c);
            return;
        }
        let ab = (a + b) * 0.5;
        let bc = (b + c) * 0.5;
        let mid = (ab + bc) * 0.5;
        self.quadratic(a, ab, mid, depth + 1);
        self.quadratic(mid, bc, c, depth + 1);
    }
    fn cubic(&mut self, a: Vec2, b: Vec2, c: Vec2, d: Vec2, depth: u8) {
        if depth == 8
            || (b - a.lerp(d, 1. / 3.))
                .length_squared()
                .max((c - a.lerp(d, 2. / 3.)).length_squared())
                <= 0.04
        {
            self.push(d);
            return;
        }
        let ab = (a + b) * 0.5;
        let bc = (b + c) * 0.5;
        let cd = (c + d) * 0.5;
        let e = (ab + bc) * 0.5;
        let f = (bc + cd) * 0.5;
        let m = (e + f) * 0.5;
        self.cubic(a, ab, e, m, depth + 1);
        self.cubic(m, f, cd, d, depth + 1);
    }
}
impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.push(self.p(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push(self.p(x, y));
    }
    fn quad_to(&mut self, x: f32, y: f32, x1: f32, y1: f32) {
        if let Some(&a) = self.current.last() {
            self.quadratic(a, self.p(x, y), self.p(x1, y1), 0);
        }
    }
    fn curve_to(&mut self, x: f32, y: f32, x1: f32, y1: f32, x2: f32, y2: f32) {
        if let Some(&a) = self.current.last() {
            self.cubic(a, self.p(x, y), self.p(x1, y1), self.p(x2, y2), 0);
        }
    }
    fn close(&mut self) {
        if self.current.len() > 1 && self.current.first() == self.current.last() {
            self.current.pop();
        }
        if self.current.len() >= 3 {
            self.contours.push(std::mem::take(&mut self.current));
        } else {
            self.current.clear();
        }
    }
}

struct Edge {
    a: Vec2,
    b: Vec2,
    dir: Vec2,
    length: f32,
    mask: u8,
}
fn colour(points: &[Vec2], out: &mut Vec<Edge>) {
    let n = points.len();
    let mut corners: Vec<_> = (0..n)
        .filter(|&i| {
            let tangent = (points[i] - points[(i + n - 1) % n]).normalize_or_zero();
            let next = (points[(i + 1) % n] - points[i]).normalize_or_zero();
            tangent.dot(next) < 0.88
        })
        .collect();
    if corners.len() == 1 {
        let c = corners[0];
        corners.extend([(c + n / 3) % n, (c + 2 * n / 3) % n]);
        corners.sort_unstable();
        corners.dedup();
    }
    let colours = [6, 5, 3];
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        let v = b - a;
        let length = v.length();
        if length == 0. {
            continue;
        }
        let mask = if corners.is_empty() {
            7
        } else {
            let j = (corners.partition_point(|c| *c <= i) + corners.len() - 1) % corners.len();
            // Last and first edge must differ at the closing sharp corner.
            if j == corners.len() - 1 && j.is_multiple_of(3) {
                5
            } else {
                colours[j % 3]
            }
        };
        out.push(Edge {
            a,
            b,
            dir: v / length,
            length,
            mask,
        });
    }
}
fn sample(p: Vec2, edges: &[Edge]) -> [u8; 4] {
    let mut nearest = [f32::INFINITY; 3];
    let mut distances = [0.; 3];
    let mut winding = 0_i32;
    for e in edges {
        let delta = p - e.a;
        if (e.a.y <= p.y && e.b.y > p.y) || (e.a.y > p.y && e.b.y <= p.y) {
            let cross = e.a.x + (p.y - e.a.y) * (e.b.x - e.a.x) / (e.b.y - e.a.y);
            if p.x < cross {
                winding += if e.b.y > e.a.y { 1 } else { -1 };
            }
        }
        let projection = delta.dot(e.dir);
        let d2 = (delta - e.dir * projection.clamp(0., e.length)).length_squared();
        let pseudo = e.dir.perp_dot(delta);
        for channel in 0..3 {
            if e.mask & (1 << channel) != 0 && d2 < nearest[channel] {
                nearest[channel] = d2;
                distances[channel] = pseudo;
            }
        }
    }
    let median = distances[0]
        .max(distances[1])
        .min(distances[0].min(distances[1]).max(distances[2]));
    let inside = winding != 0;
    let mut result = [255; 4];
    if nearest.into_iter().fold(f32::INFINITY, f32::min) >= RANGE * RANGE {
        let value = if inside { 255 } else { 0 };
        return [value, value, value, 255];
    }
    let sign = if (median >= 0.) == inside { 1. } else { -1. };
    for i in 0..3 {
        result[i] = ((0.5 + distances[i] * sign / (2. * RANGE)).clamp(0., 1.) * 255.).round() as u8;
    }
    result
}
pub(super) fn rasterize(bytes: &[u8], index: u32, key: CacheKey) -> Option<Bitmap> {
    if key.flags.contains(CacheKeyFlags::FAKE_ITALIC) {
        return None;
    }
    let mut face = Face::parse(bytes, index).ok()?;
    let glyph = GlyphId(key.glyph_id);
    if face.is_color_glyph(glyph) || face.glyph_raster_image(glyph, EM as u16).is_some() {
        return None;
    }
    face.set_variation(Tag::from_bytes(b"wght"), f32::from(key.font_weight.0));
    let mut outline = Outline {
        scale: EM / f32::from(face.units_per_em()),
        ..Default::default()
    };
    let bounds = face.outline_glyph(GlyphId(key.glyph_id), &mut outline)?;
    outline.close();
    if outline.over {
        return None;
    }
    let mut edges = Vec::new();
    for c in &outline.contours {
        colour(c, &mut edges);
    }
    let x = (f32::from(bounds.x_min) * outline.scale).floor() as i32 - PAD;
    let y = (-f32::from(bounds.y_max) * outline.scale).floor() as i32 - PAD;
    let w =
        u16::try_from((f32::from(bounds.x_max) * outline.scale).ceil() as i32 + PAD - x).ok()?;
    let h =
        u16::try_from((-f32::from(bounds.y_min) * outline.scale).ceil() as i32 + PAD - y).ok()?;
    if w == 0
        || h == 0
        || edges.is_empty()
        || u64::from(w) * u64::from(h) * u64::try_from(edges.len()).ok()? > 3_000_000
    {
        return None;
    }
    let mut rgba = Vec::with_capacity(usize::from(w) * usize::from(h) * 4);
    for row in 0..h {
        for col in 0..w {
            let p = Vec2::new(
                x as f32 + f32::from(col) + 0.5,
                y as f32 + f32::from(row) + 0.5,
            );
            rgba.extend(sample(p, &edges));
        }
    }
    Some(Bitmap {
        width: w,
        height: h,
        left: x,
        top: y,
        rgba,
        kind: engine_assets::GlyphImageKind::Msdf,
    })
}
