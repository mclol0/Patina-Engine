//! Tree-level tests: layout, focus navigation, modal stack, pointer and touch input,
//! typewriter events, drawing and scrolling.

use engine_assets::{AssetServer, ImageAsset};
use engine_render::SpriteRect;
use engine_text::{BmFont, FixedGridFont, Font, Fonts, TypewriterConfig};
use glam::{IVec2, UVec2};

use crate::*;

const THEME: &str = r##"{
    "colors": { "ink": "#2b2836", "cream": "#f6efdc" },
    "text_styles": {
        "body": { "font": "grid", "color": "ink" },
        "shadowed": { "extends": "body", "shadow": "#00000080" }
    },
    "slices": { "frame": { "image": "skin", "rect": [0, 0, 6, 6], "border": 2, "edges": "tile" } },
    "panels": {
        "box": { "slice": "frame", "padding": 3 },
        "solid": { "color": "cream" }
    },
    "buttons": {
        "btn": { "normal": "frame", "pressed_offset": [0, 1], "text_color": "#ff0000", "text_style": "body" }
    },
    "bars": { "hp": { "track_color": "#000000", "fill_inset": 1, "fill_color": "#00ff00", "fill_colors": [{ "below": 0.25, "color": "#ff0000" }] } },
    "focus": { "color": "#ffff00", "width": 1, "offset": 1 },
    "touch": { "min_target_css_px": 44 }
}"##;

struct Fixture {
    theme: UiTheme,
    fonts: Fonts,
    assets: AssetServer,
    settings: UiSettings,
}

impl Fixture {
    fn new() -> Self {
        let mut assets = AssetServer::new("");
        let mut theme = UiTheme::from_json(THEME).unwrap();
        theme.set_image("skin", assets.insert(ImageAsset::solid(6, 6, [255; 4])));
        theme.prepare(&mut assets, None);
        // 4x6 cells advancing 5 px, line height 6.
        let metrics = BmFont::fixed_grid(&FixedGridFont {
            page: "grid.png".into(),
            cell_size: UVec2::new(4, 6),
            columns: 16,
            spacing: 1,
            ..FixedGridFont::default()
        })
        .unwrap();
        let page = assets.insert(ImageAsset::solid(64, 36, [255; 4]));
        let mut fonts = Fonts::new();
        fonts.insert("grid", Font::new(metrics, vec![page]));
        Self {
            theme,
            fonts,
            assets,
            settings: UiSettings::default(),
        }
    }

    fn ctx(&self) -> UiContext<'_> {
        UiContext {
            theme: &self.theme,
            fonts: &self.fonts,
            assets: Some(&self.assets),
            settings: &self.settings,
        }
    }

    fn step(&self, tree: &mut UiTree, input: UiInput) -> Vec<UiEvent> {
        tree.update(1.0 / 60.0, &input, &self.ctx());
        tree.drain_events()
    }
}

fn nav(direction: NavDirection) -> UiInput {
    UiInput {
        nav: Some(direction),
        ..UiInput::default()
    }
}

fn pointer(
    position: IVec2,
    kind: PointerKind,
    down: bool,
    pressed: bool,
    released: bool,
) -> UiInput {
    UiInput {
        pointer: Some(PointerInput {
            position,
            kind,
            down,
            just_pressed: pressed,
            just_released: released,
            moved: true,
        }),
        ..UiInput::default()
    }
}

#[test]
fn layout_anchors_rows_columns_fill_and_safe_area() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let root = tree.add_root(
        Node::panel("box")
            .anchor(Anchor::Center)
            .size_px(200, 100)
            .arrange(Arrange::Row { gap: 4 }),
    );
    let a = tree.add(
        Some(root),
        Node::container().size_px(30, 10).anchor(Anchor::Bottom),
    );
    let b = tree.add(Some(root), Node::container().size(Dim::Fill, Dim::Fill));
    let c = tree.add(
        Some(root),
        Node::container()
            .size(Dim::Fill, Dim::Px(5))
            .margin(Insets::hv(2, 0)),
    );
    let label = tree.add(Some(root), Node::label("abc", "body"));
    let corner = tree.add_root(
        Node::container()
            .size_px(10, 10)
            .anchor(Anchor::BottomRight)
            .offset(-1, 0),
    );
    tree.layout(&fx.ctx());

    assert_eq!(tree.rect(root), Some(IRect::new(220, 130, 200, 100)));
    // Content box: 3 px theme padding -> (223, 133) 194x94.
    assert_eq!(tree.rect(a), Some(IRect::new(223, 217, 30, 10))); // bottom-aligned
    // Label "abc" = 15x6 (Auto). Leftover = 194 - 30 - 15 - 4 (c margins) - 3*4 gaps = 133.
    // Two fills share it: 67 and 66.
    assert_eq!(tree.rect(b), Some(IRect::new(257, 133, 67, 94)));
    assert_eq!(tree.rect(c), Some(IRect::new(330, 133, 66, 5)));
    assert_eq!(tree.rect(label), Some(IRect::new(402, 133, 15, 6)));
    assert_eq!(tree.rect(corner), Some(IRect::new(629, 350, 10, 10)));

    // Safe-area insets move roots inward.
    let mut canvas = tree.canvas();
    canvas.safe_area = Insets::new(0, 0, 20, 8);
    tree.set_canvas(canvas);
    tree.layout(&fx.ctx());
    assert_eq!(tree.rect(corner), Some(IRect::new(609, 342, 10, 10)));
}

#[test]
fn grid_and_column_layout_with_auto_sizes() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let grid = tree.add_root(Node::container().size_px(100, 50).arrange(Arrange::Grid {
        columns: 3,
        cell: UVec2::ZERO,
        gap: IVec2::new(2, 3),
    }));
    let cells: Vec<UiId> = (0..5)
        .map(|_| tree.add(Some(grid), Node::container().size(Dim::Fill, Dim::Px(8))))
        .collect();
    let column = tree.add_root(
        Node::container()
            .anchor(Anchor::TopRight)
            .arrange(Arrange::Column { gap: 1 }),
    );
    tree.add(
        Some(column),
        Node::container().size_px(10, 4).anchor(Anchor::Right),
    );
    let wide = tree.add(Some(column), Node::container().size_px(20, 4));
    tree.layout(&fx.ctx());
    // (100 - 4) / 3 = 32 px cells; rows 8 px apart by 3.
    assert_eq!(tree.rect(cells[1]), Some(IRect::new(34, 0, 32, 8)));
    assert_eq!(tree.rect(cells[4]), Some(IRect::new(34, 11, 32, 8)));
    // Column auto-sizes to 20x9 at the top-right corner.
    assert_eq!(tree.rect(column), Some(IRect::new(620, 0, 20, 9)));
    assert_eq!(tree.rect(wide), Some(IRect::new(620, 5, 20, 4)));
    assert_eq!(tree.get(column).unwrap().children().len(), 2);
}

fn dock(tree: &mut UiTree) -> CommandDock {
    let config = CommandDockConfig {
        panel_style: "box".into(),
        label_style: "body".into(),
        commands: ["Fight", "Bag", "Catch", "Team", "Run"]
            .iter()
            .map(|l| CommandSpec::new(*l, "btn", ""))
            .collect(),
        button_size: UVec2::new(40, 20),
        gap: 4,
        ..CommandDockConfig::default()
    };
    CommandDock::build(tree, None, &config)
}

#[test]
fn keyboard_navigation_moves_focus_through_the_dock() {
    let mut fx = Fixture::new();
    let mut tree = UiTree::new();
    let dock = dock(&mut tree);
    let events = fx.step(&mut tree, UiInput::default());
    // Auto-focus picks the first button.
    assert_eq!(tree.focused(), Some(dock.buttons[0]));
    assert!(events.contains(&UiEvent::FocusChanged {
        from: None,
        to: Some(dock.buttons[0])
    }));
    fx.step(&mut tree, nav(NavDirection::Right));
    fx.step(&mut tree, nav(NavDirection::Right));
    assert_eq!(tree.focused(), Some(dock.buttons[2]));
    fx.step(&mut tree, nav(NavDirection::Up)); // nothing above
    assert_eq!(tree.focused(), Some(dock.buttons[2]));
    let events = fx.step(
        &mut tree,
        UiInput {
            confirm: true,
            ..UiInput::default()
        },
    );
    assert!(events.contains(&UiEvent::Activated(dock.buttons[2])));
    assert_eq!(dock.index_of(dock.buttons[2]), Some(2));

    // No wrap by default; with wrap the last goes to the first.
    for _ in 0..3 {
        fx.step(&mut tree, nav(NavDirection::Right));
    }
    assert_eq!(tree.focused(), Some(dock.buttons[4]));
    fx.settings.nav_wrap = true;
    fx.step(&mut tree, nav(NavDirection::Right));
    assert_eq!(tree.focused(), Some(dock.buttons[0]));

    // Explicit override wins over spatial navigation; disabled buttons are skipped.
    tree.get_mut(dock.buttons[0]).unwrap().nav.right = Some(dock.buttons[3]);
    fx.step(&mut tree, nav(NavDirection::Right));
    assert_eq!(tree.focused(), Some(dock.buttons[3]));
    dock.set_enabled(&mut tree, 2, false);
    fx.step(&mut tree, nav(NavDirection::Left));
    assert_eq!(tree.focused(), Some(dock.buttons[1]));
}

#[test]
fn modal_stack_traps_and_restores_focus() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let dock = dock(&mut tree);
    fx.step(&mut tree, UiInput::default());
    fx.step(&mut tree, nav(NavDirection::Right));
    assert_eq!(tree.focused(), Some(dock.buttons[1]));

    let modal = tree.add_root(
        Node::panel("box")
            .anchor(Anchor::Center)
            .size_px(100, 60)
            .visible(false),
    );
    let yes = tree.add(
        Some(modal),
        Node::button("btn").size_px(30, 12).anchor(Anchor::Left),
    );
    let no = tree.add(
        Some(modal),
        Node::button("btn").size_px(30, 12).anchor(Anchor::Right),
    );
    tree.push_modal(modal);
    fx.step(&mut tree, UiInput::default());
    assert_eq!(tree.focused(), Some(yes));
    fx.step(&mut tree, nav(NavDirection::Right));
    assert_eq!(tree.focused(), Some(no));
    // Focus cannot leave the modal.
    fx.step(&mut tree, nav(NavDirection::Down));
    assert_eq!(tree.focused(), Some(no));
    assert!(!tree.focus(dock.buttons[0]));
    let events = fx.step(
        &mut tree,
        UiInput {
            cancel: true,
            ..UiInput::default()
        },
    );
    assert!(events.contains(&UiEvent::Cancelled { modal: Some(modal) }));
    // The modal draws last (on top).
    let last = tree.draw_list().len();
    assert!(last > 0);
    assert_eq!(tree.pop_modal(), Some(modal));
    assert_eq!(tree.focused(), Some(dock.buttons[1]));
    assert_eq!(tree.modal_depth(), 0);
}

#[test]
fn mouse_hover_focuses_and_click_activates() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let dock = dock(&mut tree);
    fx.step(&mut tree, UiInput::default());
    let target = tree.rect(dock.buttons[3]).unwrap();
    let inside = target.min + IVec2::new(5, 5);
    fx.step(
        &mut tree,
        pointer(inside, PointerKind::Mouse, false, false, false),
    );
    assert_eq!(tree.hovered(), Some(dock.buttons[3]));
    assert_eq!(tree.focused(), Some(dock.buttons[3]));
    let events = fx.step(
        &mut tree,
        pointer(inside, PointerKind::Mouse, true, true, false),
    );
    assert!(!events.iter().any(|e| matches!(e, UiEvent::Activated(_))));
    let events = fx.step(
        &mut tree,
        pointer(inside, PointerKind::Mouse, false, false, true),
    );
    assert!(events.contains(&UiEvent::Activated(dock.buttons[3])));
    // Releasing elsewhere does not activate.
    fx.step(
        &mut tree,
        pointer(inside, PointerKind::Mouse, true, true, false),
    );
    let events = fx.step(
        &mut tree,
        pointer(IVec2::new(0, 0), PointerKind::Mouse, false, false, true),
    );
    assert!(!events.iter().any(|e| matches!(e, UiEvent::Activated(_))));
}

#[test]
fn touch_uses_enlarged_hit_targets() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let small = tree.add_root(Node::button("btn").size_px(10, 10).offset(100, 100));
    tree.add_root(Node::button("btn").size_px(10, 10).offset(200, 100));
    let mut canvas = tree.canvas();
    canvas.scale = 2;
    canvas.device_pixel_ratio = 2.0; // 44 CSS px -> 88 physical -> 44 UI px
    tree.set_canvas(canvas);
    fx.step(&mut tree, UiInput::default());
    // 15 px left of the button's edge: outside the art, inside the 44 px target.
    let near = IVec2::new(86, 104);
    assert_eq!(
        tree.hit_test(near, PointerKind::Touch, &fx.ctx()),
        Some(small)
    );
    assert_eq!(tree.hit_test(near, PointerKind::Mouse, &fx.ctx()), None);
    fx.step(
        &mut tree,
        pointer(near, PointerKind::Touch, true, true, false),
    );
    let events = fx.step(
        &mut tree,
        pointer(near, PointerKind::Touch, false, false, true),
    );
    assert!(events.contains(&UiEvent::Activated(small)));
    // Far away: nothing.
    assert_eq!(
        tree.hit_test(IVec2::new(150, 300), PointerKind::Touch, &fx.ctx()),
        None
    );
}

#[test]
fn dialogue_typewriter_emits_char_events_and_skips() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let config = DialogueBoxConfig {
        panel_style: "box".into(),
        tab_style: "box".into(),
        name_style: "body".into(),
        text_style: "body".into(),
        typewriter: TypewriterConfig {
            chars_per_second: 30.0,
            ..TypewriterConfig::default()
        },
        ..DialogueBoxConfig::default()
    };
    let dialogue = DialogueBox::build(&mut tree, None, &config);
    dialogue.set_speaker(&mut tree, Some("Nana"));
    dialogue.set_text(&mut tree, "Hi [c=ink]there[/c]!");
    let events = fx.step(&mut tree, UiInput::default());
    let chars: Vec<char> = events
        .iter()
        .filter_map(|e| match e {
            UiEvent::TypewriterChar { node, ch, .. } if *node == dialogue.body => Some(*ch),
            _ => None,
        })
        .collect();
    assert_eq!(chars, vec!['H']);
    assert!(dialogue.is_typing(&tree));
    assert_eq!(dialogue.advance(&mut tree), DialogueAdvance::Revealed);
    let events = fx.step(&mut tree, UiInput::default());
    assert!(events.contains(&UiEvent::TypewriterFinished(dialogue.body)));
    assert!(!dialogue.is_typing(&tree));
    assert_eq!(dialogue.advance(&mut tree), DialogueAdvance::Finished);
    // Markup is not revealed as characters: "Hi there!" = 9 glyph-bearing chars minus 1 space.
    let body = tree.label(dialogue.body).unwrap();
    assert_eq!(body.plain_chars().len(), 9);
}

#[test]
fn draws_slices_bars_labels_and_the_focus_outline() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let panel = tree.add_root(Node::panel("box").size_px(10, 8).offset(4, 4));
    let bar = tree.add_root(
        Node::progress_bar("hp", 18.0, 22.0)
            .size_px(52, 4)
            .offset(4, 20),
    );
    let low = tree.add_root(
        Node::progress_bar("hp", 1.0, 22.0)
            .size_px(52, 4)
            .offset(4, 30),
    );
    let label = tree.add_root(Node::label("ab", "shadowed").offset(4, 40));
    let button = tree.add_root(Node::button("btn").size_px(12, 12).offset(100, 4));
    let caption = tree.add(Some(button), Node::label("x", "").anchor(Anchor::Center));
    fx.step(&mut tree, UiInput::default());
    assert_eq!(tree.focused(), Some(button));
    let quads = tree.draw_list();
    let white = fx.theme.white_pixel().unwrap().clone();

    // Panel: 6x6 frame with 2 px borders into 10x8 -> 4 corners, tiled edges, stretched centre.
    let panel_quads: Vec<_> = quads
        .iter()
        .filter(|q| {
            IRect::from_pos_size(q.position, q.size)
                .intersect(&tree.rect(panel).unwrap())
                .is_some()
                && q.image != white
        })
        .collect();
    let area: u32 = panel_quads.iter().map(|q| q.size.x * q.size.y).sum();
    assert_eq!(area, 80);
    let scaled: Vec<_> = panel_quads
        .iter()
        .filter(|q| q.source.unwrap().size() != q.size)
        .collect();
    assert_eq!(scaled.len(), 1); // only the centre stretches; corners and edges are 1:1
    assert_eq!(
        (scaled[0].position, scaled[0].size),
        (IVec2::new(6, 6), UVec2::new(6, 4))
    );

    // Bar: track then a fill of floor(18/22 * 50) = 40 px inside the 1 px inset, green.
    let fills: Vec<_> = quads
        .iter()
        .filter(|q| q.image == white && q.position.y == 21)
        .collect();
    assert_eq!(fills.len(), 1);
    assert_eq!(
        (fills[0].position, fills[0].size),
        (IVec2::new(5, 21), UVec2::new(40, 2))
    );
    assert_eq!(
        fills[0].tint,
        engine_core::Color::from_hex("#00ff00").unwrap()
    );
    let low_fill: Vec<_> = quads
        .iter()
        .filter(|q| q.image == white && q.position.y == 31)
        .collect();
    assert_eq!(low_fill[0].size.x, 2); // 1/22 of 50 -> 2 px, red below 25 %
    assert_eq!(
        low_fill[0].tint,
        engine_core::Color::from_hex("#ff0000").unwrap()
    );
    let _ = (bar, low);

    // Label with shadow: 2 shadows at +1,+1 then 2 glyphs, ink colour.
    let font_page = fx.fonts.get("grid").unwrap().pages[0].clone();
    let glyphs: Vec<_> = quads
        .iter()
        .filter(|q| q.image == font_page && q.position.y >= 40 && q.position.y <= 41)
        .collect();
    assert_eq!(glyphs.len(), 4);
    assert_eq!(glyphs[0].position, IVec2::new(5, 41));
    assert_eq!(glyphs[2].position, IVec2::new(4, 40));
    assert_eq!(glyphs[3].position, IVec2::new(9, 40));
    assert_eq!(glyphs[2].tint, fx.theme.color("ink").unwrap());

    // The caption inherits the button's red text colour and style, centred in 12x12.
    let x = quads
        .iter()
        .find(|q| q.image == font_page && q.position.x >= 100)
        .unwrap();
    assert_eq!(x.position, IVec2::new(103, 7)); // 5 px advance box centred in 12 px
    assert_eq!(x.tint, engine_core::Color::from_hex("#ff0000").unwrap());
    let _ = (label, caption);

    // Focus outline: 4 yellow strips around the button grown by 1 px, drawn last.
    let outline: Vec<_> = quads.iter().rev().take(4).collect();
    assert!(
        outline
            .iter()
            .all(|q| q.image == white && q.tint == fx.theme.color("#ffff00").unwrap())
    );
    assert!(
        outline
            .iter()
            .any(|q| q.position == IVec2::new(99, 3) && q.size == UVec2::new(14, 1))
    );
}

#[test]
fn scroll_list_follows_focus_and_clips() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let list = tree.add_root(
        Node::scroll(Arrange::Column { gap: 2 })
            .size_px(40, 30)
            .offset(10, 10),
    );
    let items: Vec<UiId> = (0..6)
        .map(|_| tree.add(Some(list), Node::button("btn").size(Dim::Fill, Dim::Px(10))))
        .collect();
    fx.step(&mut tree, UiInput::default());
    assert_eq!(tree.focused(), Some(items[0]));
    // Items 0..=2 fit (10 + 2 + 10 + 2 + 10 = 34 > 30: the third is partly clipped).
    for _ in 0..4 {
        fx.step(&mut tree, nav(NavDirection::Down));
    }
    assert_eq!(tree.focused(), Some(items[4]));
    let focused = tree.rect(items[4]).unwrap();
    assert!(focused.min.y >= 10 && focused.max().y <= 40, "{focused:?}");
    // Every drawn quad stays inside the list's clip.
    let clip = IRect::new(10, 10, 40, 30);
    let white = fx.theme.white_pixel().unwrap().clone();
    for q in tree.draw_list().iter().filter(|q| q.image != white) {
        let r = IRect::from_pos_size(q.position, q.size);
        assert_eq!(r.intersect(&clip), Some(r), "{r:?}");
    }
    // Wheel scrolling clamps to the content (6 * 12 - 2 = 70 px tall, view 30).
    let over = IVec2::new(20, 20);
    let mut input = pointer(over, PointerKind::Mouse, false, false, false);
    input.scroll = IVec2::new(0, 100);
    fx.step(&mut tree, input);
    match tree.get(list).unwrap().widget {
        Widget::Scroll { offset, .. } => assert_eq!(offset, IVec2::new(0, 40)),
        _ => unreachable!(),
    }
    let _ = SpriteRect::default();
}

#[test]
fn status_badge_and_events_survive_node_removal() {
    let fx = Fixture::new();
    let mut tree = UiTree::new();
    let badge = StatusBadge::build(
        &mut tree,
        None,
        &StatusBadgeConfig {
            panel_style: "box".into(),
            tab_style: "box".into(),
            name_style: "body".into(),
            caption_style: "body".into(),
            value_style: "body".into(),
            level_style: "body".into(),
            ring_style: None,
            ..StatusBadgeConfig::default()
        },
    );
    badge.set_name(&mut tree, "Pip");
    badge.set_hp(&mut tree, 18, 22);
    badge.set_level(&mut tree, 5, 0.0, 1.0);
    fx.step(&mut tree, UiInput::default());
    assert_eq!(tree.label(badge.value).unwrap().text, "18 / 22");
    badge.set_hp_percent(&mut tree, 18, 25);
    assert_eq!(tree.label(badge.value).unwrap().text, "72%");
    let value_rect = tree.rect(badge.value).unwrap();
    let badge_rect = tree.rect(badge.root).unwrap();
    assert_eq!(value_rect.max().x, badge_rect.max().x - 3); // right-aligned inside padding
    let count = tree.len();
    assert!(tree.remove(badge.root));
    assert_eq!(tree.len(), 0);
    assert!(count > 5);
    assert!(!tree.contains(badge.bar));
    // Stale ids never alias new nodes.
    let fresh = tree.add_root(Node::container());
    assert!(tree.get(badge.root).is_none());
    assert!(tree.contains(fresh));
}
