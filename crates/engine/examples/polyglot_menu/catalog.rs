use engine::text::i18n::{Argument, Localizer, Message};
#[cfg(feature = "modern-text")]
use engine::text::modern::FontStack;
pub(super) const IDS: [&str; 3] = ["en", "ja", "ar"];
#[cfg(feature = "modern-text")]
pub(super) const FACES: [&str; 3] = [
    "Patina Demo Latin",
    "Patina Demo Japanese",
    "Patina Demo Arabic",
];
#[cfg(feature = "modern-text")]
pub(super) const FONT_FILES: [&[u8]; 3] = [
    include_bytes!("../../../../testdata/fonts/modern/latin.ttf"),
    include_bytes!("../../../../testdata/fonts/modern/japanese.ttf"),
    include_bytes!("../../../../testdata/fonts/modern/arabic.ttf"),
];
#[cfg(feature = "modern-text")]
pub(super) fn font_stack() -> FontStack {
    FontStack::new("en", &FACES, FONT_FILES.map(|bytes| bytes.to_vec())).expect("bundled OFL faces")
}
pub(super) fn new() -> Localizer {
    let mut loc = Localizer::new("en".parse().unwrap());
    let texts = [
        include_str!("locales/en.ftl"),
        include_str!("locales/ja.ftl"),
        include_str!("locales/ar.ftl"),
    ];
    for (id, ftl) in IDS.into_iter().zip(texts) {
        loc.load(id.parse().unwrap(), ftl.into())
            .expect("complete Fluent resource");
    }
    loc
}
pub(super) fn scale(percent: u32) -> Message {
    let mut message = Message::new("library-scale");
    message
        .args
        .insert("percent".into(), Argument::Number(f64::from(percent)));
    message
}
pub(super) fn dialogue(loan: bool, name: &str) -> Message {
    if loan {
        let mut message = Message::new("library-loan");
        message
            .args
            .insert("name".into(), Argument::Text(name.to_owned()));
        return message;
    }
    Message::new("library-welcome")
}

#[cfg(all(test, feature = "modern-text"))]
mod tests {
    use super::*;
    use engine::text::modern::ShapeStyle;
    use serde::Deserialize;
    #[derive(Deserialize)]
    struct Reference {
        text: String,
        units: u32,
        glyphs: Vec<(u16, usize, i32, i32)>,
    }
    #[test]
    fn real_localized_signs_match_native_harfbuzz_glyph_ids_clusters_and_advances() {
        let oracles: Vec<Reference> = serde_json::from_str(include_str!("reference.json")).unwrap();
        let mut fonts = font_stack();
        let mut localizer = new();
        for (locale, reference) in IDS.into_iter().zip(oracles) {
            localizer.select(locale.parse().unwrap());
            assert_eq!(
                localizer.get(&Message::new("library-title")),
                reference.text
            );
            for size in [30., 60.] {
                let layout = fonts
                    .shape(
                        &reference.text,
                        ShapeStyle {
                            font_size: size,
                            line_height: size * 1.22,
                            ..Default::default()
                        },
                    )
                    .unwrap();
                let mut actual = layout.lines[0].glyphs.iter().collect::<Vec<_>>();
                let mut expected = reference.glyphs.clone();
                // A combining dot can lie to the right of its base even if the shaper emitted it first.
                expected.sort_by_key(|&(id, cluster, _, _)| (cluster, id));
                actual.sort_by_key(|g| (g.cluster.start, g.physical.cache_key.glyph_id));
                assert_eq!(actual.len(), reference.glyphs.len());
                for (g, (id, cluster, advance, x)) in actual.into_iter().zip(&expected) {
                    let face = fonts
                        .font_system()
                        .db()
                        .face(g.physical.cache_key.font_id)
                        .unwrap();
                    let family = FACES[IDS.iter().position(|s| *s == locale).unwrap()];
                    assert!(face.families.iter().any(|(n, _)| n == family));
                    let xpos = g.physical.x as f32 + g.physical.cache_key.x_bin.as_float();
                    assert!(
                        (xpos - *x as f32 * size / reference.units as f32).abs() <= 1.0,
                        "{locale}: glyph {id} at {xpos}, HarfBuzz units {x} at size {size}"
                    );
                    assert_eq!(
                        (g.physical.cache_key.glyph_id, g.cluster.start),
                        (*id, *cluster),
                        "{locale} at {size}"
                    );
                    assert!(
                        (g.advance - *advance as f32 * size / reference.units as f32).abs() < 0.1,
                        "{locale} at {size}: {}",
                        g.advance
                    );
                }
            }
        }
    }
}
