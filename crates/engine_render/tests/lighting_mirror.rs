//! The float32 CPU lighting mirror against the lighting reference, texel by texel, on generic
//! numeric fixtures with synthetic art (ADR-0007 §10, milestone L1).
//!
//! Fixtures: `tests/fixtures/lighting_l1/` (format and provenance in its README). Pass rule per
//! case and rig (ADR-0007 §10: reference and mirror are equal on every texel, ties included):
//! - the whole occlusion map (id, zq, raw zmax) is equal on every texel, and so are its tie count
//!   and tie mask;
//! - outside the reference's tie band, every receiver value is equal (per 32-row group hashes of
//!   the decision code, bytes, lamp share, H, normal and every margin);
//! - inside the tie band (texels in clear), the decision code, bytes, lamp share and H are equal:
//!   zero mismatches;
//! - the mirror's tie code equals the reference's on every texel: zero differences;
//! - tie texels are at most 0.1% of the texels of each run (the scope's L1 budget), for the
//!   ProxyMask mask and for the receivers.
//!
//! A reference quirk the mirror must not copy would be listed per texel with its reason in the
//! fixture, never covered by a blanket allowance; there is none today.
//!
//! `PATINA_LIGHTING_DUMP=<dir>` writes the mirror's per-texel words for offline diffing.

mod lighting_fixture;

use std::collections::BTreeMap;
use std::fmt::Write as _;

use engine_render::lighting::cpu::contact::{
    ContactGeometry, ContactMaskCpu, ContactSpec, contact_from_bbox, contact_from_footprint,
    footprint_x,
};
use engine_render::lighting::cpu::occlusion::{
    CpuCaster, MapBuild, OcclusionMapCpu, SpriteAlpha, map_rect, proxy_mask,
};
use engine_render::lighting::cpu::receive::{
    CpuEmissive, ExitSets, LitFrameCpu, LitTexel, ReceiverMaskCpu, ReceiverMode, SpriteReceiver,
    light_ground, light_sprite,
};
use engine_render::lighting::cpu::rig::{
    exposure_from_ratio, ground_ratio, normalise_intensity, normalise_terms, reference_from_ratio,
};
use engine_render::lighting::cpu::shade::{CpuLamp, CpuShadeSettings};
use engine_render::lighting::cpu::shapes::{part_cover_raw, part_interval};
use engine_render::lighting::cpu::srgb::{decode, srgb_tables, unit_tint};
use engine_render::lighting::cpu::{CARD_NORMAL, IRect, LUMA709, TIE_EPS_BAND, TIE_EPS_GEOM_PX};
use engine_render::lighting::{DEFAULT_PROXY_ALPHA_CUTOFF, LightingSettings};
use lighting_fixture::*;

const PERTURB: [[f32; 2]; 4] = [
    [TIE_EPS_GEOM_PX, 0.0],
    [-TIE_EPS_GEOM_PX, 0.0],
    [0.0, TIE_EPS_GEOM_PX],
    [0.0, -TIE_EPS_GEOM_PX],
];

fn bits3(v: [f32; 3]) -> [u32; 3] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]
}

fn check_srgb_and_constants() {
    let recs = parse(file("srgb.plf"));
    let t = srgb_tables();
    for r in &recs {
        match (r[0], r.get(1).copied()) {
            ("dec", _) => {
                assert_eq!(r.len() - 1, 256);
                for (i, h) in r[1..].iter().enumerate() {
                    assert_eq!(
                        t.decode[i].to_bits(),
                        u32::from_str_radix(h, 16).unwrap(),
                        "decode[{i}]"
                    );
                }
            }
            ("thr", _) => {
                assert_eq!(r.len() - 1, 255);
                for (i, h) in r[1..].iter().enumerate() {
                    assert_eq!(
                        t.thresholds[i].to_bits(),
                        u32::from_str_radix(h, 16).unwrap(),
                        "threshold[{i}]"
                    );
                }
            }
            ("const", Some("card_normal")) => {
                assert_eq!(
                    bits3(CARD_NORMAL),
                    bits3([f32_tok(r[2]), f32_tok(r[3]), f32_tok(r[4])])
                );
            }
            ("const", Some("luma709")) => {
                assert_eq!(
                    bits3(LUMA709),
                    bits3([f32_tok(r[2]), f32_tok(r[3]), f32_tok(r[4])])
                );
            }
            ("const", Some("eps")) => {
                let ours = [1e-4f32, 1e-6, 1e-9, 1e-12];
                for (o, t) in ours.iter().zip(&r[2..6]) {
                    assert_eq!(o.to_bits(), f32_tok(t).to_bits(), "epsilon literal");
                }
            }
            ("const", Some("default_cutoff")) => {
                assert_eq!(
                    DEFAULT_PROXY_ALPHA_CUTOFF.to_bits(),
                    f32_tok(r[2]).to_bits()
                );
            }
            ("const", Some("object_cutoff")) => {}
            ("const", Some("bias")) => {
                let s = LightingSettings::default();
                assert_eq!(s.shadow_bias_px.to_bits(), f32_tok(r[2]).to_bits());
                assert_eq!(
                    TIE_EPS_GEOM_PX.to_bits(),
                    f32_tok(after(r, "eps_geom")[0]).to_bits()
                );
                assert_eq!(
                    TIE_EPS_BAND.to_bits(),
                    f32_tok(after(r, "eps_band")[0]).to_bits()
                );
            }
            ("const", Some("chord")) => {
                for (i, tok) in r[2..10].iter().enumerate() {
                    let ours = ((i as f64 + 0.5) / 8.0) as f32;
                    assert_eq!(ours.to_bits(), f32_tok(tok).to_bits());
                }
            }
            (k, _) => panic!("srgb.plf: record {k}"),
        }
    }
}

fn check_rig_helpers(rigs: &[Rig], c: &Calibration) {
    let settings = CpuShadeSettings::default();
    for r in rigs {
        let k = ground_ratio(&r.rig, settings.ground_wrap, settings.sun_bands);
        assert_eq!(bits3(k), bits3(r.k), "k_p of {}", r.name);
        let e = if r.rig.is_reference {
            1.0
        } else {
            exposure_from_ratio(k)
        };
        assert_eq!(
            e.to_bits(),
            r.rig.exposure.to_bits(),
            "exposure of {}",
            r.name
        );
        let i = normalise_intensity(r.table_i, c.norm_f32);
        assert_eq!(
            i.to_bits(),
            r.intensity.to_bits(),
            "intensity of {}",
            r.name
        );
        let ci = [r.color[0] * i, r.color[1] * i, r.color[2] * i];
        assert_eq!(bits3(ci), bits3(r.rig.lights[0].ci), "C·I of {}", r.name);
        assert_eq!(
            bits3(normalise_terms(r.table_sky, c.norm_f32)),
            bits3(r.rig.sky.sky)
        );
        assert_eq!(
            bits3(normalise_terms(r.table_bounce, c.norm_f32)),
            bits3(r.rig.sky.bounce)
        );
    }
    // the calibration's closing formulas from the published ratio r (the reference stored its
    // results rounded to 6 decimals, so this is a tolerance check)
    let lz = rigs[0].rig.lights[0].l[2];
    let out = reference_from_ratio(
        c.r,
        c.sun,
        lz,
        settings.ground_wrap,
        settings.sun_bands,
        c.bounce_over_sky,
    );
    for ch in 0..3 {
        assert!(
            (f64::from(out.sky_raw[ch]) - c.sky_raw_json[ch]).abs() <= 1e-6,
            "sky_raw[{ch}]"
        );
        assert!(
            (f64::from(out.bounce_raw[ch]) - c.bounce_raw_json[ch]).abs() <= 1e-6,
            "bounce_raw[{ch}]"
        );
    }
    assert!(
        (f64::from(out.normalisation) - c.norm_json).abs() <= 1e-6,
        "normalisation"
    );
    assert!((c.norm_json - 2.099019).abs() < 1e-12);
    assert_eq!((c.norm_json as f32).to_bits(), c.norm_f32.to_bits());
}

fn check_shapes(objects: &BTreeMap<&'static str, Object>) -> usize {
    let recs = parse(file("shapes.plf"));
    let mut shape = None;
    let mut rays = 0;
    for r in &recs {
        match r[0] {
            "shape" => {
                let o = &objects[r[2]];
                shape = Some(o.parts[int::<usize>(r[3])].shape);
            }
            "rays" => {
                let s = shape.expect("shape before rays");
                let dt = after(r, "d");
                let d = [f32_tok(dt[0]), f32_tok(dt[1]), f32_tok(dt[2])];
                let l = after(r, "lattice");
                let (a0, sa, b0, sb, n): (i64, i64, i64, i64, i64) =
                    (int(l[0]), int(l[1]), int(l[2]), int(l[3]), int(l[4]));
                let zs: Vec<i64> = after(r, "z")
                    .iter()
                    .take_while(|t| **t != "hits")
                    .map(|t| int(t))
                    .collect();
                let mut words = Vec::new();
                let (mut hits, mut covers) = (0u32, 0u32);
                for &zq in &zs {
                    for j in 0..n {
                        for i in 0..n {
                            let o = [
                                (a0 + i * sa) as f32 / 4.0,
                                (b0 + j * sb) as f32 / 4.0,
                                zq as f32 / 4.0,
                            ];
                            let iv = part_interval(&s, o, d);
                            let (ok, t0c, _) = part_cover_raw(&s, o, d);
                            hits += u32::from(iv.hit);
                            covers += u32::from(ok);
                            words.push([
                                u32::from(iv.hit),
                                iv.t0.to_bits(),
                                iv.t1.to_bits(),
                                iv.n1[0].to_bits(),
                                iv.n1[1].to_bits(),
                                iv.n1[2].to_bits(),
                                u32::from(ok),
                                t0c.to_bits(),
                            ]);
                        }
                    }
                }
                rays += words.len();
                let what = format!("{} {}", r[1], r[2]);
                assert_eq!(hits, int::<u32>(after(r, "hits")[0]), "hits {what}");
                assert_eq!(covers, int::<u32>(after(r, "cover")[0]), "cover {what}");
                assert_eq!(
                    whole_hash(words.into_iter()),
                    hex64(after(r, "hash")[0]),
                    "part_interval bits {what}"
                );
            }
            k => panic!("shapes.plf: record {k}"),
        }
    }
    rays
}

/// One placed instance of a case.
struct Inst<'o> {
    obj: &'o Object,
    foot: [i32; 2],
    group: u16,
    alpha: Vec<u8>,
    exits: ExitSets,
}

/// Per run and stream: texels, reference ties, mismatches inside the tie band, tie-flag
/// differences.
#[derive(Debug, Default, Clone)]
struct Tally {
    texels: usize,
    ties: usize,
    tie_mismatch: usize,
    flag_diff: usize,
    hash_groups: usize,
    bad_groups: Vec<String>,
}

impl Tally {
    fn add(&mut self, o: &Tally) {
        self.texels += o.texels;
        self.ties += o.ties;
        self.tie_mismatch += o.tie_mismatch;
        self.flag_diff += o.flag_diff;
        self.hash_groups += o.hash_groups;
        self.bad_groups.extend(o.bad_groups.iter().cloned());
    }
}

#[allow(clippy::too_many_arguments)]
/// Compares a receiver stream: reference tie codes (RLE), the non-tie group hashes and the
/// tie texels in clear (`idx:code:w0[:H]`).
fn compare_stream(
    label: &str,
    words: &[Vec<u32>],
    rows: &[u32],
    nrows: u32,
    our_ties: &[u8],
    ref_tie_rle: &Record,
    ref_hash: &Record,
    ref_clear: &Record,
    clear_slots: &[usize],
) -> Tally {
    let n = words.len();
    let ref_ties = rle_decode(&ref_tie_rle[3..], int(ref_tie_rle[2]));
    assert_eq!(ref_ties.len(), n, "{label}: texel count");
    let mut t = Tally {
        texels: n,
        ..Tally::default()
    };
    let mut gh = GroupHasher::new(nrows);
    for i in 0..n {
        let tie = ref_ties[i] != 0;
        t.ties += usize::from(tie);
        t.flag_diff += usize::from(i64::from(our_ties[i]) != ref_ties[i]);
        gh.push(rows[i], &words[i], !tie);
    }
    let want: Vec<u64> = ref_hash[2..].iter().map(|h| hex64(h)).collect();
    assert_eq!(want.len(), gh.groups.len(), "{label}: hash groups");
    t.hash_groups = want.len();
    for (g, (a, b)) in gh.groups.iter().zip(&want).enumerate() {
        if a != b {
            t.bad_groups.push(format!(
                "{label} rows {}..{}",
                g as u32 * ROWS_PER_GROUP,
                (g as u32 + 1) * ROWS_PER_GROUP
            ));
        }
    }
    let mut seen = 0;
    for tok in &ref_clear[2..] {
        let f: Vec<&str> = tok.split(':').collect();
        let i: usize = int(f[0]);
        assert!(ref_ties[i] != 0, "{label}: clear texel {i} is not a tie");
        let mismatch = clear_slots.iter().enumerate().any(|(k, &slot)| {
            u64::from(words[i][slot]) != u64::from_str_radix(f[k + 1], 16).unwrap()
        });
        t.tie_mismatch += usize::from(mismatch);
        seen += 1;
    }
    assert_eq!(seen, t.ties, "{label}: every tie texel is in clear");
    t
}

fn ground_albedo(w: u32, h: u32, excl: &[Vec<u8>; 3]) -> Vec<[u8; 3]> {
    let mut bad = [[false; 256]; 3];
    for c in 0..3 {
        for &b in &excl[c] {
            bad[c][b as usize] = true;
        }
    }
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let v = h32(x, y, 7);
            let mut px = [0u8; 3];
            for c in 0..3 {
                let mut b = (v >> (8 * c)) as u8;
                while bad[c][b as usize] {
                    b = b.wrapping_add(1);
                }
                px[c] = b;
            }
            out.push(px);
        }
    }
    out
}

fn receiver_words(t: &LitTexel, sprite: bool) -> (Vec<u32>, u8) {
    let s = &t.shade;
    let mut code = u32::from(t.shadowed & 1)
        | u32::from(t.ao_contact) << 2
        | u32::from(s.lamp_reach) << 3
        | u32::from(s.passthrough) << 4;
    let w0 = u32::from_le_bytes([s.out[0], s.out[1], s.out[2], s.share]);
    let m = &t.margins;
    let margins = [
        m.geom.to_bits(),
        m.band.to_bits(),
        m.lamp.to_bits(),
        m.ao.to_bits(),
        m.encode.to_bits(),
    ];
    let words = if sprite {
        code |= u32::from(t.emissive_rect) << 5 | (t.part.map_or(0, |p| u32::from(p) + 1)) << 6;
        let mut w = vec![
            code,
            w0,
            t.h.to_bits(),
            t.normal[0].to_bits(),
            t.normal[1].to_bits(),
            t.normal[2].to_bits(),
        ];
        w.extend(margins);
        w
    } else {
        let mut w = vec![code, w0];
        w.extend(margins);
        w
    };
    (words, m.tie_code())
}

fn dump(dir: &Option<String>, name: &str, words: &[Vec<u32>]) {
    let Some(dir) = dir else { return };
    let mut s = String::new();
    for w in words {
        let line: Vec<String> = w.iter().map(|v| format!("{v:x}")).collect();
        let _ = writeln!(s, "{}", line.join(" "));
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(format!("{dir}/{name}.txt"), s);
}

fn run_case(
    name: &'static str,
    objects: &BTreeMap<&'static str, Object>,
    rigs: &[Rig],
) -> Vec<(String, Tally)> {
    let dump_dir = std::env::var("PATINA_LIGHTING_DUMP").ok();
    let recs = parse(file(name));
    let head = &recs[0];
    assert_eq!(head[0], "case");
    let case = head[1];
    let (w, h): (u32, u32) = (int(after(head, "w")[0]), int(after(head, "h")[0]));
    let hmax: f64 = int::<i64>(after(head, "hmax")[0]) as f64;
    let grid = IRect::new(0, 0, w as i32, h as i32);
    let geometry = ContactGeometry::REFERENCE;
    let settings = CpuShadeSettings::default();
    let bias = settings.shadow_bias_px;

    let mut insts: Vec<Inst<'_>> = Vec::new();
    let mut specs: Vec<ContactSpec> = Vec::new();
    let mut lamps: Vec<CpuLamp> = Vec::new();
    let mut excl: [Vec<u8>; 3] = Default::default();
    let mut ground_hash = 0u64;
    let mut i = 1;
    while i < recs.len() && recs[i][0] != "run" {
        let r = &recs[i];
        match r[0] {
            "inst" => {
                let obj = &objects[r[2]];
                insts.push(Inst {
                    obj,
                    foot: [int(after(r, "fx")[0]), int(after(r, "fy")[0])],
                    group: int(after(r, "group")[0]),
                    alpha: obj.alpha(),
                    exits: ExitSets::new(&obj.parts),
                });
            }
            "contact" => {
                let k: usize = int(r[1]);
                let inst = &insts[k];
                let ours = match footprint_x(&inst.obj.parts) {
                    Some(x) => {
                        let fp = inst.obj.footprint.expect("footprint record");
                        assert_eq!(
                            (x.0 as f32, x.1 as f32),
                            fp,
                            "{case}: footprint of {}",
                            inst.obj.name
                        );
                        contact_from_footprint(x, inst.foot, &geometry)
                    }
                    None => {
                        let (mut x0, mut x1) = (u32::MAX, 0u32);
                        for (j, a) in inst.alpha.iter().enumerate() {
                            if *a > 0 {
                                let x = j as u32 % inst.obj.w;
                                x0 = x0.min(x);
                                x1 = x1.max(x + 1);
                            }
                        }
                        contact_from_bbox((x1 - x0) as i32, inst.foot, &geometry)
                    }
                };
                let want = ContactSpec {
                    left: int(after(r, "left")[0]),
                    top: int(after(r, "top")[0]),
                    width: int(after(r, "w")[0]),
                    height: int(after(r, "h")[0]),
                };
                assert_eq!(ours, want, "{case}: contact of {}", inst.obj.name);
                specs.push(ours);
            }
            "lamp" => {
                let p = after(r, "pos");
                let c = after(r, "color");
                lamps.push(CpuLamp {
                    pos: [f32_tok(p[0]), f32_tok(p[1]), f32_tok(p[2])],
                    color: [decode(int(c[0])), decode(int(c[1])), decode(int(c[2]))],
                    intensity: f32_tok(after(r, "intensity")[0]),
                    radius: f32_tok(after(r, "radius")[0]),
                    bands: int(after(r, "bands")[0]),
                });
            }
            "exclude" => {
                let c: usize = int(r[1]);
                excl[c] = r[2..].iter().map(|t| int(t)).collect();
            }
            "ground" => ground_hash = hex64(after(r, "hash")[0]),
            k => panic!("{name}: record {k}"),
        }
        i += 1;
    }
    let albedo = ground_albedo(w, h, &excl);
    assert_eq!(
        whole_hash(
            albedo
                .iter()
                .map(|p| [u32::from_le_bytes([p[0], p[1], p[2], 0])])
        ),
        ground_hash,
        "{case}: ground albedo"
    );
    let contact = ContactMaskCpu::new(&specs, grid);
    let casters: Vec<CpuCaster<'_>> = insts
        .iter()
        .map(|s| CpuCaster {
            foot: s.foot,
            group: s.group,
            parts: &s.obj.parts,
            alpha: SpriteAlpha {
                alpha: &s.alpha,
                width: s.obj.w,
                height: s.obj.h,
                pivot: s.obj.pivot,
            },
            alpha_cutoff: s.obj.cutoff,
        })
        .collect();
    let tints: Vec<Option<[f32; 3]>> = insts.iter().map(|s| s.obj.tint.map(unit_tint)).collect();

    let mut report = Vec::new();
    while i < recs.len() {
        let run = &recs[i];
        assert_eq!(run[0], "run");
        let rig = rigs.iter().find(|r| r.name == run[1]).expect("rig");
        let d = rig.rig.lights[0].d;
        let rt = after(run, "rect");
        let want_rect = IRect::new(int(rt[0]), int(rt[1]), int(rt[2]), int(rt[3]));
        let rect = map_rect(d, hmax, grid);
        assert_eq!(rect, want_rect, "{case} {}: map rect", rig.name);
        // records of this run
        let mut j = i + 1;
        let mut by: BTreeMap<String, &Record> = BTreeMap::new();
        while j < recs.len() && recs[j][0] != "run" {
            let r = &recs[j];
            let key = if r[0] == "stats" {
                "stats".to_string()
            } else {
                format!("{} {}", r[0], r[1])
            };
            by.insert(key, r);
            j += 1;
        }
        i = j;
        let label = format!("{case} {}", rig.name);
        let mut tally = Tally::default();

        // ---- occlusion map, strict on every texel
        let map = OcclusionMapCpu::build(&casters, d, rect, &MapBuild::default());
        let pmaps: Vec<OcclusionMapCpu> = PERTURB
            .iter()
            .map(|&o| {
                OcclusionMapCpu::build(
                    &casters,
                    d,
                    rect,
                    &MapBuild {
                        offset: o,
                        ..MapBuild::default()
                    },
                )
            })
            .collect();
        let mut gh = GroupHasher::new(rect.height());
        let mw = rect.width() as usize;
        for t in 0..map.zq.len() {
            gh.push(
                (t / mw) as u32,
                &[
                    u32::from(map.id[t]),
                    map.zq[t].to_bits(),
                    map.raw[t].to_bits(),
                ],
                true,
            );
        }
        let want: Vec<u64> = by["hash map"][2..].iter().map(|h| hex64(h)).collect();
        assert_eq!(
            gh.groups, want,
            "{label}: occlusion map (id, zq, raw zmax) differs"
        );
        let mtie: Vec<bool> = (0..map.zq.len())
            .map(|t| {
                pmaps
                    .iter()
                    .any(|p| p.zq[t] != map.zq[t] || p.id[t] != map.id[t])
            })
            .collect();
        let mt = by["mask map_tie"];
        assert_eq!(
            mtie.iter().filter(|b| **b).count(),
            int::<usize>(mt[2]),
            "{label}: map ties"
        );
        assert_eq!(
            whole_hash(mtie.iter().map(|&b| [u32::from(b)])),
            hex64(mt[3]),
            "{label}: map tie mask"
        );

        // ---- ProxyMask
        let pm = proxy_mask(&casters, d, grid, bias, [0.0, 0.0]);
        let pm_p: Vec<Vec<bool>> = PERTURB
            .iter()
            .map(|&o| proxy_mask(&casters, d, grid, bias, o))
            .collect();
        let pm_words: Vec<Vec<u32>> = pm.iter().map(|&b| vec![u32::from(b)]).collect();
        let pm_ties: Vec<u8> = (0..pm.len())
            .map(|t| u8::from(pm_p.iter().any(|p| p[t] != pm[t])))
            .collect();
        let rows: Vec<u32> = (0..w * h).map(|t| t / w).collect();
        let pm_t = compare_stream(
            &format!("{label} proxymask"),
            &pm_words,
            &rows,
            h,
            &pm_ties,
            by["rle pm_tie"],
            by["hash pm"],
            by["clear pm"],
            &[0],
        );

        // ---- ground and sprites
        let maps = [Some(&map)];
        let perturbed = [&pmaps[..]];
        let frame = LitFrameCpu {
            rig: &rig.rig,
            maps: &maps,
            perturbed: &perturbed,
            contact: &contact,
            lamps: &lamps,
            settings: &settings,
        };
        let ground = light_ground(&albedo, grid, &frame);
        let (gw, gt): (Vec<Vec<u32>>, Vec<u8>) =
            ground.iter().map(|t| receiver_words(t, false)).unzip();
        dump(&dump_dir, &format!("{case}_{}_g", rig.name), &gw);
        let g_t = compare_stream(
            &format!("{label} ground"),
            &gw,
            &rows,
            h,
            &gt,
            by["rle g_tie"],
            by["hash g"],
            by["clear g"],
            &[0, 1],
        );
        tally.add(&g_t);
        for (k, s) in insts.iter().enumerate() {
            let o = s.obj;
            let recv = SpriteReceiver {
                foot: s.foot,
                pivot: o.pivot,
                width: o.w,
                height: o.h,
                group: s.group,
                mode: if o.ground {
                    ReceiverMode::Ground
                } else {
                    ReceiverMode::Proxy
                },
                parts: &o.parts,
                exits: &s.exits,
                mask: o.rmask.as_deref().map(|m| ReceiverMaskCpu {
                    inside: m,
                    group: o.rmask_group.expect("mask group"),
                }),
                normal_strength: o.ns,
                wrap: o.wrap,
                readability_floor: o.floor,
                emissive: o.emissive.as_ref().map(|e| CpuEmissive {
                    emissive: e,
                    tint_unit: tints[k],
                }),
            };
            let lit = light_sprite(&recv, &o.rgba, &frame);
            let (sw, st): (Vec<Vec<u32>>, Vec<u8>) =
                lit.iter().map(|t| receiver_words(t, true)).unzip();
            let srows: Vec<u32> = lit.iter().map(|t| t.row).collect();
            dump(&dump_dir, &format!("{case}_{}_s{k}", rig.name), &sw);
            let s_t = compare_stream(
                &format!("{label} sprite {k} ({})", o.name),
                &sw,
                &srows,
                o.h,
                &st,
                by[&format!("rle s_tie_{k}")],
                by[&format!("hash s_{k}")],
                by[&format!("clear s_{k}")],
                &[0, 1, 2],
            );
            tally.add(&s_t);
        }
        let stats = by["stats"];
        assert_eq!(
            tally.texels,
            int::<usize>(after(stats, "texels")[0]),
            "{label}: receiver texels"
        );
        assert_eq!(
            tally.ties,
            int::<usize>(after(stats, "ties")[0]),
            "{label}: tie texels"
        );
        report.push((format!("{label} proxymask"), pm_t));
        report.push((label, tally));
    }
    report
}

#[test]
fn lighting_cpu_mirror_matches_reference_fixtures() {
    check_srgb_and_constants();
    let (rigs, calib) = load_rigs();
    assert_eq!(
        rigs.iter().map(|r| r.name).collect::<Vec<_>>(),
        ["rig_ref", "rig_s25", "rig_s05", "rig_m30"]
    );
    check_rig_helpers(&rigs, &calib);
    let objects = load_objects();
    for o in objects.values() {
        assert_eq!(
            o.computed_art_hash(),
            o.art_hash,
            "synthetic art of {}",
            o.name
        );
    }
    let rays = check_shapes(&objects);
    let mut report = Vec::new();
    for case in ["case_drape.plf", "case_house.plf", "case_yard.plf"] {
        report.extend(run_case(case, &objects, &rigs));
    }
    eprintln!("lighting mirror vs reference: {rays} shape rays bit-exact");
    let mut failures = Vec::new();
    for (label, t) in &report {
        eprintln!(
            "  {label}: texels {} ties {} ({:.4}%) tie-band mismatches {} tie-flag diffs {} hash groups {} bad {}",
            t.texels,
            t.ties,
            100.0 * t.ties as f64 / t.texels.max(1) as f64,
            t.tie_mismatch,
            t.flag_diff,
            t.hash_groups,
            t.bad_groups.len()
        );
        if !t.bad_groups.is_empty() {
            failures.push(format!(
                "{label}: outside the tie band, mismatch in {:?}",
                t.bad_groups
            ));
        }
        if t.tie_mismatch != 0 {
            failures.push(format!(
                "{label}: {} tie-band texels differ from the reference (must be 0)",
                t.tie_mismatch
            ));
        }
        if t.flag_diff != 0 {
            failures.push(format!(
                "{label}: {} tie codes differ from the reference (must be 0)",
                t.flag_diff
            ));
        }
        if t.texels == 0 || t.ties * 1000 > t.texels {
            failures.push(format!(
                "{label}: {} tie texels of {} exceed the 0.1% budget",
                t.ties, t.texels
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Every word that may appear in a fixture: record kinds and keys, generic object, rig and case
/// names, and the words of the generated header comments. Game names are never on it.
const ALLOWED_WORDS: &[&str] = &[
    "a",
    "alpha",
    "an",
    "and",
    "angles",
    "are",
    "art",
    "at",
    "b",
    "band",
    "bands",
    "base",
    "below",
    "bias",
    "bits",
    "block",
    "bollard",
    "both",
    "bounce",
    "boundary",
    "box",
    "c",
    "calib",
    "calibration",
    "cam",
    "capsule",
    "card",
    "carve",
    "case",
    "cast",
    "casts",
    "chord",
    "ci",
    "clear",
    "closest",
    "color",
    "conn",
    "connectivity",
    "const",
    "constants",
    "contact",
    "correctly",
    "cover",
    "cpu",
    "curve",
    "cutoff",
    "cylinder",
    "d",
    "dec",
    "decisions",
    "default",
    "deg",
    "dir",
    "down",
    "drape",
    "e",
    "element",
    "ellipsoid",
    "emissive",
    "entry",
    "eps",
    "every",
    "exact",
    "exclude",
    "exit",
    "exporter",
    "exposure",
    "f",
    "fc",
    "feet",
    "figure",
    "fixture",
    "fixtures",
    "flat",
    "floor",
    "foot",
    "footprint",
    "fp",
    "from",
    "fx",
    "fy",
    "g",
    "gable",
    "generic",
    "geom",
    "grid",
    "ground",
    "group",
    "groups",
    "h",
    "hash",
    "hit",
    "hits",
    "hmax",
    "horiz",
    "horizontal",
    "hour",
    "house",
    "hut",
    "i",
    "id",
    "ids",
    "in",
    "inputs",
    "inst",
    "intensity",
    "interval",
    "is",
    "json",
    "k",
    "l",
    "lamp",
    "lattice",
    "lattices",
    "left",
    "light",
    "lighting",
    "lit",
    "low",
    "lower",
    "lr",
    "luma",
    "m",
    "map",
    "mask",
    "mirror",
    "moon",
    "n",
    "names",
    "never",
    "none",
    "norm",
    "normal",
    "ns",
    "numeric",
    "numpy",
    "object",
    "objects",
    "of",
    "ok",
    "on",
    "only",
    "origin",
    "over",
    "par",
    "part",
    "parts",
    "pass",
    "patch",
    "per",
    "pillow",
    "plan",
    "plf",
    "pm",
    "pos",
    "post",
    "proxies",
    "proxy",
    "proxymask",
    "pt",
    "px",
    "py",
    "python",
    "quarter",
    "r",
    "radius",
    "raw",
    "ray",
    "rays",
    "readme",
    "receiver",
    "recipe",
    "recomputed",
    "rect",
    "rects",
    "ref",
    "reference",
    "rel",
    "rgba",
    "rig",
    "rigs",
    "rle",
    "rmask",
    "round",
    "rounded",
    "rounding",
    "run",
    "s",
    "see",
    "seed",
    "sha",
    "shadow",
    "shadowed",
    "shape",
    "shapes",
    "shed",
    "silhouette",
    "sky",
    "slab",
    "slots",
    "snc",
    "srgb",
    "stats",
    "strength",
    "sum",
    "sun",
    "synthetic",
    "t",
    "table",
    "tall",
    "texels",
    "the",
    "thr",
    "tie",
    "tiers",
    "ties",
    "tint",
    "top",
    "tree",
    "ulps",
    "upper",
    "values",
    "w",
    "world",
    "wrap",
    "x",
    "y",
    "yard",
    "z",
];

#[test]
fn lighting_fixtures_are_small_generic_and_provenanced() {
    let total: usize = FILES
        .iter()
        .map(|(_, t)| t.bytes().filter(|b| *b != b'\r').count())
        .sum::<usize>()
        + README.bytes().filter(|b| *b != b'\r').count();
    assert!(
        total <= 300 * 1024,
        "fixtures are {total} bytes (cap 300 KB)"
    );
    for (name, text) in FILES {
        assert!(
            text.contains("lighting_ref.py sha256 48b3bdceeaf0f9e4a14e5762518cb7a0d3ed0db7e233b132a047ad65e818cbc5"),
            "{name}: reference provenance"
        );
        assert!(
            text.contains("lighting_proxies.py sha256 7b56af0b3fd54ce5c4eb87f6d8c8495fd0f58cb501621304c56745e2ef98f5d7"),
            "{name}: proxy provenance"
        );
        assert!(
            text.contains("exporter sha256 "),
            "{name}: exporter provenance"
        );
        // allowlist: every word (letter run) outside numbers, bit patterns and hashes is generic
        for line in text.lines() {
            for tok in line.split_whitespace() {
                // A number or bit pattern needs a digit: a letters-only hex word such as "face"
                // still goes through the allowlist.
                let numeric = tok.chars().any(|c| c.is_ascii_digit())
                    && tok
                        .split(':')
                        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_hexdigit()));
                if tok.starts_with("f:") || tok.starts_with("d:") || numeric {
                    continue;
                }
                for word in tok
                    .split(|c: char| !c.is_ascii_alphabetic())
                    .filter(|w| !w.is_empty())
                {
                    let lw = word.to_ascii_lowercase();
                    assert!(
                        ALLOWED_WORDS.contains(&lw.as_str()),
                        "{name}: word {word:?} (in {tok:?}) is not on the generic allowlist"
                    );
                }
            }
        }
    }
    assert!(README.contains("48b3bdceeaf0f9e4a14e5762518cb7a0d3ed0db7e233b132a047ad65e818cbc5"));
}

/// `normalize(−d.x, −d.y, 1)` in `f32`, left to right (the reference's `L` from `d`).
fn light_vector_from_offset(d: [f32; 2]) -> [f32; 3] {
    let v = [-d[0], -d[1], 1.0f32];
    let len = ((v[0] * v[0] + v[1] * v[1]) + v[2] * v[2]).sqrt();
    [v[0] / len, v[1] / len, v[2] / len]
}

fn ulps(a: f32, b: f32) -> u32 {
    (a.to_bits() as i64 - b.to_bits() as i64).unsigned_abs() as u32
}

#[test]
fn world_space_route_matches_reference_directions() {
    let (rigs, _) = load_rigs();
    for r in &rigs {
        let (theta, elev) = r.angles;
        let l = engine_render::lighting::from_shadow_screen_angle(theta as f32, elev as f32);
        let d =
            engine_render::lighting::shadow_offset_per_height(l).expect("light above the horizon");
        let want = r.rig.lights[0].d;
        assert!(
            ulps(d.x, want[0]) <= 3 && ulps(d.y, want[1]) <= 3,
            "{}: world_space d {:?} vs reference {:?}",
            r.name,
            d,
            want
        );
        assert_eq!(
            bits3(light_vector_from_offset(want)),
            bits3(r.rig.lights[0].l),
            "{}: L from d",
            r.name
        );
    }
}
