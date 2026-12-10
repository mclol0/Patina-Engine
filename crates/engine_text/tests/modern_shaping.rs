#![cfg(feature = "modern-text")]
use engine_text::modern::{Alignment, FontStack, ShapeStyle};

fn stack() -> FontStack {
    FontStack::new(
        "en",
        &[
            "Patina Demo Latin",
            "Patina Demo Arabic",
            "Patina Demo Hebrew",
            "Patina Demo Devanagari",
            "Patina Demo Japanese",
        ],
        [
            include_bytes!("../../../testdata/fonts/modern/latin.ttf").as_slice(),
            include_bytes!("../../../testdata/fonts/modern/arabic.ttf").as_slice(),
            include_bytes!("../../../testdata/fonts/modern/hebrew.ttf").as_slice(),
            include_bytes!("../../../testdata/fonts/modern/devanagari.ttf").as_slice(),
            include_bytes!("../../../testdata/fonts/modern/japanese.ttf").as_slice(),
        ]
        .map(<[u8]>::to_vec),
    )
    .unwrap()
}
#[test]
fn bidi_fallback_combining_clusters_and_original_byte_offsets() {
    let mut fonts = stack();
    let text = "Café A\u{301} مرحبا 123 שלום\r\nनमस्ते 世界";
    let shaped = fonts.shape(text, ShapeStyle::default()).unwrap();
    assert_eq!(shaped.lines.len(), 2);
    let glyphs: Vec<_> = shaped.lines.iter().flat_map(|l| &l.glyphs).collect();
    let faces: std::collections::HashSet<_> = glyphs
        .iter()
        .map(|g| g.physical.cache_key.font_id)
        .collect();
    assert_eq!(faces.len(), 5);
    for g in &glyphs {
        assert!(
            g.physical.cache_key.glyph_id > 0,
            "missing glyph for {:?}",
            &text[g.cluster.clone()]
        );
        assert!(text.get(g.cluster.clone()).is_some());
    }
    assert!(
        glyphs
            .iter()
            .any(|g| &text[g.cluster.clone()] == "A\u{301}")
    );
    assert!(glyphs.windows(2).any(|pair| pair[0].level % 2 == 1
        && pair[1].level % 2 == 1
        && pair[0].cluster.start > pair[1].cluster.start));
    let second = text.find("नमस्ते").unwrap();
    assert!(
        shaped.lines[1]
            .glyphs
            .iter()
            .all(|g| g.cluster.start >= second)
    );
    let conjunct = fonts.shape("क्ष", ShapeStyle::default()).unwrap();
    assert!(
        conjunct.lines[0]
            .glyphs
            .iter()
            .any(|g| g.cluster == (0.."क्ष".len()))
    );
}
#[test]
fn cjk_wrap_rtl_start_and_scale_respond_to_authored_width() {
    let mut f = stack();
    let compact = ShapeStyle {
        width: Some(38.),
        ..Default::default()
    };
    let japanese = f.shape("日本語設定文字図書館", compact).unwrap();
    assert!(japanese.lines.len() >= 4);
    assert!(japanese.lines.iter().all(|l| l.width <= 38.1));
    let right = f
        .shape(
            "שלום",
            ShapeStyle {
                width: Some(240.),
                ..compact
            },
        )
        .unwrap();
    let left = f
        .shape(
            "שלום",
            ShapeStyle {
                width: Some(240.),
                align: Alignment::End,
                ..compact
            },
        )
        .unwrap();
    assert!(right.lines[0].rtl);
    assert!(right.lines[0].glyphs[0].physical.x > left.lines[0].glyphs[0].physical.x + 100);
    let normal = f.shape("Café", ShapeStyle::default()).unwrap();
    let large = f
        .shape(
            "Café",
            ShapeStyle {
                font_size: 32.,
                line_height: 44.,
                ..Default::default()
            },
        )
        .unwrap();
    assert!((large.size.x / normal.size.x - 2.).abs() < 0.05);
    assert_eq!(large.size.y, normal.size.y * 2.);
}
#[test]
fn invalid_metrics_and_fonts_report_errors() {
    assert!(FontStack::new("en", &["absent"], [vec![0; 10]]).is_err());
    let mut f = stack();
    assert!(
        f.shape(
            "invalid",
            ShapeStyle {
                width: Some(f32::NAN),
                ..Default::default()
            }
        )
        .is_err()
    );
}
