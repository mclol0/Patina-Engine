//! Screen-fit checks against the L0 reference (L2a addendum §4, tests 1, 3 and 5): the
//! reference's `screen_fit` values on generic synthetic objects and near misses, the building row
//! helper, and every base object passing every check the tool runs.

mod fixture;

use fixture::{FitObject, Kind, load_screenfit, png_rgba};
use patina_proxy_fit::check::check_object;
use patina_proxy_fit::project::screen_masks;
use patina_proxy_fit::rows::{Gable, GableRows, RowsError, fit_building, gable_rows};
use patina_proxy_fit::screenfit::{FitInput, ScreenFit, screen_fit};
use patina_proxy_fit::sha256;
use patina_proxy_fit::sidecar::{Axis, Class, MAX_PARTS};
use patina_proxy_fit::sprite::mask_bbox;

fn fit(o: &FitObject) -> ScreenFit {
    let sprite = o.sprite();
    let pivot = sprite.pivot_px().expect("opaque texels");
    let rows = o.art_rows();
    let exc = o.exception.then_some(fixture::EXCEPTION);
    screen_fit(
        &sprite,
        &FitInput {
            parts: &o.parts,
            class: o.class,
            art_rows: rows.as_ref(),
            attachment_exception: exc,
            pivot,
            texel_scale: 1.0,
        },
    )
    .unwrap_or_else(|e| panic!("{}: {e}", o.name))
}

fn bits(v: Option<f64>) -> Option<u64> {
    v.map(f64::to_bits)
}

#[test]
fn screenfit_matches_reference_on_synthetic_objects() {
    let objs = load_screenfit();
    assert!(objs.len() >= 19, "{} fixture objects", objs.len());
    let mut near = 0;
    for o in &objs {
        let n = o.name;
        let s = o.sprite();
        let alpha: Vec<u8> = s.rgba.chunks(4).map(|p| p[3]).collect();
        assert_eq!(
            sha256::hex_digest(&alpha),
            o.alpha_sha256,
            "{n}: alpha digest"
        );
        // the pivot rule on the art equals the reference's (and the authored pivot)
        assert_eq!(s.pivot_px(), Some(o.want.pivot), "{n}: pivot");
        assert_eq!(o.pivot, o.want.pivot, "{n}: authored pivot");
        let f = fit(o);
        let w = &o.want;
        assert_eq!(f.opaque_px, w.opaque, "{n}: opaque px");
        assert_eq!(f.pivot_px, w.pivot, "{n}: pivot_px");
        assert_eq!(f.art_bbox, w.art_bbox, "{n}: art bbox");
        assert_eq!(f.caster, w.caster, "{n}: caster");
        assert_eq!(f.pass, w.pass, "{n}: pass");
        if !w.caster {
            assert!(f.i_bbox.is_none() && f.attachment.is_none(), "{n}: flat");
            assert!(f.note.is_some(), "{n}: flat note");
            continue;
        }
        let (c1, wi) = (f.i_bbox.as_ref().expect("i"), w.i.as_ref().expect("want i"));
        assert_eq!(c1.art_bbox_ltrb, wi.art, "{n}: (i) art bbox");
        assert_eq!(c1.proxy_bbox_ltrb, wi.proxy, "{n}: (i) proxy bbox");
        assert_eq!(c1.raw_proxy_bbox_ltrb, wi.raw, "{n}: (i) raw bbox");
        assert_eq!(c1.edge_diffs, Some(wi.diffs), "{n}: (i) diffs");
        assert_eq!(c1.max_abs, Some(wi.max_abs), "{n}: (i) max abs");
        assert_eq!(c1.pass, wi.pass, "{n}: (i) pass");

        let (c2, wii) = (
            f.ii_outside.as_ref().expect("ii"),
            w.ii.as_ref().expect("want ii"),
        );
        assert_eq!(c2.applies, wii.applies, "{n}: (ii) applies");
        assert_eq!(c2.uncarved_px_outside_art, wii.count, "{n}: (ii) outside");
        assert_eq!(
            c2.fraction.to_bits(),
            wii.fraction.to_bits(),
            "{n}: (ii) fraction"
        );
        assert_eq!(c2.pass, wii.pass, "{n}: (ii) pass");

        let (c3, wiii) = (
            f.iii_uncovered.as_ref().expect("iii"),
            w.iii.as_ref().expect("want iii"),
        );
        assert_eq!(c3.applies, wiii.applies, "{n}: (iii) applies");
        assert_eq!(
            Some(c3.carved_parts),
            wiii.carved,
            "{n}: (iii) carved parts"
        );
        assert_eq!(c3.uncovered_px, wiii.count, "{n}: (iii) uncovered");
        assert_eq!(
            c3.fraction.to_bits(),
            wiii.fraction.to_bits(),
            "{n}: (iii) fraction"
        );
        assert_eq!(c3.pass, wiii.pass, "{n}: (iii) pass");

        let (at, wa) = (
            f.attachment.as_ref().expect("att"),
            w.att.as_ref().expect("want att"),
        );
        assert_eq!(at.ground_casting_parts, wa.parts, "{n}: ground parts");
        assert_eq!(bits(at.max_front_y), bits(wa.front), "{n}: max front y");
        assert_eq!(at.raw_lowest_row, wa.lowest, "{n}: raw lowest row");
        assert_eq!(at.foot_row, wa.foot, "{n}: foot row");
        assert_eq!(at.pass, wa.pass, "{n}: attachment pass");
        assert_eq!(
            at.exception.is_some(),
            wa.exception,
            "{n}: exception echoed"
        );
        if let Some(e) = &at.exception {
            assert_eq!(e, fixture::EXCEPTION);
        }

        match (&f.iv_building_rows, &w.iv) {
            (None, None) => assert_ne!(o.class, Class::Building, "{n}"),
            (Some(c4), Some((rows, pass))) => {
                let got = [
                    &c4.rows.wall_base,
                    &c4.rows.eave,
                    &c4.rows.apex,
                    &c4.rows.back_ridge,
                ];
                for (k, (g, want)) in got.iter().zip(rows).enumerate() {
                    assert_eq!(g.art, want.art, "{n}: (iv) row {k} art");
                    assert_eq!(
                        g.proxy.to_bits(),
                        want.proxy.to_bits(),
                        "{n}: (iv) row {k} proxy"
                    );
                    assert_eq!(
                        g.diff.to_bits(),
                        want.diff.to_bits(),
                        "{n}: (iv) row {k} diff"
                    );
                }
                assert_eq!(c4.pass, *pass, "{n}: (iv) pass");
            }
            (a, b) => panic!("{n}: (iv) {a:?} vs {b:?}"),
        }

        // near misses: the target check flips against the base (or holds, as recorded), and
        // exactly the recorded checks change
        if let Kind::Near {
            base,
            target,
            flips,
            changed,
        } = &o.kind
        {
            near += 1;
            let b = objs.iter().find(|x| x.name == *base).expect("base");
            let fb = fit(b);
            assert!(fb.pass, "{n}: base {base} passes");
            let flags = |s: &ScreenFit| {
                [
                    ("i", s.i_bbox.as_ref().map(|c| c.pass)),
                    ("ii", s.ii_outside.as_ref().map(|c| c.pass)),
                    ("iii", s.iii_uncovered.as_ref().map(|c| c.pass)),
                    ("attachment", s.attachment.as_ref().map(|c| c.pass)),
                    ("iv", s.iv_building_rows.as_ref().map(|c| c.pass)),
                ]
            };
            let (fv, fbase) = (flags(&f), flags(&fb));
            let mut ch: Vec<&str> = Vec::new();
            for ((k, a), (_, b)) in fv.iter().zip(&fbase) {
                if a != b {
                    ch.push(k);
                }
                if k == target {
                    assert_eq!(
                        *b == Some(true) && *a == Some(false),
                        *flips,
                        "{n}: target {k}"
                    );
                }
            }
            ch.sort_unstable();
            let mut want = changed.clone();
            want.sort_unstable();
            assert_eq!(ch, want, "{n}: changed checks");
        }
    }
    assert_eq!(near, 8, "near-miss cases");
}

#[test]
fn building_row_helper_reproduces_rows() {
    let objs = load_screenfit();
    let mut seen = [0, 0];
    for o in objs.iter().filter(|o| o.class == Class::Building) {
        let n = o.name;
        let g = o.parts.iter().find_map(Gable::of).expect("gable");
        let pivot = o.sprite().pivot_px().expect("pivot");
        let rows = gable_rows(&g, f64::from(pivot[1]));
        // helper ∘ gable_rows is the identity, on both axes
        let cols = [
            (g.x0 + f64::from(pivot[0])) as i32,
            (g.x1 + f64::from(pivot[0])) as i32 - 1,
        ];
        let ridge_h = (g.axis == Axis::X).then_some(g.ridge);
        let back = fit_building(&rows, cols, g.axis, ridge_h, pivot)
            .unwrap_or_else(|e| panic!("{n}: {e}"));
        assert_eq!(back, g, "{n}: helper reproduces the gable");
        assert_eq!(gable_rows(&back, f64::from(pivot[1])), rows, "{n}: rows");
        match g.axis {
            Axis::Y => {
                seen[0] += 1;
                // the scope's depth formula
                let depth = (rows.wall_base - rows.back_ridge) - g.ridge;
                assert_eq!(depth, g.y1 - g.y0, "{n}: depth");
            }
            Axis::X => {
                seen[1] += 1;
                assert_eq!(rows.apex, rows.back_ridge, "{n}: axis x ridge line");
                let cy = (g.y0 + g.y1) / 2.0;
                assert_eq!(rows.apex, f64::from(pivot[1]) + cy - g.ridge, "{n}: cy");
            }
        }
        // the projected gable alone spans exactly its rows: top = back ridge (axis Y) or the ridge
        // line (axis X), exclusive bottom = wall base
        let gp = engine_render::lighting::ProxyPart::new(g.to_part().shape());
        let m = screen_masks(&[gp], o.w, o.h, pivot, 1.0);
        let b = mask_bbox(&m.parts[0], o.w, o.h).expect("gable covers texels");
        assert_eq!(f64::from(b.y1), rows.wall_base, "{n}: wall base row");
        assert_eq!(f64::from(b.y0), rows.back_ridge, "{n}: top row");
        // the author's rows are the projected rows on the base objects
        if matches!(o.kind, Kind::Base) {
            let a = o.rows.expect("rows");
            assert_eq!(
                [rows.wall_base, rows.eave, rows.apex, rows.back_ridge],
                a.map(f64::from),
                "{n}: authored rows"
            );
        }
    }
    assert!(seen[0] >= 2 && seen[1] >= 1, "both axes covered: {seen:?}");

    // the helper's X extents are relative to the 1x pivot rule; an odd x0 + x1 rounds it up
    let odd = objs
        .iter()
        .find(|o| o.name == "block_odd")
        .expect("block_odd");
    let s = odd.sprite();
    let bb = s.opaque_bbox().expect("bbox");
    assert_eq!((bb.x0 + bb.x1) % 2, 1, "odd x0 + x1");
    let piv = s.pivot_px().expect("pivot");
    assert_eq!(piv, odd.want.pivot, "the reference's pivot");
    let odd_rows = GableRows {
        wall_base: f64::from(bb.y1),
        eave: f64::from(bb.y1) - 4.0,
        apex: f64::from(bb.y1) - 8.0,
        back_ridge: f64::from(bb.y0),
    };
    let g = fit_building(&odd_rows, [bb.x0, bb.x1 - 1], Axis::Y, None, piv).expect("gable");
    let px = odd.want.pivot[0];
    assert_eq!((g.x0, g.x1), (f64::from(bb.x0 - px), f64::from(bb.x1 - px)));
    assert_eq!(gable_rows(&g, f64::from(piv[1])), odd_rows);

    // the clinic-numbered gable at wall base 210 (r2: x -106..106, y -85..-12, eave 70, ridge 133)
    let house = objs
        .iter()
        .find(|o| o.name == "gable_house")
        .expect("gable_house");
    let pivot = house.sprite().pivot_px().expect("pivot");
    assert_eq!(pivot, [136, 222]);
    let rows = GableRows {
        wall_base: 210.0,
        eave: 140.0,
        apex: 77.0,
        back_ridge: 4.0,
    };
    let g = fit_building(&rows, [30, 241], Axis::Y, None, pivot).expect("gable");
    assert_eq!(
        (g.x0, g.x1, g.y0, g.y1, g.eave, g.ridge),
        (-106.0, 106.0, -85.0, -12.0, 70.0, 133.0)
    );
    assert_eq!(Some(g), house.parts.iter().find_map(Gable::of));

    // errors: no depth, eave above ridge, axis X ridge rows and ridge height
    let flat = GableRows {
        back_ridge: 77.0,
        ..rows
    };
    assert!(matches!(
        fit_building(&flat, [30, 241], Axis::Y, None, pivot),
        Err(RowsError::NoDepth(_))
    ));
    let low_ridge = GableRows { eave: 60.0, ..rows };
    assert!(matches!(
        fit_building(&low_ridge, [30, 241], Axis::Y, None, pivot),
        Err(RowsError::EaveAboveRidge { .. })
    ));
    assert!(matches!(
        fit_building(&rows, [30, 241], Axis::X, Some(40.0), pivot),
        Err(RowsError::AxisXRidgeRows { .. })
    ));
    let xr = GableRows { apex: 4.0, ..rows };
    assert!(matches!(
        fit_building(&xr, [30, 241], Axis::X, None, pivot),
        Err(RowsError::AxisXNeedsRidgeHeight)
    ));
    assert!(matches!(
        fit_building(&rows, [241, 30], Axis::Y, None, pivot),
        Err(RowsError::WallColumns(_))
    ));
}

#[test]
fn proxy_coverage_engine() {
    let objs = load_screenfit();
    let mut n = 0;
    for o in objs.iter().filter(|o| matches!(o.kind, Kind::Base)) {
        n += 1;
        let png = png_rgba(&o.sprite());
        let obj = o.object(&png);
        assert!(obj.proxy.len() <= MAX_PARTS, "{}: part cap", o.name);
        let parts = obj.proxy_parts().expect("the tool's part cap");
        assert_eq!(parts.len(), o.parts.len());
        let proxy = obj
            .to_light_proxy(|_| unreachable!("no mask"))
            .unwrap_or_else(|e| panic!("{}: {e}", o.name));
        assert_eq!(proxy.validate(), Ok(()), "{}", o.name);
        let rep =
            check_object(&obj, &png, None, None).unwrap_or_else(|e| panic!("{}: {e}", o.name));
        assert!(rep.failures.is_empty(), "{}: {:?}", o.name, rep.failures);
        assert!(rep.screenfit.pass, "{}", o.name);
        // the tool's report equals the direct check
        assert_eq!(rep.screenfit, fit(o), "{}", o.name);
    }
    assert!(n >= 11, "{n} base objects");
}
