//! Shared helpers of the proxy-fit tests: the "plf 1" parser (copied from
//! `engine_render/tests/lighting_fixture/mod.rs`, test-only there), the screen-fit and mask
//! fixture loaders, synthetic PNGs and the generic r2 import inputs.
//!
//! Fixture format (`tests/fixtures/l2/README.md`): UTF-8 lines of whitespace-separated tokens;
//! `#` starts a comment line; a line starting with `+` continues the record above; `f:<hex>` is
//! an `f32` bit pattern, `d:<hex>` an `f64` bit pattern, other numbers are decimal; a trailing
//! `\r` is ignored (Windows checkouts with `core.autocrlf`).
#![allow(dead_code)]

use std::collections::BTreeMap;

use patina_proxy_fit::import::{Extra, ImportInputs, KitIndex, RowsSource, import_r2};
use patina_proxy_fit::sha256;
use patina_proxy_fit::sidecar::{
    ArtRow, ArtRows, Axis, Class, Fit, Object, PartDesc, PresetTable, Receiver, Sidecar,
    parse_presets,
};
use patina_proxy_fit::sprite::Sprite;
use serde_json::{Value, json};

pub const FILES: [(&str, &str); 4] = [
    (
        "screenfit.plf",
        include_str!("../fixtures/l2/screenfit.plf"),
    ),
    ("mask.plf", include_str!("../fixtures/l2/mask.plf")),
    (
        "r2_generic.json",
        include_str!("../fixtures/l2/r2_generic.json"),
    ),
    (
        "presets_generic.json",
        include_str!("../fixtures/l2/presets_generic.json"),
    ),
];
pub const README: &str = include_str!("../fixtures/l2/README.md");

pub fn file(name: &str) -> &'static str {
    FILES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, t)| *t)
        .unwrap_or_else(|| panic!("fixture {name} missing"))
}

/// One record: its tokens (continuation lines merged).
pub type Record = Vec<&'static str>;

/// Parses a fixture into records.
pub fn parse(text: &'static str) -> Vec<Record> {
    let mut out: Vec<Record> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut toks = line.split_whitespace();
        if line.starts_with('+') {
            toks.next();
            out.last_mut()
                .expect("continuation without a record")
                .extend(toks);
        } else {
            out.push(toks.collect());
        }
    }
    out
}

pub fn f32_tok(t: &str) -> f32 {
    if let Some(h) = t.strip_prefix("f:") {
        f32::from_bits(u32::from_str_radix(h, 16).unwrap_or_else(|_| panic!("bad f32 token {t}")))
    } else {
        let v: i64 = t
            .parse()
            .unwrap_or_else(|_| panic!("bad integer f32 token {t}"));
        v as f32
    }
}

pub fn f64_tok(t: &str) -> f64 {
    let h = t
        .strip_prefix("d:")
        .unwrap_or_else(|| panic!("bad f64 token {t}"));
    f64::from_bits(u64::from_str_radix(h, 16).expect("f64 bits"))
}

pub fn int<T: std::str::FromStr>(t: &str) -> T
where
    T::Err: std::fmt::Debug,
{
    t.parse()
        .unwrap_or_else(|e| panic!("bad integer {t}: {e:?}"))
}

pub fn flag(t: &str) -> bool {
    match t {
        "1" => true,
        "0" => false,
        _ => panic!("bad flag {t}"),
    }
}

/// The value after keyword `key` in a record.
pub fn after<'a>(r: &'a Record, key: &str) -> &'a [&'static str] {
    let i = r
        .iter()
        .position(|t| *t == key)
        .unwrap_or_else(|| panic!("keyword {key} missing in {:?}", &r[..r.len().min(4)]));
    &r[i + 1..]
}

/// Run-length decoding of `v` / `v*n` tokens into `count` values.
pub fn rle_decode(tokens: &[&str], count: usize) -> Vec<i64> {
    let mut out = Vec::with_capacity(count);
    for t in tokens {
        match t.split_once('*') {
            Some((v, n)) => {
                let v: i64 = int(v);
                let n: usize = int(n);
                out.extend(std::iter::repeat_n(v, n));
            }
            None => out.push(int(t)),
        }
    }
    assert_eq!(out.len(), count, "RLE length");
    out
}

/// Wrapping 32-bit hash of a texel position (the L1 synthetic albedo).
pub fn h32(x: u32, y: u32, seed: u32) -> u32 {
    let mut v = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77))
        .wrapping_add(seed.wrapping_mul(0xC2B2_AE3D));
    v ^= v >> 15;
    v = v.wrapping_mul(0x2C1B_3C6D);
    v ^= v >> 12;
    v = v.wrapping_mul(0x297A_2D39);
    v ^= v >> 15;
    v
}

// ------------------------------------------------------------------------------------- screenfit
/// A bbox token run: four integers, or `none`.
fn bbox(t: &[&str]) -> Option<[i32; 4]> {
    (t[0] != "none").then(|| [int(t[0]), int(t[1]), int(t[2]), int(t[3])])
}

#[derive(Debug, Clone, PartialEq)]
pub struct WantI {
    pub art: [i32; 4],
    pub proxy: Option<[i32; 4]>,
    pub raw: Option<[i32; 4]>,
    pub diffs: [i32; 4],
    pub max_abs: i32,
    pub pass: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WantCount {
    pub applies: bool,
    pub carved: Option<u32>,
    pub count: u32,
    pub fraction: f64,
    pub pass: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WantAtt {
    pub parts: u32,
    pub front: Option<f64>,
    pub lowest: Option<i32>,
    pub foot: i32,
    pub pass: bool,
    pub exception: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WantRow {
    pub art: i32,
    pub proxy: f64,
    pub diff: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Want {
    pub opaque: u32,
    pub pivot: [i32; 2],
    pub art_bbox: [i32; 4],
    pub caster: bool,
    pub pass: bool,
    pub i: Option<WantI>,
    pub ii: Option<WantCount>,
    pub iii: Option<WantCount>,
    pub att: Option<WantAtt>,
    /// wall_base, eave, apex, back_ridge
    pub iv: Option<([WantRow; 4], bool)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Base,
    Near {
        base: &'static str,
        target: &'static str,
        flips: bool,
        changed: Vec<&'static str>,
    },
}

/// One screen-fit fixture object with its alpha.
#[derive(Debug, Clone)]
pub struct FitObject {
    pub name: &'static str,
    pub w: u32,
    pub h: u32,
    pub class: Class,
    pub pivot: [i32; 2],
    pub exception: bool,
    pub seed: u32,
    pub parts: Vec<PartDesc>,
    /// wall_base, eave, apex, back_ridge
    pub rows: Option<[i32; 4]>,
    pub kind: Kind,
    pub alpha: Vec<u8>,
    pub alpha_sha256: &'static str,
    pub want: Want,
}

/// The exception text near misses carry.
pub const EXCEPTION: &str = "near miss exception";

fn class(t: &str) -> Class {
    serde_json::from_value(Value::from(t)).unwrap_or_else(|_| panic!("class {t}"))
}

fn part_of(r: &Record) -> PartDesc {
    // part <obj> <i> <type> numbers... carve c casts c group g
    let f = |i: usize| f64::from(f32_tok(r[i]));
    let carve = flag(after(r, "carve")[0]);
    let casts = flag(after(r, "casts")[0]);
    let g = after(r, "group")[0];
    let exit_group = (g != "-").then(|| g.to_string());
    match r[3] {
        "box" => PartDesc::Box {
            min: [f(4), f(5), f(6)],
            max: [f(7), f(8), f(9)],
            carve,
            casts,
            exit_group,
            role: None,
        },
        "gable" => PartDesc::Gable {
            x0: f(4),
            y0: f(5),
            x1: f(6),
            y1: f(7),
            eave: f(8),
            ridge: f(9),
            axis: match r[10] {
                "y" => Axis::Y,
                "x" => Axis::X,
                a => panic!("gable axis {a}"),
            },
            carve,
            casts,
            exit_group,
            role: None,
        },
        "cylinder" => PartDesc::Cylinder {
            center: [f(4), f(5)],
            radii: [f(6), f(7)],
            h: [f(8), f(9)],
            carve,
            casts,
            exit_group,
            role: None,
        },
        "ellipsoid" => PartDesc::Ellipsoid {
            center: [f(4), f(5), f(6)],
            radii: [f(7), f(8), f(9)],
            carve,
            casts,
            exit_group,
            role: None,
        },
        "capsule" => PartDesc::Capsule {
            center: [f(4), f(5)],
            radius: f(6),
            h: [f(7), f(8)],
            carve,
            casts,
            exit_group,
            role: None,
        },
        "silhouette" => PartDesc::Silhouette {
            plane_y: f(4),
            thickness: f(5),
            x: [f(6), f(7)],
            h: [f(8), f(9)],
            alpha_cutoff: Some(f(10)),
            carve,
            casts,
            exit_group,
            role: None,
        },
        t => panic!("part type {t}"),
    }
}

/// Every object of `screenfit.plf`, in file order.
pub fn load_screenfit() -> Vec<FitObject> {
    let recs = parse(file("screenfit.plf"));
    let mut out: Vec<FitObject> = Vec::new();
    let mut alphas: BTreeMap<&'static str, Vec<u8>> = BTreeMap::new();
    let idx = |out: &Vec<FitObject>, n: &str| -> usize {
        out.iter()
            .position(|o| o.name == n)
            .unwrap_or_else(|| panic!("object {n} not declared"))
    };
    for r in &recs {
        match r[0] {
            "object" => out.push(FitObject {
                name: r[1],
                w: int(after(r, "w")[0]),
                h: int(after(r, "h")[0]),
                class: class(after(r, "class")[0]),
                pivot: [int(after(r, "px")[0]), int(after(r, "py")[0])],
                exception: flag(after(r, "exception")[0]),
                seed: int(after(r, "seed")[0]),
                parts: Vec::new(),
                rows: None,
                kind: Kind::Base,
                alpha: Vec::new(),
                alpha_sha256: "",
                want: Want::default(),
            }),
            "part" => {
                let i = idx(&out, r[1]);
                assert_eq!(int::<usize>(r[2]), out[i].parts.len());
                out[i].parts.push(part_of(r));
            }
            "rows" => {
                let i = idx(&out, r[1]);
                out[i].rows = Some([
                    int(after(r, "wall_base")[0]),
                    int(after(r, "eave")[0]),
                    int(after(r, "apex")[0]),
                    int(after(r, "back_ridge")[0]),
                ]);
            }
            "case" => {
                let i = idx(&out, r[1]);
                out[i].kind = match after(r, "kind")[0] {
                    "base" => Kind::Base,
                    "near" => Kind::Near {
                        base: after(r, "base")[0],
                        target: after(r, "target")[0],
                        flips: flag(after(r, "flips")[0]),
                        changed: after(r, "changed")
                            .iter()
                            .copied()
                            .filter(|t| *t != "-")
                            .collect(),
                    },
                    k => panic!("case kind {k}"),
                };
            }
            "rle" => {
                let name = r[1].strip_prefix("alpha_").expect("alpha stream");
                let count: usize = int(r[2]);
                let v = rle_decode(&r[3..], count);
                alphas.insert(name, v.iter().map(|&x| x as u8).collect());
            }
            "art" => {
                let i = idx(&out, r[1]);
                out[i].alpha_sha256 = after(r, "alpha_sha256")[0];
                let src = if r.contains(&"from") {
                    after(r, "from")[0]
                } else {
                    r[1]
                };
                out[i].alpha = alphas
                    .get(src)
                    .unwrap_or_else(|| panic!("alpha of {src}"))
                    .clone();
            }
            "want" => {
                let i = idx(&out, r[1]);
                let w = &mut out[i].want;
                w.opaque = int(after(r, "opaque")[0]);
                let p = after(r, "pivot");
                w.pivot = [int(p[0]), int(p[1])];
                w.art_bbox = bbox(after(r, "art_bbox")).expect("art bbox");
                w.caster = flag(after(r, "caster")[0]);
                w.pass = flag(after(r, "pass")[0]);
            }
            "want_i" => {
                let i = idx(&out, r[1]);
                let d = after(r, "diffs");
                out[i].want.i = Some(WantI {
                    art: bbox(after(r, "art")).expect("art"),
                    proxy: bbox(after(r, "proxy")),
                    raw: bbox(after(r, "raw")),
                    diffs: [int(d[0]), int(d[1]), int(d[2]), int(d[3])],
                    max_abs: int(after(r, "max_abs")[0]),
                    pass: flag(after(r, "pass")[0]),
                });
            }
            "want_ii" => {
                let i = idx(&out, r[1]);
                out[i].want.ii = Some(WantCount {
                    applies: flag(after(r, "applies")[0]),
                    carved: None,
                    count: int(after(r, "outside")[0]),
                    fraction: f64_tok(after(r, "fraction")[0]),
                    pass: flag(after(r, "pass")[0]),
                });
            }
            "want_iii" => {
                let i = idx(&out, r[1]);
                out[i].want.iii = Some(WantCount {
                    applies: flag(after(r, "applies")[0]),
                    carved: Some(int(after(r, "carved")[0])),
                    count: int(after(r, "uncovered")[0]),
                    fraction: f64_tok(after(r, "fraction")[0]),
                    pass: flag(after(r, "pass")[0]),
                });
            }
            "want_att" => {
                let i = idx(&out, r[1]);
                let front = after(r, "front")[0];
                let lowest = after(r, "lowest")[0];
                out[i].want.att = Some(WantAtt {
                    parts: int(after(r, "parts")[0]),
                    front: (front != "none").then(|| f64_tok(front)),
                    lowest: (lowest != "none").then(|| int(lowest)),
                    foot: int(after(r, "foot")[0]),
                    pass: flag(after(r, "pass")[0]),
                    exception: flag(after(r, "exception")[0]),
                });
            }
            "want_iv" => {
                let i = idx(&out, r[1]);
                let row = |k: &str| {
                    let t = after(r, k);
                    WantRow {
                        art: int(t[0]),
                        proxy: f64_tok(t[1]),
                        diff: f64_tok(t[2]),
                    }
                };
                out[i].want.iv = Some((
                    [
                        row("wall_base"),
                        row("eave"),
                        row("apex"),
                        row("back_ridge"),
                    ],
                    flag(after(r, "pass")[0]),
                ));
            }
            k => panic!("screenfit.plf: record {k}"),
        }
    }
    for o in &out {
        assert_eq!(o.alpha.len(), (o.w * o.h) as usize, "{}", o.name);
    }
    out
}

impl FitObject {
    /// The synthetic RGBA: the shipped alpha, RGB = the low bytes of `h32(x, y, seed)`, zero
    /// where alpha is 0.
    pub fn sprite(&self) -> Sprite {
        let mut rgba = Vec::with_capacity(self.alpha.len() * 4);
        for y in 0..self.h {
            for x in 0..self.w {
                let a = self.alpha[(y * self.w + x) as usize];
                let v = if a == 0 { 0 } else { h32(x, y, self.seed) };
                rgba.extend_from_slice(&[v as u8, (v >> 8) as u8, (v >> 16) as u8, a]);
            }
        }
        Sprite::new(self.w, self.h, rgba).expect("sprite")
    }

    pub fn art_rows(&self) -> Option<ArtRows> {
        self.rows.map(|r| {
            let row = |v: i32| ArtRow {
                row: v,
                how: "authored row".into(),
            };
            ArtRows {
                wall_base: row(r[0]),
                eave: row(r[1]),
                apex: row(r[2]),
                back_ridge: row(r[3]),
            }
        })
    }

    /// A v1 sidecar object for this fixture object, its image at `art/<name>.png`.
    pub fn object(&self, png: &[u8]) -> Object {
        Object {
            image: format!("art/{}.png", self.name),
            image_sha256: sha256::hex_digest(png),
            crop_to_bbox: false,
            kit_name: None,
            pivot_px: self.pivot,
            class: self.class,
            fit: Fit::Reviewed,
            reviewed: true,
            casts: !self.parts.is_empty(),
            receiver: if self.parts.is_empty() {
                Receiver::Ground
            } else {
                Receiver::Proxy
            },
            light_group: None,
            wrap: 0.5,
            normal_strength: 0.25,
            alpha_cutoff: None,
            texel_scale: 1.0,
            proxy: self.parts.clone(),
            emissive_rects: Vec::new(),
            emissive_strength: 1.0,
            emissive_tint: None,
            lights: Vec::new(),
            proposed_lights: Vec::new(),
            receiver_mask: None,
            art_rows: self.art_rows(),
            attachment_exception: self.exception.then(|| EXCEPTION.to_string()),
            screenfit: None,
            notes: Vec::new(),
        }
    }
}

// ------------------------------------------------------------------------------------- PNG
/// An 8-bit RGBA PNG of a sprite.
pub fn png_rgba(s: &Sprite) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, s.width, s.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(&s.rgba).expect("png data");
    w.finish().expect("png finish");
    out
}

/// An 8-bit greyscale (L) PNG.
pub fn png_grey(width: u32, height: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(bytes).expect("png data");
    w.finish().expect("png finish");
    out
}

/// An 8-bit RGB PNG.
pub fn png_rgb(width: u32, height: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(bytes).expect("png data");
    w.finish().expect("png finish");
    out
}

/// `s` with transparent margins (left, top, right, bottom).
pub fn pad(s: &Sprite, l: u32, t: u32, r: u32, b: u32) -> Sprite {
    let (w, h) = (s.width + l + r, s.height + t + b);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..s.height {
        for x in 0..s.width {
            let src = ((y * s.width + x) * 4) as usize;
            let dst = (((y + t) * w + x + l) * 4) as usize;
            rgba[dst..dst + 4].copy_from_slice(&s.rgba[src..src + 4]);
        }
    }
    Sprite::new(w, h, rgba).expect("padded")
}

// ------------------------------------------------------------------------------------- r2 import
/// The generic r2 import inputs: PNGs for every `r2_generic.json` object (`figure_crop` is
/// `figure` padded by 9, 5, 7, 6 and resolved through `--extra`), a kit index, the generic
/// presets and an L0-shaped screen-fit report built from the fixture's wants.
pub struct R2Inputs {
    pub images: BTreeMap<String, Vec<u8>>,
    pub kit: KitIndex,
    pub extras: Vec<Extra>,
    pub presets: PresetTable,
    pub report: Value,
    pub kit_json: String,
}

pub fn r2_inputs() -> R2Inputs {
    let objs = load_screenfit();
    let r2: Value = serde_json::from_str(file("r2_generic.json")).expect("r2 json");
    let mut images = BTreeMap::new();
    let mut kit = serde_json::Map::new();
    let mut extras = Vec::new();
    let mut report = serde_json::Map::new();
    for name in r2["objects"].as_object().expect("objects").keys() {
        let src = if name == "figure_crop" {
            "figure"
        } else {
            name.as_str()
        };
        let o = objs.iter().find(|o| o.name == src).expect("fixture object");
        let sprite = if name == "figure_crop" {
            pad(&o.sprite(), 9, 5, 7, 6)
        } else {
            o.sprite()
        };
        let png = png_rgba(&sprite);
        let path = format!("art/{name}.png");
        let sha = sha256::hex_digest(&png);
        if name == "figure_crop" {
            extras.push(
                format!("{name}={path}:{sha}")
                    .parse::<Extra>()
                    .expect("extra"),
            );
        } else {
            kit.insert(
                name.clone(),
                json!({"file": path, "sha256": sha, "size": [sprite.width, sprite.height]}),
            );
        }
        images.insert(path, png);
        let mut e = json!({"pass": o.want.pass});
        if let Some(rows) = o.rows {
            e["iv_building_rows"] = json!({"rows": {
                "wall_base": {"art": rows[0], "how": "authored row"},
                "eave": {"art": rows[1], "how": "authored row"},
                "apex": {"art": rows[2], "how": "authored row"},
                "back_ridge": {"art": rows[3], "how": "authored row"},
            }});
        }
        report.insert(name.clone(), e);
    }
    let kit_json = serde_json::to_string_pretty(&json!({"objects": kit})).expect("kit json");
    R2Inputs {
        images,
        kit: KitIndex::parse(&kit_json).expect("kit index"),
        extras,
        presets: parse_presets(file("presets_generic.json")).expect("presets"),
        report: json!({"all_pass": true, "objects": report}),
        kit_json,
    }
}

impl R2Inputs {
    /// `import_r2` on `r2_text` with these inputs.
    pub fn import(&self, r2_text: &str) -> Result<Sidecar, patina_proxy_fit::import::ImportError> {
        let read = |p: &str| -> Result<Vec<u8>, String> {
            self.images
                .get(p)
                .cloned()
                .ok_or_else(|| format!("{p}: no such image"))
        };
        import_r2(&ImportInputs {
            r2: r2_text,
            r2_file: "r2_generic.json",
            kit: &self.kit,
            extras: &self.extras,
            presets: &self.presets,
            rows: RowsSource::Screenfit(&self.report),
            read_image: &read,
        })
    }
}

/// The receiver-mask image of an object: the rule on its sprite, as an L PNG (0 / 255).
pub fn rule_mask_png(sprite: &Sprite, rule: &str) -> Vec<u8> {
    let r = patina_proxy_fit::mask::MaskRule::parse(rule).expect("rule");
    let bytes: Vec<u8> = r
        .derive(sprite)
        .iter()
        .map(|&b| if b { 255 } else { 0 })
        .collect();
    png_grey(sprite.width, sprite.height, &bytes)
}
