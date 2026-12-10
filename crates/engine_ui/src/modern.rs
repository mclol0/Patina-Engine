//! Retained labels and editable fields backed by an application-supplied OpenType stack.
//! Register the theme style names to shape. Other styles continue to use their bitmap font.
use crate::{Dim, IRect, UiContext, UiId, UiSettings, UiTheme, UiTree, Widget};
use engine_assets::AssetServer;
use engine_core::{Color, Resources};
use engine_render::UiQuad;
use engine_text::{
    Fonts, TextAlign,
    modern::{Alignment, FontStack, ShapeStyle},
    modern_atlas::{AtlasLayout, GlyphAtlas, GlyphMode},
    parse_markup, plain_text,
};
use glam::{IVec2, UVec2, Vec2};
use std::collections::BTreeMap;

/// Font metrics are in logical UI pixels, before the player's text scale is applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModernStyle {
    pub pixels: f32,
    pub line_height: f32,
    pub mode: GlyphMode,
}

/// One cache for all shaped labels on a UI canvas. Both the faces and page limits are
/// explicit so a game controls fallback coverage and texture memory.
pub struct ModernUi {
    stack: FontStack,
    atlas: GlyphAtlas,
    styles: BTreeMap<String, ModernStyle>,
    errors: BTreeMap<UiId, String>,
}

impl ModernUi {
    pub fn new(stack: FontStack, atlas: GlyphAtlas) -> Self {
        Self {
            stack,
            atlas,
            styles: BTreeMap::new(),
            errors: BTreeMap::new(),
        }
    }

    pub fn register(&mut self, theme_style: impl Into<String>, style: ModernStyle) {
        self.styles.insert(theme_style.into(), style);
    }

    /// Prepare a companion world-space sign using the same faces, page budget and cache as the menu.
    pub fn layout(
        &mut self,
        text: &str,
        style: ShapeStyle,
        mode: GlyphMode,
        assets: &mut AssetServer,
    ) -> Result<AtlasLayout, String> {
        let shaped = self.stack.shape(text, style)?;
        self.atlas.prepare(&mut self.stack, &shaped, mode, assets)
    }

    pub fn errors(&self) -> &BTreeMap<UiId, String> {
        &self.errors
    }

    fn prepare(&mut self, tree: &mut UiTree, ctx: &UiContext<'_>, assets: &mut AssetServer) {
        self.errors.retain(|id, _| tree.contains(*id));
        for id in tree.tree_order() {
            let Some(node) = tree.get(id) else { continue };
            let Widget::Label(label) = &node.widget else {
                tree.modern_labels.remove(&id);
                continue;
            };
            let Some((theme_name, style)) = tree
                .label_style_name(id, label, ctx.theme)
                .and_then(|name| self.styles.get(name).map(|s| (name, *s)))
            else {
                tree.modern_labels.remove(&id);
                self.errors.remove(&id);
                continue;
            };
            let theme_style = ctx.theme.text_style(theme_name);
            let theme_scale = theme_style.map_or(1, |s| {
                if ctx.settings.large_text {
                    s.large_scale.unwrap_or(s.scale)
                } else {
                    s.scale
                }
            });
            let scale = ctx
                .settings
                .text_scale
                .max(1)
                .saturating_mul(theme_scale.max(1));
            let width = if label.wrap && node.layout.width != Dim::Auto {
                let inner = node.rect.shrink(tree.padding(node, ctx.theme));
                (inner.size.x > 0).then_some(inner.size.x)
            } else {
                None
            };
            let settings = LayoutKey {
                #[cfg(feature = "accessibility")]
                editable: node.semantics.entry.is_some(),
                style,
                scale,
                width,
                align: label.align,
                namespace: self.stack.atlas_namespace(),
            };
            if tree.modern_labels.get(&id).is_some_and(|l| {
                l.source == label.text
                    && l.settings == settings
                    && l.palette
                        .iter()
                        .all(|(name, old)| ctx.theme.color(name) == *old)
            }) {
                continue;
            }
            let source = label.text.clone();
            match self.build(source, settings, ctx.theme, assets) {
                Ok(prepared) => {
                    self.errors.remove(&id);
                    tree.modern_labels.insert(id, prepared);
                }
                Err(error) => {
                    self.errors.insert(id, error);
                    tree.modern_labels.remove(&id);
                }
            }
        }
    }

    fn build(
        &mut self,
        source: String,
        settings: LayoutKey,
        theme: &UiTheme,
        assets: &mut AssetServer,
    ) -> Result<PreparedLabel, String> {
        let scale = settings.scale as f32;
        let palette: BTreeMap<String, Option<Color>> = source
            .match_indices("[c=")
            .filter_map(|(i, _)| {
                let name = source[i + 3..].split_once(']')?.0;
                Some((name.to_owned(), theme.color(name)))
            })
            .collect();
        let spans = parse_markup(&source, |name| theme.color(name));
        let text = plain_text(&spans);
        let shaped = self.stack.shape(
            &text,
            ShapeStyle {
                font_size: settings.style.pixels * scale,
                line_height: settings.style.line_height * scale,
                width: settings.width.map(|w| w as f32),
                align: match settings.align {
                    TextAlign::Left => Alignment::Start,
                    TextAlign::Center => Alignment::Center,
                    TextAlign::Right => Alignment::End,
                },
            },
        )?;
        let size = shaped.size.ceil().as_uvec2();
        let rtl = shaped.lines.first().is_some_and(|l| l.rtl);
        let glyphs = self
            .atlas
            .prepare(&mut self.stack, &shaped, settings.style.mode, assets)?;
        let mut end = 0;
        let colors: Vec<_> = spans
            .iter()
            .map(|s| {
                end += s.text.len();
                (end, s.color)
            })
            .collect();
        let ends: Vec<_> = text
            .char_indices()
            .map(|(start, c)| start + c.len_utf8())
            .collect();
        let quads = glyphs
            .glyphs
            .iter()
            .filter_map(|g| {
                let quad = g.ui_quad(Vec2::ZERO, 1., Color::WHITE)?;
                let color = colors
                    .get(colors.partition_point(|(end, _)| *end <= g.cluster.start))
                    .and_then(|(_, c)| *c);
                let reveal = ends.partition_point(|end| *end <= g.cluster.end);
                Some(PreparedGlyph {
                    quad,
                    color,
                    reveal,
                })
            })
            .collect();
        Ok(PreparedLabel {
            #[cfg(feature = "accessibility")]
            carets: if settings.editable {
                Some(caret_stops(&text, &shaped))
            } else {
                None
            },
            source,
            settings,
            size,
            rtl,
            quads,
            palette,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct LayoutKey {
    #[cfg(feature = "accessibility")]
    editable: bool,
    style: ModernStyle,
    scale: u32,
    width: Option<u32>,
    align: TextAlign,
    namespace: u64,
}
#[derive(Clone, Debug)]
pub(crate) struct PreparedLabel {
    #[cfg(feature = "accessibility")]
    carets: Option<BTreeMap<usize, IVec2>>,
    source: String,
    settings: LayoutKey,
    rtl: bool,
    pub(crate) size: UVec2,
    pub(crate) quads: Vec<PreparedGlyph>,
    palette: BTreeMap<String, Option<Color>>,
}
#[derive(Clone, Debug)]
pub(crate) struct PreparedGlyph {
    pub(crate) quad: UiQuad,
    pub(crate) color: Option<Color>,
    pub(crate) reveal: usize,
}
#[cfg(feature = "accessibility")]
fn caret_stops(text: &str, shaped: &engine_text::modern::ShapedText) -> BTreeMap<usize, IVec2> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut stops = BTreeMap::new();
    for line in &shaped.lines {
        let mut runs = BTreeMap::new();
        for glyph in &line.glyphs {
            let start = glyph.x;
            let end = start + glyph.advance;
            let span = runs
                .entry((glyph.cluster.start, glyph.cluster.end))
                .or_insert((start, end, glyph.level % 2 == 1));
            span.0 = span.0.min(start);
            span.1 = span.1.max(end);
        }
        for ((start, end), (left, right, rtl)) in runs {
            let cluster = &text[start..end];
            let count = cluster.graphemes(true).count().max(1);
            let bytes = cluster
                .grapheme_indices(true)
                .map(|(byte, _)| byte)
                .chain(std::iter::once(cluster.len()));
            for (i, byte) in bytes.enumerate() {
                let t = i as f32 / count as f32;
                let x = if rtl {
                    right + (left - right) * t
                } else {
                    left + (right - left) * t
                };
                stops.insert(
                    start + byte,
                    IVec2::new(x.round() as i32, line.top.round() as i32),
                );
            }
        }
    }
    stops
}
impl PreparedLabel {
    #[cfg(feature = "accessibility")]
    pub(crate) fn cursor(&self, byte: usize) -> (IVec2, u32) {
        let offset = self
            .carets
            .as_ref()
            .and_then(|stops| stops.range(..=byte).next_back())
            .map_or(IVec2::ZERO, |(_, pos)| *pos);
        (
            offset,
            (self.settings.style.line_height * self.settings.scale as f32)
                .round()
                .max(1.) as u32,
        )
    }
    pub(crate) fn origin(&self, inner: IRect) -> IVec2 {
        if self.settings.width.is_some() {
            return inner.min;
        }
        let spare = inner.size.x as i32 - self.size.x as i32;
        let x = match self.settings.align {
            TextAlign::Center => spare.div_euclid(2),
            TextAlign::Left if self.rtl => spare,
            TextAlign::Right if !self.rtl => spare,
            _ => 0,
        };
        inner.min + IVec2::new(x, 0)
    }
}

pub(crate) fn prepare_ui(
    res: &mut Resources,
    tree: &mut UiTree,
    settings: &UiSettings,
    fallback_theme: &UiTheme,
    fallback_fonts: &Fonts,
) {
    let Some(mut modern) = res.remove::<ModernUi>() else {
        tree.modern_labels.clear();
        return;
    };
    if let Some(mut assets) = res.remove::<AssetServer>() {
        let ctx = UiContext {
            theme: res.get::<UiTheme>().unwrap_or(fallback_theme),
            fonts: res.get::<Fonts>().unwrap_or(fallback_fonts),
            settings,
            assets: None,
        };
        // Resolve the actual inner width even when an overlay, a row or a grid owns it.
        // UiTree::update then lays out auto-sized ancestors with the new shaped extents.
        tree.layout(&UiContext {
            assets: Some(&assets),
            ..ctx
        });
        modern.prepare(tree, &ctx, &mut assets);
        res.insert(assets);
    }
    res.insert(modern);
}

#[cfg(all(test, feature = "i18n", feature = "accessibility"))]
mod tests {
    use super::*;
    use crate::{
        Anchor, Node, UiInputTracker,
        accessibility::{Input, Request},
        ui_update,
    };
    use engine_text::i18n::{Localizer, Message};

    fn tick(resources: &mut Resources) {
        ui_update(resources, &mut UiInputTracker::default());
        assert!(resources.get::<ModernUi>().unwrap().errors().is_empty());
    }

    #[test]
    fn localized_label_measurement_ime_and_rtl_use_the_same_retained_layout_and_quads() {
        let bytes = include_bytes!("../../../testdata/fonts/modern/latin.ttf");
        let jp = include_bytes!("../../../testdata/fonts/modern/japanese.ttf");
        let ar = include_bytes!("../../../testdata/fonts/modern/arabic.ttf");
        let stack = FontStack::new(
            "en",
            &[
                "Patina Demo Latin",
                "Patina Demo Japanese",
                "Patina Demo Arabic",
            ],
            vec![bytes.to_vec(), jp.to_vec(), ar.to_vec()],
        )
        .unwrap();
        let mut modern = ModernUi::new(stack, GlyphAtlas::new(256, 4).unwrap());
        modern.register(
            "label",
            ModernStyle {
                pixels: 16.,
                line_height: 22.,
                mode: GlyphMode::Raster,
            },
        );
        let mut localizer = Localizer::new("en".parse().unwrap());
        localizer
            .load("en".parse().unwrap(), "title = Library".to_owned())
            .unwrap();
        localizer
            .load("ar".parse().unwrap(), "title = المكتبة".to_owned())
            .unwrap();
        let mut tree = UiTree::new();
        let pane = tree.add_root(
            Node::container()
                .size_px(400, 160)
                .mirror_children_with_locale(),
        );
        let name = tree.add(Some(pane), Node::label("", "label").offset(10, 20));
        let field = tree.add(
            Some(pane),
            Node::text_input("Name", "Mira", "label")
                .anchor(Anchor::TopLeft)
                .offset(10, 64),
        );
        tree.set_message(name, Message::new("title"));
        let mut res = Resources::new();
        res.insert(modern);
        res.insert(localizer);
        res.insert(tree);
        res.insert(AssetServer::new("unused"));
        res.insert(UiSettings::default());
        tick(&mut res);
        let tree = res.get::<UiTree>().unwrap();
        let en = tree.rect(name).unwrap();
        assert!(en.size.x > 45 && en.size.y >= 22);
        assert_eq!(en.min.x, 10);
        assert_eq!(tree.modern_labels[&name].source, "Library");
        assert!(tree.draw_list().len() >= 10);
        res.get_mut::<Localizer>()
            .unwrap()
            .select("ar".parse().unwrap());
        res.get_mut::<UiSettings>().unwrap().text_scale = 2;
        tick(&mut res);
        let tree = res.get_mut::<UiTree>().unwrap();
        assert!(tree.modern_labels[&name].rtl);
        assert_eq!(tree.rect(name).unwrap().max().x, 390);
        assert!(tree.rect(name).unwrap().size.y >= 44);
        let request = |input| Request {
            id: field.access_id(),
            input,
        };
        assert!(tree.accessible_action(request(Input::Focus)));
        assert!(tree.accessible_action(request(Input::Preedit {
            text: "東京".into()
        })));
        tick(&mut res);
        let tree = res.get_mut::<UiTree>().unwrap();
        assert_eq!(tree.text_value(field), Some("Mira"));
        assert_eq!(tree.modern_labels[&field].source, "Mira東京");
        assert!(tree.accessible_action(request(Input::Commit {
            text: "東京".into()
        })));
        tick(&mut res);
        let tree = res.get_mut::<UiTree>().unwrap();
        assert_eq!(tree.text_value(field), Some("Mira東京"));
        assert_eq!(tree.modern_labels[&field].source, "Mira東京");
        tree.remove(field);
        assert!(!tree.modern_labels.contains_key(&field));
    }
}

#[cfg(all(test, feature = "accessibility"))]
mod editing_tests {
    use super::*;
    #[test]
    fn visual_caret_follows_rtl_graphemes_and_subdivides_multi_character_clusters() {
        let faces = vec![
            include_bytes!("../../../testdata/fonts/modern/latin.ttf").to_vec(),
            include_bytes!("../../../testdata/fonts/modern/arabic.ttf").to_vec(),
        ];
        let mut fonts =
            FontStack::new("ar", &["Patina Demo Arabic", "Patina Demo Latin"], faces).unwrap();
        let arabic = "سلام";
        let shaped = fonts.shape(arabic, ShapeStyle::default()).unwrap();
        assert!(shaped.lines[0].rtl);
        let stops = caret_stops(arabic, &shaped);
        let at = |byte: usize| stops[&byte].x;
        assert!(at(0) > at(2) && at(2) > at(4) && at(4) > at(6) && at(6) > at(8));
        let accented = "A\u{301}a";
        let stops = caret_stops(
            accented,
            &fonts.shape(accented, ShapeStyle::default()).unwrap(),
        );
        assert!(!stops.contains_key(&1));
        assert!(stops[&0].x < stops[&3].x && stops[&3].x < stops[&4].x);
    }
}
