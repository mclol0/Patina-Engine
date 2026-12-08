//! Receiver-mask rule and reader (L2a addendum §4, test 7): the rule equals the reference's
//! `receiver_mask` on boundary bytes; the reader thresholds the red byte > 127 and rejects
//! coloured masks.

mod fixture;

use fixture::{
    after, file, flag, int, load_screenfit, parse, png_grey, png_rgb, png_rgba, rle_decode,
};
use patina_proxy_fit::check::check_object;
use patina_proxy_fit::mask::{MaskError, MaskRule, check_mask, read_mask};
use patina_proxy_fit::sidecar::MaskDesc;
use patina_proxy_fit::sprite::Sprite;

struct MaskFixture {
    rule: String,
    grid: Sprite,
    inside: Vec<bool>,
    reader_bytes: Vec<u8>,
    reader_inside: Vec<bool>,
    coloured: ([u8; 3], u8),
}

fn load() -> MaskFixture {
    let recs = parse(file("mask.plf"));
    let rec = |k: &str| {
        recs.iter()
            .find(|r| r[0] == k)
            .unwrap_or_else(|| panic!("{k}"))
    };
    let rule = rec("mask_rule")[1..].join(" ");
    let g = rec("grid");
    let (w, h): (u32, u32) = (int(after(g, "w")[0]), int(after(g, "h")[0]));
    let n = (w * h) as usize;
    let stream = |name: &str| -> Vec<i64> {
        let r = recs
            .iter()
            .find(|r| r[0] == "rle" && r[1] == name)
            .unwrap_or_else(|| panic!("{name}"));
        rle_decode(&r[3..], int(r[2]))
    };
    let ch: Vec<Vec<i64>> = ["grid_r", "grid_g", "grid_b", "grid_a"]
        .iter()
        .map(|c| stream(c))
        .collect();
    let mut rgba = Vec::with_capacity(n * 4);
    for i in 0..n {
        for c in &ch {
            rgba.push(c[i] as u8);
        }
    }
    let inside = stream("rule_inside").iter().map(|&v| v != 0).collect();
    let rd = rec("reader");
    let rn: usize = int(after(rd, "w")[0]);
    let reader_bytes = after(rd, "bytes")[..rn].iter().map(|t| int(t)).collect();
    let reader_inside = after(rd, "inside")[..rn].iter().map(|t| flag(t)).collect();
    let c = rec("coloured");
    let rgb = after(c, "rgb");
    MaskFixture {
        rule,
        grid: Sprite::new(w, h, rgba).expect("grid"),
        inside,
        reader_bytes,
        reader_inside,
        coloured: (
            [int(rgb[0]), int(rgb[1]), int(rgb[2])],
            int(after(c, "luma")[0]),
        ),
    }
}

#[test]
fn receiver_mask_rule_matches_reference() {
    let f = load();
    assert_eq!(f.rule, "alpha > 8 and R >= G and R < 180");
    let rule = MaskRule::parse(&f.rule).expect("rule");
    let got = rule.derive(&f.grid);
    assert_eq!(got, f.inside, "rule vs reference receiver_mask");
    // the grid holds every boundary: alpha 8/9, R = G - 1, G, G + 1, R 179/180
    let px: Vec<[u8; 4]> = f
        .grid
        .rgba
        .chunks(4)
        .map(|p| [p[0], p[1], p[2], p[3]])
        .collect();
    for a in [8, 9] {
        assert!(px.iter().any(|p| p[3] == a), "alpha {a}");
    }
    for r in [179, 180] {
        assert!(px.iter().any(|p| p[0] == r && p[3] > 8), "R {r}");
    }
    for dg in [-1i16, 0, 1] {
        assert!(
            px.iter()
                .any(|p| i16::from(p[1]) - i16::from(p[0]) == dg && p[3] > 8),
            "G - R = {dg}"
        );
    }
    assert!(f.inside.iter().any(|&v| v) && f.inside.iter().any(|&v| !v));

    // the reader: an L PNG decodes to R = G = B and reads byte > 127, as the reference's
    // convert("L") > 127 does
    let n = f.reader_bytes.len() as u32;
    let png = png_grey(n, 1, &f.reader_bytes);
    let m = Sprite::from_png(&png).expect("grey png");
    assert_eq!(read_mask(&m).expect("greyscale"), f.reader_inside);
    let at = |b: u8| {
        f.reader_bytes
            .iter()
            .position(|&x| x == b)
            .expect("byte present")
    };
    assert!(!f.reader_inside[at(127)] && f.reader_inside[at(128)]);

    // a mask image equal to the rule passes check_mask with the rule's inside count
    let bytes: Vec<u8> = got.iter().map(|&b| if b { 255 } else { 0 }).collect();
    let mpng = png_grey(f.grid.width, f.grid.height, &bytes);
    let ms = Sprite::from_png(&mpng).expect("mask png");
    assert_eq!(
        check_mask(&rule, &f.grid, &ms),
        Ok(got.iter().filter(|&&v| v).count())
    );
    // one texel flipped is a mismatch; bytes 127 / 128 are the threshold
    let mut off = bytes.clone();
    let i = got.iter().position(|&v| v).expect("inside texel");
    off[i] = 127;
    let ms = Sprite::from_png(&png_grey(f.grid.width, f.grid.height, &off)).expect("png");
    assert_eq!(
        check_mask(&rule, &f.grid, &ms),
        Err(MaskError::Mismatch { texels: 1 })
    );
    off[i] = 128;
    let ms = Sprite::from_png(&png_grey(f.grid.width, f.grid.height, &off)).expect("png");
    assert!(check_mask(&rule, &f.grid, &ms).is_ok());
}

#[test]
fn coloured_mask_is_rejected() {
    let f = load();
    let ([r, g, b], luma) = f.coloured;
    // why: the engine reads red > 127, the reference luma > 127; they disagree here
    assert!(r > 127 && luma <= 127);
    let png = png_rgb(1, 1, &[r, g, b]);
    let m = Sprite::from_png(&png).expect("rgb png");
    assert_eq!(read_mask(&m), Err(MaskError::Coloured { x: 0, y: 0 }));

    // the same through check_object: a mask on a fixture tree, coloured in one texel
    let objs = load_screenfit();
    let tree = objs
        .iter()
        .find(|o| o.name == "tree_drape")
        .expect("tree_drape");
    let sprite = tree.sprite();
    let rule = "alpha > 8 and R >= G and R < 180";
    let inside = MaskRule::parse(rule).expect("rule").derive(&sprite);
    let mut rgb: Vec<u8> = inside
        .iter()
        .flat_map(|&v| if v { [255u8; 3] } else { [0u8; 3] })
        .collect();
    let png_art = png_rgba(&sprite);
    let mut obj = tree.object(&png_art);
    obj.receiver_mask = Some(MaskDesc {
        group: "wood".into(),
        rule: rule.into(),
        path: "masks/tree_drape.png".into(),
    });
    let grey = png_rgb(sprite.width, sprite.height, &rgb);
    let ok = check_object(&obj, &png_art, Some(&grey), None).expect("checks");
    assert!(ok.failures.is_empty(), "{:?}", ok.failures);
    assert_eq!(ok.mask_inside, Some(inside.iter().filter(|&&v| v).count()));
    rgb[3 * 17] = 200;
    rgb[3 * 17 + 1] = 50;
    rgb[3 * 17 + 2] = 50;
    let coloured = png_rgb(sprite.width, sprite.height, &rgb);
    let rep = check_object(&obj, &png_art, Some(&coloured), None).expect("checks");
    assert!(
        rep.failures.iter().any(|f| f.starts_with("coloured mask")),
        "{:?}",
        rep.failures
    );
    // wrong size
    let small = png_grey(2, 2, &[0, 255, 0, 255]);
    let rep = check_object(&obj, &png_art, Some(&small), None).expect("checks");
    assert!(
        rep.failures.iter().any(|f| f.starts_with("mask is 2x2")),
        "{:?}",
        rep.failures
    );
}
