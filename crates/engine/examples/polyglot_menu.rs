//! An accessible lending counter with a world-space sign and retained localized controls.
use engine::{
    glam::UVec2,
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    text::{
        TextAlign, TextPlugin,
        i18n::{Localizer, Message},
    },
    ui::{Anchor, Dim, Node, UiEvent, UiId, UiPlugin, UiSettings, UiTheme, UiTree, Widget},
};
#[cfg(feature = "modern-text")]
use engine::{
    text::{
        modern::{Alignment, ShapeStyle},
        modern_atlas::{GlyphAtlas, GlyphMode, ModernText2d},
    },
    ui::modern::{ModernStyle, ModernUi},
};
#[path = "polyglot_menu/art.rs"]
mod art;
#[path = "polyglot_menu/catalog.rs"]
mod catalog;
#[cfg(not(feature = "modern-text"))]
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
const SIZE: UVec2 = UVec2::new(560, 400);

struct Counter {
    lang: usize,
    scale: u32,
    loan: bool,
    dialogue: UiId,
    borrow: UiId,
    language: UiId,
    resize: UiId,
    scale_label: UiId,
    field: UiId,
    #[cfg(feature = "modern-text")]
    sign: Entity,
}
fn localized(tree: &mut UiTree, parent: UiId, node: Node, key: &str) -> UiId {
    let id = tree.add(Some(parent), node);
    tree.set_message(id, Message::new(key));
    id
}
fn button(tree: &mut UiTree, parent: UiId, rect: [i32; 4], theme: &str, key: &str) -> (UiId, UiId) {
    let [x, y, w, h] = rect;
    let id = tree.add(
        Some(parent),
        Node::button("").offset(x, y).size_px(w as u32, h as u32),
    );
    tree.add(Some(id), Node::panel(theme).size(Dim::Fill, Dim::Fill));
    let mut label = Node::label("", "button")
        .anchor(Anchor::Center)
        .size(Dim::Fill, Dim::Auto);
    if let Widget::Label(l) = &mut label.widget {
        l.align = TextAlign::Center;
        l.color = Some(if theme == "primary" {
            Color::WHITE
        } else {
            Color::from_hex("#294b40").unwrap()
        });
    }
    (id, localized(tree, id, label, key))
}
#[cfg(not(feature = "modern-text"))]
fn install_font(res: &mut Resources) {
    use engine::text::{BmFont, FixedGridFont, Font, Fonts};
    let (w, h) = (96, 60);
    let mut rgba8 = vec![0; w * h * 4];
    for (i, rows) in pixel_glyphs::GLYPHS.iter().enumerate() {
        let cell = i + 1;
        for (y, row) in rows.iter().enumerate() {
            for x in 0..5 {
                if row & (16 >> x) != 0 {
                    let p = ((cell / 16 * 10 + y) * w + cell % 16 * 6 + x) * 4;
                    rgba8[p..p + 4].fill(255);
                }
            }
        }
    }
    let page = res.get_mut::<AssetServer>().unwrap().insert(ImageAsset {
        width: w as u32,
        height: h as u32,
        rgba8,
    });
    let font = BmFont::fixed_grid(&FixedGridFont {
        page: "counter".into(),
        cell_size: UVec2::new(6, 10),
        columns: 16,
        ..Default::default()
    })
    .unwrap();
    res.get_mut::<Fonts>()
        .unwrap()
        .insert("counter", Font::new(font, vec![page]));
}
fn setup(world: &mut World, res: &mut Resources) {
    let mut theme=UiTheme::from_json(r##"{
        "panels":{"primary":{"color":"#31584a"},"paper_button":{"color":"#e0d5b8"},"entry":{"color":"#fffaf0"}},
        "text_styles":{"title":{"font":"counter","color":"#254839"},"body":{"font":"counter","color":"#294b40"},"caption":{"font":"counter","color":"#655d47"},"button":{"font":"counter","color":"#294b40"}},
        "focus":{"color":"#bc663a","width":2,"offset":2,"pulse_hz":0}
    }"##).unwrap();
    #[cfg(not(feature = "modern-text"))]
    {
        install_font(res);
        for (style, scale) in [("title", 3), ("body", 2), ("button", 2), ("caption", 1)] {
            theme.text_styles.get_mut(style).unwrap().scale = scale;
        }
    }
    let assets = res.get_mut::<AssetServer>().unwrap();
    theme.prepare(assets, None);
    world.spawn((
        Sprite::new(assets.insert(art::counter())),
        Transform::from_xy(0., 0.),
        RenderLayer::GROUND,
    ));
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    let stamp = assets.insert(art::book());
    #[cfg(feature = "modern-text")]
    {
        let mut modern = ModernUi::new(catalog::font_stack(), GlyphAtlas::new(512, 4).unwrap());
        for (name, pixels, height) in [
            ("body", 16., 21.),
            ("caption", 13., 19.),
            ("button", 14., 20.),
        ] {
            modern.register(
                name,
                ModernStyle {
                    pixels,
                    line_height: height,
                    mode: GlyphMode::Raster,
                },
            );
        }
        res.insert(modern);
    }
    res.insert(theme);
    res.insert(catalog::new());
    let tree = res.get_mut::<UiTree>().unwrap();
    let page = tree.add_root(
        Node::container()
            .size_px(SIZE.x, SIZE.y)
            .anchor(Anchor::Center)
            .mirror_children_with_locale(),
    );
    localized(
        tree,
        page,
        Node::label("", "title").offset(46, 40).size_px(362, 70),
        "library-title",
    );
    tree.add(
        Some(page),
        Node::image(stamp, None).size_px(72, 54).offset(444, 46),
    );
    let mut body = Node::label("", "body")
        .live_region()
        .offset(44, 124)
        .size_px(472, 82);
    if let Widget::Label(l) = &mut body.widget {
        l.wrap = true;
    }
    let dialogue = localized(tree, page, body, "library-welcome");
    localized(
        tree,
        page,
        Node::label("", "caption").offset(44, 211).size_px(320, 36),
        "library-name",
    );
    let field_bg = tree.add(
        Some(page),
        Node::panel("entry").offset(44, 246).size_px(282, 46),
    );
    let field = tree.add(
        Some(field_bg),
        Node::text_input("Name", "Mira", "body")
            .anchor(Anchor::Left)
            .offset(10, 0)
            .size(Dim::Px(262), Dim::Auto),
    );
    let (borrow, _) = button(tree, page, [336, 246, 180, 46], "primary", "library-borrow");
    let (language, _) = button(
        tree,
        page,
        [44, 324, 202, 42],
        "paper_button",
        "library-language",
    );
    let (resize, scale_label) = button(
        tree,
        page,
        [256, 324, 260, 42],
        "paper_button",
        "library-scale",
    );
    #[cfg(feature = "modern-text")]
    let sign = world.spawn((
        Transform::default(),
        ModernText2d {
            layout: Default::default(),
            scale: 1.,
            tint: Color::from_hex("#254839").unwrap(),
        },
    ));
    res.insert(Counter {
        lang: 0,
        scale: 1,
        loan: false,
        dialogue,
        borrow,
        language,
        resize,
        scale_label,
        field,
        #[cfg(feature = "modern-text")]
        sign,
    });
    refresh(world, res);
}
fn refresh(_world: &mut World, res: &mut Resources) {
    let counter = res.remove::<Counter>().unwrap();
    let loc = res.get_mut::<Localizer>().unwrap();
    loc.select(catalog::IDS[counter.lang].parse().unwrap());
    #[cfg(feature = "modern-text")]
    let rtl = loc.is_rtl();
    let field_name = loc.get(&Message::new("library-name"));
    #[cfg(feature = "modern-text")]
    let title = loc.get(&Message::new("library-title"));
    let tree = res.get_mut::<UiTree>().unwrap();
    let borrower = tree.text_value(counter.field).unwrap().to_owned();
    tree.set_message(counter.dialogue, catalog::dialogue(counter.loan, &borrower));
    tree.set_message(counter.scale_label, catalog::scale(counter.scale * 100));
    tree.get_mut(counter.field).unwrap().semantics.label = Some(field_name);
    res.get_mut::<UiSettings>().unwrap().text_scale = counter.scale;
    #[cfg(feature = "modern-text")]
    {
        let mut modern = res.remove::<ModernUi>().unwrap();
        let font_size = 30. * counter.scale as f32;
        let layout = modern
            .layout(
                &title,
                ShapeStyle {
                    font_size,
                    line_height: font_size * 1.22,
                    width: None,
                    align: Alignment::Start,
                },
                GlyphMode::Msdf,
                res.get_mut::<AssetServer>().unwrap(),
            )
            .unwrap();
        let pos = if rtl { 514. - layout.size.x } else { 46. };
        *_world.get::<&mut Transform>(counter.sign).unwrap() =
            Transform::from_xy(pos, 73. - layout.size.y / 2.);
        _world
            .get::<&mut ModernText2d>(counter.sign)
            .unwrap()
            .layout = layout;
        res.insert(modern);
    }
    res.insert(counter);
}
pub(crate) fn run() {
    let mut app = App::new(AppConfig {
        title: "The lending counter".into(),
        viewport: ViewportConfig {
            internal_size: SIZE,
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: SIZE * 2,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin::default())
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_plugin(TextPlugin)
    .add_plugin(UiPlugin);
    app.insert_resource(UiSettings {
        auto_focus: false,
        pulse: false,
        ..Default::default()
    });
    app.add_system(Stage::Startup, setup);
    let mut reader = EventReader::<UiEvent>::default();
    app.add_system(Stage::Update, move |world, res| {
        let events = reader
            .read(res.events::<UiEvent>().unwrap())
            .cloned()
            .collect::<Vec<_>>();
        let Some(counter) = res.get_mut::<Counter>() else {
            return;
        };
        let mut changed = false;
        for e in events {
            if let UiEvent::Activated(id) = e {
                if id == counter.language {
                    counter.lang = (counter.lang + 1) % catalog::IDS.len();
                } else if id == counter.resize {
                    counter.scale = 3 - counter.scale;
                } else if id == counter.borrow {
                    counter.loan = true;
                } else {
                    continue;
                }
                changed = true;
            }
        }
        if changed {
            refresh(world, res);
        }
    });
    app.run();
}
fn main() {
    run();
}
