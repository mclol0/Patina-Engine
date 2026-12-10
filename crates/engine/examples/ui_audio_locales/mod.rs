//! Locale switching for the retained UI sample. The UI tree owns its message bindings.
use engine::input::{InputState, KeyCode};
use engine::prelude::Resources;
use engine::text::i18n::{Localizer, Message};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Menu {
    pub commands: [Message; 5],
    pub replies: [Message; 5],
    pub welcome: Message,
    pub turn: Message,
    pub title: Message,
    pub back: Message,
    pub place: Message,
    pub region: Message,
}

pub(super) fn menu() -> Menu {
    serde_json::from_str(include_str!("content/menu.json")).expect("bundled message bindings")
}

pub(super) fn catalog() -> Localizer {
    let en = "en".parse().unwrap();
    let mut locale = Localizer::new(en);
    for (id, text) in [
        ("en", include_str!("en.ftl")),
        ("es", include_str!("es.ftl")),
    ] {
        locale
            .load(id.parse().unwrap(), text.to_owned())
            .expect("bundled catalog");
    }
    locale
}

pub(super) fn input(res: &mut Resources) {
    let Some(input) = res.get::<InputState>() else {
        return;
    };
    let switch = input.key_just_pressed(KeyCode::KeyL);
    let pseudo = input.key_just_pressed(KeyCode::KeyP);
    if let Some(locale) = res.get_mut::<Localizer>() {
        if switch {
            let language = if locale.locale().language.as_str() == "en" {
                "es"
            } else {
                "en"
            };
            locale.select(language.parse().unwrap());
            log::info!("UI language: {language}");
        }
        if pseudo {
            locale.set_pseudo(!locale.is_pseudo());
            log::info!("Pseudo locale: {}", locale.is_pseudo());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::text::{BmFont, LayoutOptions, layout_text, parse_markup};

    #[test]
    fn both_locales_and_pseudo_fit_the_sample_panels_with_real_bitmap_glyphs() {
        let (_, fnt) = super::super::pixel_font(false);
        let font = BmFont::parse(&fnt).unwrap();
        let mut locale = catalog();
        let menu = menu();
        let interpolated = parse_markup("Hello \u{2068}Pip\u{2069}!", |_| None);
        let layout = layout_text(&font, &interpolated, &LayoutOptions::default());
        assert_eq!(layout.chars.iter().collect::<String>(), "Hello Pip!");
        assert_eq!(engine::text::plain_text(&interpolated), "Hello Pip!");
        for lang in ["en", "es"] {
            locale.select(lang.parse().unwrap());
            for pseudo in [false, true] {
                locale.set_pseudo(pseudo);
                for message in &menu.commands {
                    let label = locale.get(message);
                    assert!(label.chars().all(|ch| font.glyph(ch).is_some()), "{label}");
                    let size = layout_text(
                        &font,
                        &parse_markup(&label, |_| None),
                        &LayoutOptions::default(),
                    )
                    .size;
                    assert!(
                        size.x <= super::super::COMMAND_WIDTH - 6 && size.y <= 26,
                        "{label}: {size:?}"
                    );
                }
                for message in std::iter::once(&menu.welcome).chain(&menu.replies) {
                    let label = locale.get(message);
                    let options = LayoutOptions {
                        max_width: Some(super::super::DIALOGUE_WIDTH - 36),
                        line_spacing: 2,
                        ..Default::default()
                    };
                    let layout = layout_text(
                        &font,
                        &parse_markup(&label, |_| Some(engine::core::Color::WHITE)),
                        &options,
                    );
                    assert!(
                        layout.chars.iter().all(|ch| font.glyph(*ch).is_some()),
                        "{label}"
                    );
                    assert!(layout.size.y <= 41, "{label}: {:?}", layout.size);
                }
            }
        }
    }
}
