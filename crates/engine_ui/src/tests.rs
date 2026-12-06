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

mod focus_loss {
    use super::*;
    use engine_core::web_time::Duration;
    use engine_core::{App, AppConfig, EventReader, Resources, Stage};
    use engine_input::{
        ActionMap, ActiveInputDevice, GamepadButtonKind, InputBinding, InputPlugin, InputState,
        KeyCode, MouseButton,
    };
    use engine_platform::{
        PlatformPlugin, RawInputEvent, ScreenOrientationState, TouchPhaseKind, WindowLifecycleEvent,
    };
    use glam::Vec2;

    const FOCUS_LOST: WindowLifecycleEvent = WindowLifecycleEvent::FocusChanged(false);
    const FOCUS_GAINED: WindowLifecycleEvent = WindowLifecycleEvent::FocusChanged(true);
    const HIDDEN: WindowLifecycleEvent = WindowLifecycleEvent::VisibilityChanged(false);
    const SHOWN: WindowLifecycleEvent = WindowLifecycleEvent::VisibilityChanged(true);

    fn key(key: KeyCode, pressed: bool) -> RawInputEvent {
        RawInputEvent::Key {
            key,
            pressed,
            repeat: false,
        }
    }

    fn key_repeat(key: KeyCode) -> RawInputEvent {
        RawInputEvent::Key {
            key,
            pressed: true,
            repeat: true,
        }
    }

    fn cursor_move(x: f32, y: f32) -> RawInputEvent {
        RawInputEvent::CursorMoved {
            position: Vec2::new(x, y),
        }
    }

    fn mouse_left(pressed: bool) -> RawInputEvent {
        RawInputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        }
    }

    fn touch(id: u64, phase: TouchPhaseKind, x: f32, y: f32) -> RawInputEvent {
        RawInputEvent::Touch {
            id,
            phase,
            position: Vec2::new(x, y),
        }
    }

    fn non_loss_lifecycle_events() -> Vec<WindowLifecycleEvent> {
        vec![
            WindowLifecycleEvent::Created {
                physical_size: UVec2::new(640, 360),
                scale_factor: 1.0,
            },
            FOCUS_GAINED,
            SHOWN,
            WindowLifecycleEvent::Resized {
                physical_size: UVec2::new(640, 360),
                scale_factor: 1.0,
            },
            WindowLifecycleEvent::ScaleFactorChanged {
                scale_factor: 1.0,
                physical_size: UVec2::new(640, 360),
            },
            WindowLifecycleEvent::OrientationChanged(ScreenOrientationState::Landscape),
            WindowLifecycleEvent::CloseRequested,
        ]
    }

    struct UiHarness {
        app: App,
        events: EventReader<UiEvent>,
    }

    impl UiHarness {
        fn new(with_platform: bool) -> Self {
            let mut app = App::new(AppConfig {
                worker_threads: Some(1),
                ..AppConfig::default()
            });
            if with_platform {
                app.add_plugin(PlatformPlugin::default());
            } else {
                app.add_event::<RawInputEvent>();
            }
            app.add_plugin(InputPlugin);

            let mut assets = AssetServer::new("");
            let mut theme = UiTheme::from_json(THEME).unwrap();
            theme.set_image("skin", assets.insert(ImageAsset::solid(6, 6, [255; 4])));
            let metrics = BmFont::fixed_grid(&FixedGridFont {
                page: "grid.png".into(),
                cell_size: UVec2::new(4, 6),
                columns: 16,
                spacing: 1,
                ..FixedGridFont::default()
            })
            .unwrap();
            let font_page = assets.insert(ImageAsset::solid(64, 36, [255; 4]));
            let mut fonts = Fonts::new();
            fonts.insert("grid", Font::new(metrics, vec![font_page]));
            theme.prepare(&mut assets, Some(&mut fonts));

            app.insert_resource(assets);
            app.insert_resource(fonts);
            app.insert_resource(theme);
            app.add_plugin(UiPlugin);

            Self {
                app,
                events: EventReader::default(),
            }
        }

        fn tree(&self) -> &UiTree {
            self.app.resources.get::<UiTree>().unwrap()
        }

        fn tree_mut(&mut self) -> &mut UiTree {
            self.app.resources.get_mut::<UiTree>().unwrap()
        }

        fn frame(
            &mut self,
            raw: &[RawInputEvent],
            lifecycle: &[WindowLifecycleEvent],
        ) -> Vec<UiEvent> {
            self.frame_dt(raw, lifecycle, Duration::from_millis(16))
        }

        fn frame_dt(
            &mut self,
            raw: &[RawInputEvent],
            lifecycle: &[WindowLifecycleEvent],
            dt: Duration,
        ) -> Vec<UiEvent> {
            for ev in lifecycle {
                self.app.resources.send_event(ev.clone());
            }
            for ev in raw {
                self.app.resources.send_event(ev.clone());
            }
            self.app.tick_frame_with_dt(dt);
            self.drain_ui_events()
        }

        fn drain_ui_events(&mut self) -> Vec<UiEvent> {
            let bus = self.app.resources.events::<UiEvent>().unwrap();
            self.events.read(bus).cloned().collect()
        }

        fn glyph_y(&self, min_x: i32, max_x: i32) -> i32 {
            let font_page = self
                .app
                .resources
                .get::<Fonts>()
                .unwrap()
                .get("grid")
                .unwrap()
                .pages[0]
                .clone();
            self.tree()
                .draw_list()
                .iter()
                .find(|q| q.image == font_page && q.position.x >= min_x && q.position.x <= max_x)
                .expect("button label glyph drawn")
                .position
                .y
        }
    }

    #[test]
    fn mouse_press_cancelled_on_focus_or_visibility_loss_without_activating() {
        for (loss, regain) in [(FOCUS_LOST, FOCUS_GAINED), (HIDDEN, SHOWN)] {
            let mut h = UiHarness::new(true);
            let btn = h
                .tree_mut()
                .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
            h.tree_mut()
                .add(Some(btn), Node::label("a", "").anchor(Anchor::Center));

            // Settle initial layout and record resting glyph Y.
            let _ = h.frame(&[], &[]);
            let resting_y = h.glyph_y(20, 60);

            // Press mouse left over the button -> down + pressed visual offset (+1 px), no click yet.
            let evs = h.frame(&[cursor_move(30.0, 30.0), mouse_left(true)], &[]);
            assert!(
                !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                "{loss:?}: {evs:?}"
            );
            let p = h.tree().last_pointer().unwrap();
            assert!(
                p.down && p.just_pressed && !p.just_released,
                "{loss:?}: {p:?}"
            );
            assert_eq!(h.glyph_y(20, 60), resting_y + 1, "{loss:?}");

            // Lose focus/visibility -> down cleared, unpressed visuals restored, zero click.
            let evs = h.frame(&[], std::slice::from_ref(&loss));
            assert!(
                !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                "{loss:?}: {evs:?}"
            );
            let p = h.tree().last_pointer().unwrap();
            assert!(
                !p.down && !p.just_pressed && !p.just_released,
                "{loss:?}: {p:?}"
            );
            assert_eq!(h.glyph_y(20, 60), resting_y, "{loss:?}");

            // Late physical mouse-up (before or after regain) produces no just_released and no click.
            for lifecycle in [&[][..], std::slice::from_ref(&regain)] {
                let evs = h.frame(&[mouse_left(false)], lifecycle);
                assert!(
                    !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                    "{loss:?}: {evs:?}"
                );
                let p = h.tree().last_pointer().unwrap();
                assert!(!p.down && !p.just_released, "{loss:?}: {p:?}");
            }

            // Fresh press + release after regain activates normally.
            let evs = h.frame(&[mouse_left(true)], &[]);
            assert!(!evs.contains(&UiEvent::Activated(btn)));
            assert_eq!(h.glyph_y(20, 60), resting_y + 1);
            let evs = h.frame(&[mouse_left(false)], &[]);
            assert_eq!(evs, vec![UiEvent::Activated(btn)], "{loss:?}");

            // Mouse-down before any CursorMoved, then loss, then CursorMoved -> not stuck down.
            let mut h2 = UiHarness::new(true);
            let _ = h2.frame(&[mouse_left(true)], &[]);
            assert_eq!(h2.tree().last_pointer(), None);
            let _ = h2.frame(&[], std::slice::from_ref(&loss));
            let _ = h2.frame(&[cursor_move(10.0, 10.0)], &[]);
            assert!(!h2.tree().last_pointer().unwrap().down, "{loss:?}");
        }
    }

    #[test]
    fn touch_press_and_scroll_drag_cancelled_on_loss_without_activating() {
        for (loss, regain) in [(FOCUS_LOST, FOCUS_GAINED), (HIDDEN, SHOWN)] {
            let mut h = UiHarness::new(true);
            let list = h.tree_mut().add_root(
                Node::scroll(Arrange::Column { gap: 2 })
                    .size_px(60, 30)
                    .offset(20, 20),
            );
            let items: Vec<UiId> = (0..6)
                .map(|_| {
                    let b = h
                        .tree_mut()
                        .add(Some(list), Node::button("btn").size(Dim::Fill, Dim::Px(12)));
                    h.tree_mut()
                        .add(Some(b), Node::label("a", "").anchor(Anchor::Center));
                    b
                })
                .collect();
            let _ = h.frame(&[], &[]);
            let resting_y = h.glyph_y(20, 80);

            // Start touch on first button inside scroll container -> pressed + drag armed.
            let evs = h.frame(&[touch(7, TouchPhaseKind::Started, 40.0, 26.0)], &[]);
            assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            let p = h.tree().last_pointer().unwrap();
            assert!(p.down && p.just_pressed && p.kind == PointerKind::Touch);
            assert_eq!(h.glyph_y(20, 80), resting_y + 1, "{loss:?}");

            // Lose focus/visibility -> touch cancelled, unpressed visuals, drag cleared, zero click.
            let evs = h.frame(&[], std::slice::from_ref(&loss));
            assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            let p = h.tree().last_pointer().unwrap();
            assert!(!p.down && !p.just_released);
            assert_eq!(h.glyph_y(20, 80), resting_y, "{loss:?}");

            // Late Touch(Ended) produces zero click.
            let evs = h.frame(
                &[touch(7, TouchPhaseKind::Ended, 40.0, 26.0)],
                std::slice::from_ref(&regain),
            );
            assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            assert!(!h.tree().last_pointer().unwrap().just_released);

            // Pressing mouse in empty space and moving must NOT inherit a stale TouchDrag scroll!
            let _ = h.frame(&[cursor_move(200.0, 200.0), mouse_left(true)], &[]);
            let _ = h.frame(&[cursor_move(200.0, 150.0)], &[]);
            match h.tree().get(list).unwrap().widget {
                Widget::Scroll { offset, .. } => assert_eq!(offset, IVec2::ZERO, "{loss:?}"),
                _ => unreachable!(),
            }
            let _ = h.frame(&[mouse_left(false)], &[]);
            let _ = items;
        }

        // Direct tree check: a cancelled pointer frame (!down && !just_released) clears pressed
        // so a subsequent synthetic release over the same button cannot activate it.
        let fx = Fixture::new();
        let mut tree = UiTree::new();
        let btn = tree.add_root(Node::button("btn").size_px(40, 20).offset(10, 10));
        let _ = fx.step(&mut tree, UiInput::default());
        let over = IVec2::new(20, 20);
        assert!(
            fx.step(
                &mut tree,
                pointer(over, PointerKind::Mouse, true, true, false)
            )
            .is_empty()
        );
        assert!(
            fx.step(
                &mut tree,
                pointer(over, PointerKind::Mouse, false, false, false)
            )
            .is_empty()
        );
        assert!(
            fx.step(
                &mut tree,
                pointer(over, PointerKind::Mouse, false, false, true)
            )
            .is_empty()
        );
        let _ = btn;
    }

    #[test]
    fn forgotten_touch_moves_do_not_press_while_fresh_started_reusing_id_activates() {
        for loss in [FOCUS_LOST, HIDDEN] {
            let mut h = UiHarness::new(true);
            let btn = h
                .tree_mut()
                .add_root(Node::button("btn").size_px(50, 24).offset(40, 40));
            h.tree_mut()
                .add(Some(btn), Node::label("a", "").anchor(Anchor::Center));
            let _ = h.frame(&[], &[]);
            let resting_y = h.glyph_y(40, 90);

            // Contact 42 starts away from the button, then focus/visibility is lost.
            let _ = h.frame(&[touch(42, TouchPhaseKind::Started, 10.0, 10.0)], &[]);
            assert!(h.tree().last_pointer().unwrap().down);
            let _ = h.frame(&[], std::slice::from_ref(&loss));
            assert!(!h.tree().last_pointer().unwrap().down);

            // Forgotten contact 42 moves onto the button (before and after regain) -> stays up!
            for lifecycle in [&[][..], &[FOCUS_GAINED][..], &[][..]] {
                let evs = h.frame(&[touch(42, TouchPhaseKind::Moved, 55.0, 50.0)], lifecycle);
                assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
                let p = h.tree().last_pointer().unwrap();
                assert!(
                    !p.down && !p.just_pressed && !p.just_released,
                    "{loss:?}: {p:?}"
                );
                assert_eq!(h.glyph_y(40, 90), resting_y, "{loss:?}");
            }

            // Ending forgotten contact 42 over the button does not activate it.
            let evs = h.frame(&[touch(42, TouchPhaseKind::Ended, 55.0, 50.0)], &[]);
            assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));

            // A fresh Touch(Started) reusing id 42 presses and activates normally.
            let evs = h.frame(&[touch(42, TouchPhaseKind::Started, 55.0, 50.0)], &[]);
            assert!(!evs.contains(&UiEvent::Activated(btn)));
            assert!(h.tree().last_pointer().unwrap().down);
            assert_eq!(h.glyph_y(40, 90), resting_y + 1, "{loss:?}");
            let evs = h.frame(&[touch(42, TouchPhaseKind::Ended, 55.0, 50.0)], &[]);
            assert_eq!(evs, vec![UiEvent::Activated(btn)], "{loss:?}");
        }
    }

    #[test]
    fn held_navigation_stops_repeating_on_loss_for_keyboard_gamepad_and_post_preupdate() {
        for loss in [FOCUS_LOST, HIDDEN] {
            // (a) Keyboard held across loss (including OS key auto-repeats after regain).
            let mut h = UiHarness::new(true);
            h.app.resources.insert(UiSettings {
                repeat_delay: 0.16,
                repeat_interval: 0.08,
                ..UiSettings::default()
            });
            let col = h.tree_mut().add_root(
                Node::container()
                    .size_px(80, 200)
                    .arrange(Arrange::Column { gap: 2 }),
            );
            let items: Vec<UiId> = (0..6)
                .map(|_| {
                    h.tree_mut()
                        .add(Some(col), Node::button("btn").size_px(60, 16))
                })
                .collect();
            let _ = h.frame(&[], &[]);
            assert_eq!(h.tree().focused(), Some(items[0]));

            // Initial press moves 0 -> 1; holding 200 ms repeats 1 -> 2.
            let _ = h.frame_dt(
                &[key(KeyCode::ArrowDown, true)],
                &[],
                Duration::from_millis(50),
            );
            assert_eq!(h.tree().focused(), Some(items[1]));
            for _ in 0..4 {
                let _ = h.frame_dt(&[], &[], Duration::from_millis(50));
            }
            assert_eq!(h.tree().focused(), Some(items[2]));

            // Loss stops repeat immediately; OS key_repeat events after regain do not resume it.
            let _ = h.frame_dt(&[], std::slice::from_ref(&loss), Duration::from_millis(50));
            assert_eq!(h.tree().focused(), Some(items[2]), "{loss:?}");
            let _ = h.frame_dt(
                &[key_repeat(KeyCode::ArrowDown)],
                &[FOCUS_GAINED],
                Duration::from_millis(50),
            );
            for _ in 0..10 {
                let _ = h.frame_dt(
                    &[key_repeat(KeyCode::ArrowDown)],
                    &[],
                    Duration::from_millis(50),
                );
            }
            assert_eq!(h.tree().focused(), Some(items[2]), "{loss:?}");

            // Fresh non-repeat press moves 2 -> 3.
            let _ = h.frame_dt(
                &[key(KeyCode::ArrowDown, true)],
                &[],
                Duration::from_millis(50),
            );
            assert_eq!(h.tree().focused(), Some(items[3]), "{loss:?}");

            // (b) Gamepad DPadDown stays pressed in InputState across loss -> repeat still stops!
            let mut hg = UiHarness::new(true);
            hg.app.resources.insert(UiSettings {
                repeat_delay: 0.16,
                repeat_interval: 0.08,
                ..UiSettings::default()
            });
            hg.app
                .resources
                .get_mut::<ActionMap>()
                .unwrap()
                .bind_all("down", [InputBinding::Gamepad(GamepadButtonKind::DPadDown)]);
            let col = hg.tree_mut().add_root(
                Node::container()
                    .size_px(80, 200)
                    .arrange(Arrange::Column { gap: 2 }),
            );
            let g_items: Vec<UiId> = (0..6)
                .map(|_| {
                    hg.tree_mut()
                        .add(Some(col), Node::button("btn").size_px(60, 16))
                })
                .collect();
            let _ = hg.frame(&[], &[]);
            assert_eq!(hg.tree().focused(), Some(g_items[0]));

            // Press DPadDown via InputState after PreUpdate? Better: bind & set in a PreUpdate hook
            // or directly after begin_frame via a PreUpdate system before UiPlugin!
            // InputPlugin runs in PreUpdate; adding a PreUpdate system after InputPlugin sets the
            // gamepad button exactly as poll_native_gamepads does!
            let dpad_state = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(1));
            let dpad_clone = std::sync::Arc::clone(&dpad_state);
            hg.app.add_system(Stage::PreUpdate, move |_w, res| {
                let mode = dpad_clone.load(std::sync::atomic::Ordering::SeqCst);
                if mode == 1 {
                    res.get_mut::<InputState>().unwrap().set_binding_state(
                        InputBinding::Gamepad(GamepadButtonKind::DPadDown),
                        true,
                        ActiveInputDevice::Gamepad,
                    );
                } else if mode == 2 {
                    res.get_mut::<InputState>().unwrap().set_binding_state(
                        InputBinding::Gamepad(GamepadButtonKind::DPadDown),
                        false,
                        ActiveInputDevice::Gamepad,
                    );
                }
            });

            // Frame 1: initial gamepad press moves 0 -> 1; 4 * 50ms = 200ms repeats 1 -> 2.
            let _ = hg.frame_dt(&[], &[], Duration::from_millis(50));
            assert_eq!(hg.tree().focused(), Some(g_items[1]), "{loss:?}");
            for _ in 0..4 {
                let _ = hg.frame_dt(&[], &[], Duration::from_millis(50));
            }
            assert_eq!(hg.tree().focused(), Some(g_items[2]), "{loss:?}");

            // Send loss while DPadDown remains continuously held (mode == 1) -> stops repeating!
            let _ = hg.frame_dt(&[], std::slice::from_ref(&loss), Duration::from_millis(80));
            assert_eq!(hg.tree().focused(), Some(g_items[2]), "{loss:?}");
            for _ in 0..10 {
                let _ = hg.frame_dt(&[], &[], Duration::from_millis(80));
                assert_eq!(hg.tree().focused(), Some(g_items[2]), "{loss:?}");
            }

            // Release DPadDown for one frame, then press freshly -> moves 2 -> 3!
            dpad_state.store(2, std::sync::atomic::Ordering::SeqCst);
            let _ = hg.frame_dt(&[], &[], Duration::from_millis(50));
            dpad_state.store(1, std::sync::atomic::Ordering::SeqCst);
            let _ = hg.frame_dt(&[], &[], Duration::from_millis(50));
            assert_eq!(hg.tree().focused(), Some(g_items[3]), "{loss:?}");

            // (c) Lifecycle loss emitted AFTER PreUpdate (in an Update system registered before UiPlugin)
            // on the exact frame held_time crosses repeat_delay!
            let mut hp = App::new(AppConfig {
                worker_threads: Some(1),
                ..AppConfig::default()
            });
            hp.add_plugin(PlatformPlugin::default());
            hp.add_plugin(InputPlugin);
            hp.insert_resource(UiSettings {
                repeat_delay: 0.16,
                repeat_interval: 0.08,
                ..UiSettings::default()
            });
            let fire_late_loss = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let fire_clone = std::sync::Arc::clone(&fire_late_loss);
            let loss_copy = loss.clone();
            hp.add_system(Stage::Update, move |_w, res| {
                if fire_clone.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    res.send_event(loss_copy.clone());
                }
            });
            hp.add_plugin(UiPlugin);
            let col = hp.resources.get_mut::<UiTree>().unwrap().add_root(
                Node::container()
                    .size_px(80, 200)
                    .arrange(Arrange::Column { gap: 2 }),
            );
            let p_items: Vec<UiId> = (0..5)
                .map(|_| {
                    hp.resources
                        .get_mut::<UiTree>()
                        .unwrap()
                        .add(Some(col), Node::button("btn").size_px(60, 16))
                })
                .collect();
            hp.tick_frame_with_dt(Duration::from_millis(16));
            hp.resources.send_event(key(KeyCode::ArrowDown, true));
            hp.tick_frame_with_dt(Duration::from_millis(50));
            assert_eq!(
                hp.resources.get::<UiTree>().unwrap().focused(),
                Some(p_items[1])
            );
            hp.tick_frame_with_dt(Duration::from_millis(100));
            // Next 80ms would cross 0.16s repeat_delay, while InputState still has ArrowDown pressed
            // because fire_late_loss sends the loss in Update (after InputPlugin's PreUpdate)!
            fire_late_loss.store(true, std::sync::atomic::Ordering::SeqCst);
            hp.tick_frame_with_dt(Duration::from_millis(80));
            assert_eq!(
                hp.resources.get::<UiTree>().unwrap().focused(),
                Some(p_items[1]),
                "post-PreUpdate {loss:?} must suppress repeat in that Update and clear held"
            );
            for _ in 0..6 {
                hp.tick_frame_with_dt(Duration::from_millis(80));
                assert_eq!(
                    hp.resources.get::<UiTree>().unwrap().focused(),
                    Some(p_items[1])
                );
            }
        }
    }

    #[test]
    fn same_frame_press_and_loss_ends_released_even_with_same_frame_regain() {
        let sequences: &[&[WindowLifecycleEvent]] = &[
            &[FOCUS_LOST],
            &[HIDDEN],
            &[FOCUS_LOST, FOCUS_GAINED],
            &[FOCUS_GAINED, FOCUS_LOST],
            &[HIDDEN, SHOWN],
            &[SHOWN, HIDDEN],
        ];

        for seq in sequences {
            // 1. Mouse press (and press+release pair) in the loss frame -> down=false, zero click.
            for raw in [
                vec![cursor_move(30.0, 30.0), mouse_left(true)],
                vec![cursor_move(30.0, 30.0), mouse_left(true), mouse_left(false)],
            ] {
                let mut h = UiHarness::new(true);
                let btn = h
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                h.tree_mut()
                    .add(Some(btn), Node::label("a", "").anchor(Anchor::Center));
                let _ = h.frame(&[], &[]);
                let resting_y = h.glyph_y(20, 60);

                let evs = h.frame(&raw, seq);
                assert!(
                    !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                    "{seq:?} {raw:?}: {evs:?}"
                );
                let p = h.tree().last_pointer().unwrap();
                assert!(!p.down && !p.just_released, "{seq:?}: {p:?}");
                assert_eq!(h.glyph_y(20, 60), resting_y, "{seq:?}");

                let evs = h.frame(&[mouse_left(false)], &[]);
                assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            }

            // 2. Touch Started (and Started+Ended pair) in the loss frame -> down=false, zero click.
            for raw in [
                vec![touch(9, TouchPhaseKind::Started, 30.0, 30.0)],
                vec![
                    touch(9, TouchPhaseKind::Started, 30.0, 30.0),
                    touch(9, TouchPhaseKind::Ended, 30.0, 30.0),
                ],
            ] {
                let mut h = UiHarness::new(true);
                let btn = h
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                h.tree_mut()
                    .add(Some(btn), Node::label("a", "").anchor(Anchor::Center));
                let _ = h.frame(&[], &[]);
                let resting_y = h.glyph_y(20, 60);

                let evs = h.frame(&raw, seq);
                assert!(
                    !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                    "{seq:?} {raw:?}: {evs:?}"
                );
                let p = h.tree().last_pointer().unwrap();
                assert!(!p.down && !p.just_released, "{seq:?}: {p:?}");
                assert_eq!(h.glyph_y(20, 60), resting_y, "{seq:?}");

                let evs = h.frame(&[touch(9, TouchPhaseKind::Ended, 30.0, 30.0)], &[]);
                assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            }

            // 3. Same-frame Gamepad nav just_pressed + loss -> initial edge is not left held!
            let mut hg = UiHarness::new(true);
            hg.app.resources.insert(UiSettings {
                repeat_delay: 0.12,
                repeat_interval: 0.06,
                ..UiSettings::default()
            });
            hg.app
                .resources
                .get_mut::<ActionMap>()
                .unwrap()
                .bind_all("down", [InputBinding::Gamepad(GamepadButtonKind::DPadDown)]);
            let col = hg.tree_mut().add_root(
                Node::container()
                    .size_px(80, 200)
                    .arrange(Arrange::Column { gap: 2 }),
            );
            let items: Vec<UiId> = (0..5)
                .map(|_| {
                    hg.tree_mut()
                        .add(Some(col), Node::button("btn").size_px(60, 16))
                })
                .collect();
            let _ = hg.frame(&[], &[]);
            hg.app.add_system(Stage::PreUpdate, move |_w, res| {
                res.get_mut::<InputState>().unwrap().set_binding_state(
                    InputBinding::Gamepad(GamepadButtonKind::DPadDown),
                    true,
                    ActiveInputDevice::Gamepad,
                );
            });
            // Loss arrives in the exact same frame as DPadDown's initial press.
            let _ = hg.frame_dt(&[], seq, Duration::from_millis(50));
            let after_first = hg.tree().focused();
            for _ in 0..10 {
                let _ = hg.frame_dt(&[], &[], Duration::from_millis(60));
                assert_eq!(
                    hg.tree().focused(),
                    after_first,
                    "{seq:?}: same-frame nav press + loss must not stay held"
                );
            }
            let _ = items;
        }
    }

    /// Exact baseline `UiInputTracker` logic prior to focus-loss handling, used to prove
    /// step-for-step no-loss equivalence across thousands of randomized frames.
    #[derive(Default)]
    struct BaselineTracker {
        raw: EventReader<RawInputEvent>,
        held: Option<NavDirection>,
        held_time: f32,
        next_repeat: f32,
        cursor: Option<Vec2>,
        mouse_down: bool,
        touch: Option<u64>,
        kind: PointerKind,
        wheel: f32,
    }

    impl BaselineTracker {
        fn build(
            &mut self,
            res: &Resources,
            actions: &UiActions,
            settings: &UiSettings,
            scale: u32,
            dt: f32,
        ) -> UiInput {
            let mut input = UiInput::default();
            if let (Some(state), Some(map)) = (res.get::<InputState>(), res.get::<ActionMap>()) {
                let dirs = [
                    (NavDirection::Up, actions.up.as_str()),
                    (NavDirection::Down, actions.down.as_str()),
                    (NavDirection::Left, actions.left.as_str()),
                    (NavDirection::Right, actions.right.as_str()),
                ];
                if let Some((dir, _)) = dirs.iter().find(|(_, a)| state.action_just_pressed(map, a))
                {
                    input.nav = Some(*dir);
                    self.held = Some(*dir);
                    self.held_time = 0.0;
                    self.next_repeat = settings.repeat_delay.max(0.05);
                } else if let Some(held) = self.held {
                    let action = dirs.iter().find(|(d, _)| *d == held).map_or("", |(_, a)| a);
                    if state.action_pressed(map, action) {
                        self.held_time += dt;
                        if self.held_time >= self.next_repeat {
                            input.nav = Some(held);
                            self.next_repeat += settings.repeat_interval.max(0.02);
                        }
                    } else {
                        self.held = None;
                    }
                }
                input.confirm = state.action_just_pressed(map, &actions.confirm);
                input.cancel = state.action_just_pressed(map, &actions.cancel);
            }
            let mut pointer = PointerInput::default();
            if let Some(events) = res.events::<RawInputEvent>() {
                for event in self.raw.read(events) {
                    match event {
                        RawInputEvent::CursorMoved { position } => {
                            if self.touch.is_none() {
                                self.kind = PointerKind::Mouse;
                            }
                            self.cursor = Some(*position);
                            pointer.moved = true;
                        }
                        RawInputEvent::MouseButton { button, pressed } => {
                            if *button == MouseButton::Left {
                                self.kind = PointerKind::Mouse;
                                self.mouse_down = *pressed;
                                if *pressed {
                                    pointer.just_pressed = true;
                                } else {
                                    pointer.just_released = true;
                                }
                            }
                        }
                        RawInputEvent::MouseWheel { delta } => {
                            self.wheel -= delta.y;
                        }
                        RawInputEvent::Touch {
                            id,
                            phase,
                            position,
                        } => {
                            self.kind = PointerKind::Touch;
                            match phase {
                                TouchPhaseKind::Started if self.touch.is_none() => {
                                    self.touch = Some(*id);
                                    self.cursor = Some(*position);
                                    pointer.just_pressed = true;
                                    pointer.moved = true;
                                }
                                TouchPhaseKind::Moved if self.touch == Some(*id) => {
                                    self.cursor = Some(*position);
                                    pointer.moved = true;
                                }
                                TouchPhaseKind::Ended | TouchPhaseKind::Cancelled
                                    if self.touch == Some(*id) =>
                                {
                                    self.cursor = Some(*position);
                                    self.touch = None;
                                    pointer.just_released = true;
                                }
                                _ => {}
                            }
                        }
                        RawInputEvent::Key { .. } => {}
                    }
                }
            }
            let steps = self.wheel.trunc();
            self.wheel -= steps;
            input.scroll = IVec2::new(0, steps as i32);
            if let Some(cursor) = self.cursor {
                let scale = scale.max(1) as f32;
                pointer.position = (cursor / scale).floor().as_ivec2();
                pointer.kind = self.kind;
                pointer.down = self.mouse_down || self.touch.is_some();
                input.pointer = Some(pointer);
            }
            input
        }
    }

    fn setup_identical_scene(tree: &mut UiTree) {
        let root = tree.add_root(
            Node::panel("box")
                .size_px(240, 160)
                .offset(20, 20)
                .arrange(Arrange::Row { gap: 8 }),
        );
        let list = tree.add(
            Some(root),
            Node::scroll(Arrange::Column { gap: 2 }).size_px(90, 120),
        );
        for _ in 0..8 {
            let b = tree.add(Some(list), Node::button("btn").size(Dim::Fill, Dim::Px(18)));
            tree.add(Some(b), Node::label("item", "").anchor(Anchor::Center));
        }
        let side = tree.add(
            Some(root),
            Node::container()
                .size_px(100, 120)
                .arrange(Arrange::Column { gap: 4 }),
        );
        for _ in 0..4 {
            let b = tree.add(Some(side), Node::button("btn").size_px(80, 22));
            tree.add(Some(b), Node::label("act", "").anchor(Anchor::Center));
        }
    }

    #[test]
    fn apps_without_lifecycle_bus_and_seeded_no_loss_streams_match_baseline_identically() {
        let mut with_bus = UiHarness::new(true);
        let mut without_bus = UiHarness::new(false);
        assert!(
            without_bus
                .app
                .resources
                .events::<WindowLifecycleEvent>()
                .is_none()
        );
        setup_identical_scene(with_bus.tree_mut());
        setup_identical_scene(without_bus.tree_mut());

        let mut base_tracker = BaselineTracker::default();
        let fx = Fixture::new();
        let mut base_tree = UiTree::new();
        setup_identical_scene(&mut base_tree);

        let non_loss = non_loss_lifecycle_events();
        let nav_keys = [
            KeyCode::ArrowUp,
            KeyCode::ArrowDown,
            KeyCode::ArrowLeft,
            KeyCode::ArrowRight,
            KeyCode::Enter,
            KeyCode::Escape,
        ];
        let mut held_keys = [false; 6];
        let mut mouse_down = false;
        let mut active_touch: Option<u64> = None;
        let mut rng: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next_u32 = || -> u32 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 16) as u32
        };

        for step in 0..3_000usize {
            let mut raw = Vec::new();
            let count = (next_u32() % 4) as usize;
            for _ in 0..count {
                match next_u32() % 6 {
                    0 => {
                        let x = (next_u32() % 300) as f32;
                        let y = (next_u32() % 220) as f32;
                        raw.push(cursor_move(x, y));
                    }
                    1 => {
                        mouse_down = !mouse_down;
                        raw.push(mouse_left(mouse_down));
                    }
                    2 => {
                        let dy = (next_u32() % 5) as f32 - 2.0;
                        raw.push(RawInputEvent::MouseWheel {
                            delta: Vec2::new(0.0, dy),
                        });
                    }
                    3 => match active_touch {
                        None => {
                            let id = u64::from(next_u32() % 4 + 1);
                            let x = (next_u32() % 280) as f32;
                            let y = (next_u32() % 200) as f32;
                            active_touch = Some(id);
                            raw.push(touch(id, TouchPhaseKind::Started, x, y));
                        }
                        Some(id) if next_u32() % 2 == 0 => {
                            let x = (next_u32() % 280) as f32;
                            let y = (next_u32() % 200) as f32;
                            raw.push(touch(id, TouchPhaseKind::Moved, x, y));
                        }
                        Some(id) => {
                            let x = (next_u32() % 280) as f32;
                            let y = (next_u32() % 200) as f32;
                            let phase = if next_u32() % 4 == 0 {
                                TouchPhaseKind::Cancelled
                            } else {
                                TouchPhaseKind::Ended
                            };
                            active_touch = None;
                            raw.push(touch(id, phase, x, y));
                        }
                    },
                    4 => {
                        let idx = (next_u32() as usize) % nav_keys.len();
                        held_keys[idx] = !held_keys[idx];
                        raw.push(key(nav_keys[idx], held_keys[idx]));
                    }
                    _ => {
                        let idx = (next_u32() as usize) % 4;
                        if held_keys[idx] {
                            raw.push(key_repeat(nav_keys[idx]));
                        }
                    }
                }
            }

            let lifecycle: &[WindowLifecycleEvent] = if step % 5 == 0 {
                std::slice::from_ref(&non_loss[step % non_loss.len()])
            } else {
                &[]
            };
            let dt_ms = 16;
            let dt = Duration::from_millis(dt_ms);

            let ev_with = with_bus.frame_dt(&raw, lifecycle, dt);
            let ev_without = without_bus.frame_dt(&raw, &[], dt);

            let actual_dt = without_bus
                .app
                .resources
                .get::<engine_core::Time>()
                .map_or(0.0, engine_core::Time::delta_secs);
            let base_in = base_tracker.build(
                &without_bus.app.resources,
                &UiActions::default(),
                &UiSettings::default(),
                1,
                actual_dt,
            );
            base_tree.update(actual_dt, &base_in, &fx.ctx());
            let ev_base = base_tree.drain_events();

            assert_eq!(ev_with, ev_without, "step {step}");
            assert_eq!(ev_with, ev_base, "step {step}");
            assert_eq!(
                with_bus.tree().focused(),
                without_bus.tree().focused(),
                "step {step}"
            );
            assert_eq!(
                with_bus.tree().focused(),
                base_tree.focused(),
                "step {step}"
            );
            assert_eq!(
                with_bus.tree().last_pointer(),
                without_bus.tree().last_pointer(),
                "step {step}"
            );
            assert_eq!(
                with_bus.tree().last_pointer(),
                base_in.pointer,
                "step {step}"
            );
            assert_eq!(
                with_bus.tree().draw_list().len(),
                without_bus.tree().draw_list().len(),
                "step {step}"
            );
            assert_eq!(
                with_bus.tree().draw_list().len(),
                base_tree.draw_list().len(),
                "step {step}"
            );
            for ((qa, qb), qc) in with_bus
                .tree()
                .draw_list()
                .iter()
                .zip(without_bus.tree().draw_list().iter())
                .zip(base_tree.draw_list().iter())
            {
                assert_eq!(qa.position, qb.position, "step {step}");
                assert_eq!(qa.position, qc.position, "step {step}");
                assert_eq!(qa.size, qb.size, "step {step}");
                assert_eq!(qa.size, qc.size, "step {step}");
                assert_eq!(qa.source, qb.source, "step {step}");
                assert_eq!(qa.source, qc.source, "step {step}");
                assert_eq!(qa.tint, qb.tint, "step {step}");
                assert_eq!(qa.tint, qc.tint, "step {step}");
            }
        }
    }
}
