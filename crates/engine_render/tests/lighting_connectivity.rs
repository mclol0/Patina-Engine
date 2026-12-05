//! Shadow connectivity (a)-(d) on the CPU mirror (ADR-0007 §4; scope §7.0), for the generic
//! fixtures tree_round, tree_drape, gable_house and figure under the four reference rigs and
//! both lit tiers, against the reference's recorded metrics.
//!
//! - (a) attachment: every shadowed ground component of ≥ 4 px touches the dilated contact
//!   footprint.
//! - (b) direction: the shadow centroid minus the plan centroid is within ±15° of the light's
//!   ground direction.
//! - (c) sun side: no shadowed ground outside the plan swept along the light, or the contact.
//! - (d) projection: with carving off, the mirror's ground shadow equals an independent `f64`
//!   closed form (no shared code) exactly.

mod lighting_fixture;

use engine_render::lighting::LightingSettings;
use engine_render::lighting::ProxyPart;
use engine_render::lighting::cpu::IRect;
use engine_render::lighting::cpu::contact::{
    ContactGeometry, ContactMaskCpu, contact_from_footprint, footprint_parts, footprint_x,
};
use engine_render::lighting::cpu::occlusion::{
    CpuCaster, MapBuild, OcclusionMapCpu, SpriteAlpha, part_shadow_bbox, proxy_mask,
};
use engine_render::lighting::cpu::shapes::part_cover;
use lighting_fixture::metrics::{attachment, independent_projection, plan_shapes, swept};
use lighting_fixture::*;

fn plan_mask(parts: &[ProxyPart], rect: IRect) -> Vec<bool> {
    let mut m = Vec::with_capacity((rect.width() * rect.height()) as usize);
    for y in rect.y0..rect.y1 {
        for x in rect.x0..rect.x1 {
            let o = [x as f32 + 0.5, y as f32 + 0.5, 0.0];
            m.push(
                parts
                    .iter()
                    .any(|p| part_cover(&p.shape, o, [0.0, 0.0, 1.0]).is_some()),
            );
        }
    }
    m
}

fn centroid(m: &[bool], rect: IRect) -> (f64, f64) {
    let (mut sx, mut sy, mut n) = (0.0f64, 0.0f64, 0.0f64);
    let w = rect.width() as usize;
    for (i, &b) in m.iter().enumerate() {
        if b {
            sx += f64::from(rect.x0) + (i % w) as f64 + 0.5;
            sy += f64::from(rect.y0) + (i / w) as f64 + 0.5;
            n += 1.0;
        }
    }
    (sx / n, sy / n)
}

fn word_hash(m: &[bool]) -> u64 {
    whole_hash(m.iter().map(|&b| [u32::from(b)]))
}

#[test]
fn lighting_cpu_connectivity_on_reference_rig_set() {
    let (rigs, _) = load_rigs();
    let objects = load_objects();
    let bias = LightingSettings::default().shadow_bias_px;
    let mut cases = 0;
    let mut report = Vec::new();
    for r in parse(file("connectivity.plf")) {
        assert_eq!(r[0], "conn");
        let o = &objects[r[1]];
        let rig = rigs.iter().find(|x| x.name == r[2]).expect("rig");
        let tier = r[3];
        let d = rig.rig.lights[0].d;
        let label = format!("{} {} {}", r[1], r[2], tier);
        // fixture grid: sprite rect ∪ every casting part's conservative shadow box, padded by 12
        let (px, py) = (o.pivot[0], o.pivot[1]);
        let mut g = [-px, -py, o.w as i32 - px, o.h as i32 - py];
        for p in o.parts.iter().filter(|p| p.casts) {
            let b = part_shadow_bbox(&p.shape, d);
            g = [
                g[0].min(b[0]),
                g[1].min(b[1]),
                g[2].max(b[2]),
                g[3].max(b[3]),
            ];
        }
        let rect = IRect::new(g[0] - 12, g[1] - 12, g[2] + 12, g[3] + 12);
        let gt = after(&r, "grid");
        assert_eq!(
            rect,
            IRect::new(int(gt[0]), int(gt[1]), int(gt[2]), int(gt[3])),
            "{label}: grid"
        );
        let (w, h) = (rect.width() as usize, rect.height() as usize);
        let alpha = o.alpha();
        let caster = CpuCaster {
            foot: [0, 0],
            group: 1,
            parts: &o.parts,
            alpha: SpriteAlpha {
                alpha: &alpha,
                width: o.w,
                height: o.h,
                pivot: o.pivot,
            },
            alpha_cutoff: o.cutoff,
        };
        let uncarved = MapBuild {
            carve: false,
            ..MapBuild::default()
        };
        let (s, snc): (Vec<bool>, Vec<bool>) = match tier {
            "proxymask" => (
                proxy_mask(&[caster], d, rect, bias, [0.0, 0.0]),
                OcclusionMapCpu::build(
                    &[caster],
                    d,
                    rect,
                    &MapBuild {
                        quantise: false,
                        ..uncarved
                    },
                )
                .zq
                .iter()
                .map(|&z| z > bias)
                .collect(),
            ),
            "lit" => (
                OcclusionMapCpu::build(&[caster], d, rect, &MapBuild::default())
                    .zq
                    .iter()
                    .map(|&z| z > bias)
                    .collect(),
                OcclusionMapCpu::build(&[caster], d, rect, &uncarved)
                    .zq
                    .iter()
                    .map(|&z| z > bias)
                    .collect(),
            ),
            t => panic!("tier {t}"),
        };
        assert_eq!(word_hash(&s), hex64(after(&r, "s")[0]), "{label}: shadow S");
        assert_eq!(
            word_hash(&snc),
            hex64(after(&r, "snc")[0]),
            "{label}: uncarved shadow"
        );
        let cast: Vec<ProxyPart> = o.parts.iter().filter(|p| p.casts).copied().collect();
        let foot: Vec<ProxyPart> = footprint_parts(&o.parts).copied().collect();
        let fc = plan_mask(&foot, rect);
        let fp = plan_mask(&cast, rect);
        assert_eq!(
            fc.iter().filter(|b| **b).count(),
            int::<usize>(after(&r, "fc")[0]),
            "{label}: F_contact"
        );
        assert_eq!(
            fp.iter().filter(|b| **b).count(),
            int::<usize>(after(&r, "fp")[0]),
            "{label}: F_plan"
        );

        // (a)
        let a = attachment(&s, &fc, w, h);
        let fa = after(&r, "a");
        assert_eq!(
            [a.components, a.big, a.detached_big, a.detached_specks],
            [int::<u32>(fa[0]), int(fa[1]), int(fa[2]), int(fa[3])],
            "{label}: (a)"
        );
        let pass_a = a.detached_big == 0;
        assert_eq!(pass_a, fa[4] == "1");
        // (b)
        let fb = after(&r, "b");
        let light = f64::from(d[1]).atan2(f64::from(d[0])).to_degrees();
        let (sx, sy) = centroid(&s, rect);
        let (cx, cy) = centroid(&fp, rect);
        let ang = (sy - cy).atan2(sx - cx).to_degrees();
        let diff = (ang - light + 180.0).rem_euclid(360.0) - 180.0;
        let want: [f64; 3] = [
            fb[0].parse().unwrap(),
            fb[1].parse().unwrap(),
            fb[2].parse().unwrap(),
        ];
        assert!(
            (ang - want[0]).abs() <= 0.011,
            "{label}: centroid angle {ang} vs {}",
            want[0]
        );
        assert!(
            (light - want[1]).abs() <= 0.006,
            "{label}: light angle {light} vs {}",
            want[1]
        );
        assert!(
            (diff - want[2]).abs() <= 0.011,
            "{label}: angle difference {diff} vs {}",
            want[2]
        );
        let pass_b = diff.abs() <= 15.0;
        assert_eq!(pass_b, fb[3] == "1", "{label}: (b) verdict");
        // (c)
        let len = (f64::from(d[0]).powi(2) + f64::from(d[1]).powi(2)).sqrt();
        let u = [f64::from(d[0]) / len, f64::from(d[1]) / len];
        let shapes = plan_shapes(&cast);
        let spec = contact_from_footprint(
            footprint_x(&o.parts).expect("footprint"),
            [0, 0],
            &ContactGeometry::REFERENCE,
        );
        let contact = ContactMaskCpu::new(&[spec], rect);
        let mut outside = 0usize;
        for (i, &sh) in s.iter().enumerate() {
            if !sh {
                continue;
            }
            let x = f64::from(rect.x0) + (i % w) as f64 + 0.5;
            let y = f64::from(rect.y0) + (i / w) as f64 + 0.5;
            if !(swept(&shapes, x, y, u) || contact.mask[i]) {
                outside += 1;
            }
        }
        let fcc = after(&r, "c");
        assert_eq!(
            [outside, s.iter().filter(|b| **b).count()],
            [int::<usize>(fcc[0]), int(fcc[1])],
            "{label}: (c)"
        );
        assert_eq!(outside == 0, fcc[2] == "1");
        // (d)
        let mut mism = 0usize;
        let mut self_mism = 0usize;
        let dir = [-d[0], -d[1], 1.0];
        for (i, &v) in snc.iter().enumerate() {
            let xf = (rect.x0 + (i % w) as i32) as f32 + 0.5;
            let yf = (rect.y0 + (i / w) as i32) as f32 + 0.5;
            let ind =
                independent_projection(&o.parts, d, f64::from(xf), f64::from(yf), f64::from(bias));
            mism += usize::from(ind != v);
            let cf =
                o.parts.iter().filter(|p| p.casts).any(|p| {
                    part_cover(&p.shape, [xf, yf, 0.0], dir).is_some_and(|(_, t1)| t1 > bias)
                });
            self_mism += usize::from(cf != v);
        }
        let fd = after(&r, "d");
        assert_eq!(
            [mism, self_mism, snc.iter().filter(|b| **b).count()],
            [int::<usize>(fd[0]), int(fd[1]), int(fd[2])],
            "{label}: (d)"
        );
        assert_eq!(
            mism, 0,
            "{label}: (d) the mirror must equal the independent closed form"
        );
        let pass = pass_a && pass_b && outside == 0 && mism == 0;
        assert_eq!(pass, after(&r, "pass")[0] == "1", "{label}: verdict");
        assert!(pass, "{label}: connectivity fails");
        report.push(format!(
            "{label}: components {} diff {diff:.2} deg, shadow {} px",
            a.components,
            s.iter().filter(|b| **b).count()
        ));
        cases += 1;
    }
    assert_eq!(cases, 32, "4 fixtures x 4 rigs x 2 tiers");
    for l in report {
        eprintln!("  {l}");
    }
}
