//! Shared helpers of the lighting mirror tests: the "plf 1" fixture parser, the fixture hashes,
//! the synthetic art recipe and the object / rig loaders (ADR-0007 §10).
//!
//! Fixture format (`tests/fixtures/lighting_l1/README.md`): UTF-8 lines of whitespace-separated
//! tokens; `#` starts a comment line; a line starting with `+` continues the record above;
//! `f:<hex>` is an `f32` bit pattern, `d:<hex>` an `f64` bit pattern, other numbers are decimal;
//! `\r` is ignored.
#![allow(dead_code)]

pub mod metrics;

use std::collections::BTreeMap;

use engine_render::lighting::cpu::shade::{CpuDirectional, CpuReference, CpuRig, CpuSky};
use engine_render::lighting::{
    EmissiveRect, ExitGroup, GableAxis, PartShape, ProxyPart, SpriteEmissive,
};
use glam::{IVec2, Vec2, Vec3};

pub const FILES: [(&str, &str); 8] = [
    ("srgb.plf", include_str!("../fixtures/lighting_l1/srgb.plf")),
    ("rigs.plf", include_str!("../fixtures/lighting_l1/rigs.plf")),
    (
        "objects.plf",
        include_str!("../fixtures/lighting_l1/objects.plf"),
    ),
    (
        "shapes.plf",
        include_str!("../fixtures/lighting_l1/shapes.plf"),
    ),
    (
        "case_drape.plf",
        include_str!("../fixtures/lighting_l1/case_drape.plf"),
    ),
    (
        "case_house.plf",
        include_str!("../fixtures/lighting_l1/case_house.plf"),
    ),
    (
        "case_yard.plf",
        include_str!("../fixtures/lighting_l1/case_yard.plf"),
    ),
    (
        "connectivity.plf",
        include_str!("../fixtures/lighting_l1/connectivity.plf"),
    ),
];
pub const README: &str = include_str!("../fixtures/lighting_l1/README.md");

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

pub fn hex64(t: &str) -> u64 {
    u64::from_str_radix(t, 16).unwrap_or_else(|_| panic!("bad hash {t}"))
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

// ------------------------------------------------------------------------------------- hashes
pub fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `splitmix64((idx << 40) ^ (slot << 32) ^ word)`.
pub fn element_hash(idx: u64, slot: u64, word: u32) -> u64 {
    splitmix64((idx << 40) ^ (slot << 32) ^ u64::from(word))
}

/// Accumulates per-row-group hashes of a texel stream: group = row / 32, wrapping sum over the
/// included texels of the wrapping sum of their slots' element hashes.
pub struct GroupHasher {
    pub groups: Vec<u64>,
    idx: u64,
}

pub const ROWS_PER_GROUP: u32 = 32;

impl GroupHasher {
    pub fn new(rows: u32) -> Self {
        Self {
            groups: vec![0; rows.div_ceil(ROWS_PER_GROUP) as usize],
            idx: 0,
        }
    }

    /// Adds the next texel of the stream (every texel must be pushed, included or not).
    pub fn push(&mut self, row: u32, words: &[u32], include: bool) {
        if include {
            let mut t = 0u64;
            for (s, w) in words.iter().enumerate() {
                t = t.wrapping_add(element_hash(self.idx, s as u64, *w));
            }
            let g = &mut self.groups[(row / ROWS_PER_GROUP) as usize];
            *g = g.wrapping_add(t);
        }
        self.idx += 1;
    }
}

/// Whole-stream hash of per-texel word tuples.
pub fn whole_hash<const N: usize>(words: impl Iterator<Item = [u32; N]>) -> u64 {
    let mut t = 0u64;
    for (i, w) in words.enumerate() {
        for (s, v) in w.iter().enumerate() {
            t = t.wrapping_add(element_hash(i as u64, s as u64, *v));
        }
    }
    t
}

// ------------------------------------------------------------------------------------- art
/// Wrapping 32-bit hash of a texel position (synthetic albedo).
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

/// The synthetic alpha recipe over the reference's camera-ray coverage `base`: carving holes,
/// sub-cutoff texels, every byte value, half alpha, and opaque fringe texels outside the
/// coverage (card fallback).
pub fn synth_rgba(base: &[bool], w: u32, h: u32, seed: u32) -> Vec<u8> {
    let at = |x: i64, y: i64| {
        x >= 0
            && y >= 0
            && x < i64::from(w)
            && y < i64::from(h)
            && base[(y * i64::from(w) + x) as usize]
    };
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let (xi, yi) = (i64::from(x), i64::from(y));
            let b = base[i];
            let fringe = !b
                && (at(xi - 1, yi) || at(xi + 1, yi) || at(xi, yi - 1) || at(xi, yi + 1))
                && (x + 2 * y) % 5 == 0;
            let mut a: u32 = if b { 255 } else { 0 };
            if b && (3 * x + 5 * y) % 17 == 0 {
                a = 128;
            }
            if b && (x + 3 * y) % 7 == 0 {
                a = 1 + (13 * x + 7 * y) % 255;
            }
            if b && (5 * x + y) % 13 == 0 {
                a = 6;
            }
            if b && (7 * x + 3 * y) % 11 == 0 {
                a = 0;
            }
            if fringe {
                a = 255;
            }
            if a > 0 {
                let v = h32(x, y, seed);
                rgba[i * 4] = v as u8;
                rgba[i * 4 + 1] = (v >> 8) as u8;
                rgba[i * 4 + 2] = (v >> 16) as u8;
            }
            rgba[i * 4 + 3] = a as u8;
        }
    }
    rgba
}

/// A point light of an object, relative to its foot.
#[derive(Debug, Clone, Copy)]
pub struct ObjLight {
    pub pos: [f32; 3],
    pub color: [u8; 3],
    pub intensity: f32,
    pub radius: f32,
    pub bands: u32,
}

/// A generic fixture object with its rebuilt synthetic art.
#[derive(Debug, Clone)]
pub struct Object {
    pub name: &'static str,
    pub w: u32,
    pub h: u32,
    pub pivot: [i32; 2],
    pub ground: bool,
    pub wrap: f32,
    pub ns: f32,
    pub floor: f32,
    pub cutoff: f32,
    pub seed: u32,
    pub parts: Vec<ProxyPart>,
    pub emissive: Option<SpriteEmissive>,
    pub tint: Option<[u8; 3]>,
    pub rmask_group: Option<ExitGroup>,
    pub footprint: Option<(f32, f32)>,
    pub lights: Vec<ObjLight>,
    pub base: Vec<bool>,
    pub rmask: Option<Vec<bool>>,
    pub rgba: Vec<u8>,
    pub art_hash: [u64; 3],
}

impl Object {
    pub fn alpha(&self) -> Vec<u8> {
        self.rgba.chunks(4).map(|p| p[3]).collect()
    }

    /// The three art hashes the exporter recorded (alpha, RGBA, receiver mask).
    pub fn computed_art_hash(&self) -> [u64; 3] {
        let alpha = whole_hash(self.rgba.chunks(4).map(|p| [u32::from(p[3])]));
        let rgba = whole_hash(
            self.rgba
                .chunks(4)
                .map(|p| [u32::from_le_bytes([p[0], p[1], p[2], p[3]])]),
        );
        let rmask = self
            .rmask
            .as_ref()
            .map_or(0, |m| whole_hash(m.iter().map(|&b| [u32::from(b)])));
        [alpha, rgba, rmask]
    }
}

fn part_of(r: &Record) -> ProxyPart {
    // part <obj> <i> <type> geometry... carve c casts c group g
    let f = |i: usize| f32_tok(r[i]);
    let shape = match r[3] {
        "box" => PartShape::Box {
            min: Vec3::new(f(4), f(5), f(6)),
            max: Vec3::new(f(7), f(8), f(9)),
        },
        "gable" => PartShape::Gable {
            min: Vec2::new(f(4), f(5)),
            max: Vec2::new(f(6), f(7)),
            eave: f(8),
            ridge: f(9),
            axis: match r[10] {
                "y" => GableAxis::Y,
                "x" => GableAxis::X,
                a => panic!("gable axis {a}"),
            },
        },
        "cylinder" => PartShape::Cylinder {
            center: Vec2::new(f(4), f(5)),
            radii: Vec2::new(f(6), f(7)),
            h: [f(8), f(9)],
        },
        "ellipsoid" => PartShape::Ellipsoid {
            center: Vec3::new(f(4), f(5), f(6)),
            radii: Vec3::new(f(7), f(8), f(9)),
        },
        "capsule" => PartShape::Capsule {
            center: Vec2::new(f(4), f(5)),
            radius: f(6),
            h: [f(7), f(8)],
        },
        "silhouette" => PartShape::Silhouette {
            plane_y: f(4),
            thickness: f(5),
            x: [f(6), f(7)],
            h: [f(8), f(9)],
            alpha_cutoff: f(10),
        },
        t => panic!("part type {t}"),
    };
    let mut p = ProxyPart::new(shape);
    p.carve = after(r, "carve")[0] == "1";
    p.casts = after(r, "casts")[0] == "1";
    let g = after(r, "group")[0];
    if g != "-" {
        p.exit_group = Some(ExitGroup(int(g)));
    }
    p
}

/// Every object of `objects.plf`, art rebuilt from the recipe and the shipped masks.
pub fn load_objects() -> BTreeMap<&'static str, Object> {
    let recs = parse(file("objects.plf"));
    let mut out: BTreeMap<&'static str, Object> = BTreeMap::new();
    let mut order: Vec<&'static str> = Vec::new();
    for r in &recs {
        match r[0] {
            "object" => {
                let name = r[1];
                let o = Object {
                    name,
                    w: int(after(r, "w")[0]),
                    h: int(after(r, "h")[0]),
                    pivot: [int(after(r, "px")[0]), int(after(r, "py")[0])],
                    ground: after(r, "receiver")[0] == "ground",
                    wrap: f32_tok(after(r, "wrap")[0]),
                    ns: f32_tok(after(r, "ns")[0]),
                    floor: f32_tok(after(r, "floor")[0]),
                    cutoff: f32_tok(after(r, "cutoff")[0]),
                    seed: int(after(r, "seed")[0]),
                    parts: Vec::new(),
                    emissive: None,
                    tint: None,
                    rmask_group: None,
                    footprint: None,
                    lights: Vec::new(),
                    base: Vec::new(),
                    rmask: None,
                    rgba: Vec::new(),
                    art_hash: [0; 3],
                };
                order.push(name);
                out.insert(name, o);
            }
            "part" => {
                let o = out.get_mut(r[1]).expect("part before object");
                assert_eq!(int::<usize>(r[2]), o.parts.len());
                o.parts.push(part_of(r));
            }
            "emissive" => {
                let o = out.get_mut(r[1]).expect("emissive object");
                let strength = f32_tok(after(r, "strength")[0]);
                let tint = after(r, "tint");
                let t = (tint[0] != "none").then(|| [int(tint[0]), int(tint[1]), int(tint[2])]);
                let rects: Vec<EmissiveRect> = after(r, "rects")
                    .chunks(4)
                    .map(|c| {
                        EmissiveRect::new(
                            IVec2::new(int(c[0]), int(c[1])),
                            IVec2::new(int(c[2]), int(c[3])),
                        )
                    })
                    .collect();
                let mut e = SpriteEmissive::new(rects).with_strength(strength);
                if let Some(b) = t {
                    e = e.with_tint(engine_core::Color::from_rgba8(b[0], b[1], b[2], 255));
                }
                o.emissive = Some(e);
                o.tint = t;
            }
            "rmask" => {
                out.get_mut(r[1]).expect("rmask object").rmask_group =
                    Some(ExitGroup(int(after(r, "group")[0])));
            }
            "footprint" => {
                out.get_mut(r[1]).expect("footprint object").footprint =
                    Some((f32_tok(r[2]), f32_tok(r[3])));
            }
            "light" => {
                let o = out.get_mut(r[1]).expect("light object");
                let pos = after(r, "pos");
                let col = after(r, "color");
                o.lights.push(ObjLight {
                    pos: [f32_tok(pos[0]), f32_tok(pos[1]), f32_tok(pos[2])],
                    color: [int(col[0]), int(col[1]), int(col[2])],
                    intensity: f32_tok(after(r, "intensity")[0]),
                    radius: f32_tok(after(r, "radius")[0]),
                    bands: int(after(r, "bands")[0]),
                });
            }
            "rle" => {
                let count: usize = int(r[2]);
                let v = rle_decode(&r[3..], count);
                if let Some(n) = r[1].strip_prefix("base_") {
                    out.get_mut(n).expect("base object").base = v.iter().map(|&x| x != 0).collect();
                } else if let Some(n) = r[1].strip_prefix("rmask_") {
                    out.get_mut(n).expect("rmask object").rmask =
                        Some(v.iter().map(|&x| x != 0).collect());
                } else {
                    panic!("rle {}", r[1]);
                }
            }
            "art" => {
                let o = out.get_mut(r[1]).expect("art object");
                o.art_hash = [
                    hex64(after(r, "alpha")[0]),
                    hex64(after(r, "rgba")[0]),
                    hex64(after(r, "rmask")[0]),
                ];
            }
            k => panic!("objects.plf: record {k}"),
        }
    }
    for o in out.values_mut() {
        assert_eq!(o.base.len(), (o.w * o.h) as usize, "{}", o.name);
        o.rgba = synth_rgba(&o.base, o.w, o.h, o.seed);
    }
    out
}

// ------------------------------------------------------------------------------------- rigs
/// A fixture rig with its expected helper outputs.
#[derive(Debug, Clone)]
pub struct Rig {
    pub name: &'static str,
    pub rig: CpuRig,
    pub k: [f32; 3],
    pub color: [f32; 3],
    pub intensity: f32,
    pub angles: (f64, f64),
    pub table_i: f64,
    pub table_sky: [f32; 3],
    pub table_bounce: [f32; 3],
}

pub struct Calibration {
    pub r: [f32; 3],
    pub sun: [f32; 3],
    pub bounce_over_sky: f32,
    pub sky_raw_json: [f64; 3],
    pub bounce_raw_json: [f64; 3],
    pub norm_json: f64,
    pub norm_f32: f32,
}

fn f3(t: &[&str]) -> [f32; 3] {
    [f32_tok(t[0]), f32_tok(t[1]), f32_tok(t[2])]
}

fn d3(t: &[&str]) -> [f64; 3] {
    [int_f64(t[0]), int_f64(t[1]), int_f64(t[2])]
}

fn int_f64(t: &str) -> f64 {
    t.parse().unwrap_or_else(|_| panic!("bad decimal {t}"))
}

/// The four rigs (reference first) and the calibration inputs.
pub fn load_rigs() -> (Vec<Rig>, Calibration) {
    let recs = parse(file("rigs.plf"));
    let mut rigs: Vec<Rig> = Vec::new();
    let mut calib = None;
    for r in &recs {
        let find = |rigs: &mut Vec<Rig>, n: &str| -> usize {
            rigs.iter().position(|x| x.name == n).expect("rig declared")
        };
        match r[0] {
            "rig" => rigs.push(Rig {
                name: r[1],
                rig: CpuRig {
                    lights: Vec::new(),
                    sky: CpuSky {
                        sky: [0.0; 3],
                        bounce: [0.0; 3],
                    },
                    lamp_scale: f32_tok(after(r, "lamp")[0]),
                    exposure: f32_tok(after(r, "exposure")[0]),
                    is_reference: after(r, "reference")[0] == "1",
                    reference: CpuReference {
                        lights: Vec::new(),
                        sky: CpuSky {
                            sky: [0.0; 3],
                            bounce: [0.0; 3],
                        },
                    },
                },
                k: [0.0; 3],
                color: [0.0; 3],
                intensity: 0.0,
                angles: (0.0, 0.0),
                table_i: 0.0,
                table_sky: [0.0; 3],
                table_bounce: [0.0; 3],
            }),
            "sky" => {
                let i = find(&mut rigs, r[1]);
                rigs[i].rig.sky = CpuSky {
                    sky: f3(&r[2..5]),
                    bounce: f3(after(r, "bounce")),
                };
            }
            "dir" => {
                let i = find(&mut rigs, r[1]);
                let d = after(r, "d");
                rigs[i].rig.lights.push(CpuDirectional {
                    d: [f32_tok(d[0]), f32_tok(d[1])],
                    l: f3(after(r, "l")),
                    ci: f3(after(r, "ci")),
                });
                rigs[i].color = f3(after(r, "color"));
                rigs[i].intensity = f32_tok(after(r, "intensity")[0]);
                let a = after(r, "angles");
                rigs[i].angles = (f64_tok(a[0]), f64_tok(a[1]));
            }
            "k" => {
                let i = find(&mut rigs, r[1]);
                rigs[i].k = f3(&r[2..5]);
            }
            "table" => {
                let i = find(&mut rigs, r[1]);
                rigs[i].table_i = f64_tok(after(r, "i")[0]);
                rigs[i].table_sky = f3(after(r, "sky"));
                rigs[i].table_bounce = f3(after(r, "bounce"));
            }
            "calib" => {
                calib = Some(Calibration {
                    r: f3(after(r, "r")),
                    sun: f3(after(r, "sun")),
                    bounce_over_sky: f32_tok(after(r, "bounce_over_sky")[0]),
                    sky_raw_json: d3(after(r, "sky_raw_json")),
                    bounce_raw_json: d3(after(r, "bounce_raw_json")),
                    norm_json: int_f64(after(r, "norm_json")[0]),
                    norm_f32: f32_tok(after(r, "norm_f32")[0]),
                });
            }
            k => panic!("rigs.plf: record {k}"),
        }
    }
    assert_eq!(rigs[0].name, "rig_ref");
    let reference = CpuReference {
        lights: rigs[0].rig.lights.clone(),
        sky: rigs[0].rig.sky,
    };
    for r in &mut rigs {
        r.rig.reference = reference.clone();
    }
    (rigs, calib.expect("calib record"))
}

/// Whether an object part list carries a receiver mask in exit group `g`.
pub fn has_group(parts: &[ProxyPart], g: ExitGroup) -> bool {
    parts.iter().any(|p| p.exit_group == Some(g))
}
