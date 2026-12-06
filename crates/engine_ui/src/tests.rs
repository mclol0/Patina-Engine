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

    fn key_repeat(key: KeyCode, pressed: bool) -> RawInputEvent {
        RawInputEvent::Key {
            key,
            pressed,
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
    fn mouse_press_cancelled_on_focus_or_visibility_loss_and_forgotten_up_swallowed() {
        for (loss, regain) in [(FOCUS_LOST, FOCUS_GAINED), (HIDDEN, SHOWN)] {
            let mut h = UiHarness::new(true);
            let btn = h
                .tree_mut()
                .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
            h.tree_mut()
                .add(Some(btn), Node::label("a", "").anchor(Anchor::Center));

            let _ = h.frame(&[], &[]);
            let resting_y = h.glyph_y(20, 60);

            // Press mouse left over the button -> down + pressed visual offset (+1 px), no click yet.
            let evs = h.frame(&[cursor_move(30.0, 30.0), mouse_left(true)], &[]);
            assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            let p = h.tree().last_pointer().unwrap();
            assert!(
                p.down && p.just_pressed && !p.just_released,
                "{loss:?}: {p:?}"
            );
            assert_eq!(h.glyph_y(20, 60), resting_y + 1, "{loss:?}");

            // Lose focus/visibility -> down cleared, unpressed visuals restored, zero click.
            let evs = h.frame(&[], std::slice::from_ref(&loss));
            assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            let p = h.tree().last_pointer().unwrap();
            assert!(
                !p.down && !p.just_pressed && !p.just_released,
                "{loss:?}: {p:?}"
            );
            assert_eq!(h.glyph_y(20, 60), resting_y, "{loss:?}");

            // B1 widget-behaviour pin: if a touch starts pressing `btn` after regain while the
            // forgotten physical left mouse button has not yet reported its release, that late
            // MouseButton(Left, false) must be swallowed and MUST NOT activate `btn`!
            let evs = h.frame(
                &[touch(1, TouchPhaseKind::Started, 30.0, 30.0)],
                std::slice::from_ref(&regain),
            );
            assert!(!evs.contains(&UiEvent::Activated(btn)));
            let evs = h.frame(&[mouse_left(false)], &[]);
            assert!(
                !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                "{loss:?}: forgotten mouse-up must not activate touch-pressed button: {evs:?}"
            );
            // Finger 1 drags away from `btn` and ends -> cancelled tap, still zero Activated!
            let _ = h.frame(&[touch(1, TouchPhaseKind::Moved, 200.0, 200.0)], &[]);
            let evs = h.frame(&[touch(1, TouchPhaseKind::Ended, 200.0, 200.0)], &[]);
            assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));

            // By contrast, with NO focus loss ever, an unpaired MouseButton(Left, false) while a
            // touch presses `btn` preserves exact pre-T-162 behaviour (just_released=true -> click).
            let mut h_noloss = UiHarness::new(true);
            let btn_nl = h_noloss
                .tree_mut()
                .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
            let _ = h_noloss.frame(&[], &[]);
            let _ = h_noloss.frame(&[touch(1, TouchPhaseKind::Started, 30.0, 30.0)], &[]);
            let evs = h_noloss.frame(&[mouse_left(false)], &[]);
            assert_eq!(evs, vec![UiEvent::Activated(btn_nl)]);

            // Mouse-down before any CursorMoved, then loss, then CursorMoved -> not stuck down.
            let mut h2 = UiHarness::new(true);
            let _ = h2.frame(&[mouse_left(true)], &[]);
            assert_eq!(h2.tree().last_pointer(), None);
            let _ = h2.frame(&[], std::slice::from_ref(&loss));
            let _ = h2.frame(&[cursor_move(10.0, 10.0)], &[]);
            assert!(!h2.tree().last_pointer().unwrap().down, "{loss:?}");
        }
    }

    /// B3: A press in frame L+1 immediately after a loss in frame L (while L's event still sits
    /// in the double-buffered `Events<WindowLifecycleEvent>` older buffer) must NOT re-trigger
    /// the loss; releasing in L+2 activates normally for both mouse and touch.
    #[test]
    fn press_in_frame_immediately_after_loss_activates_for_mouse_and_touch() {
        for (loss, regain) in [(FOCUS_LOST, FOCUS_GAINED), (HIDDEN, SHOWN)] {
            for l1_lifecycle in [&[][..], std::slice::from_ref(&regain)] {
                // Mouse (no prior press): L loss -> L+1 press -> L+2 release => Activated.
                let mut hm = UiHarness::new(true);
                let btn = hm
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                let _ = hm.frame(&[cursor_move(30.0, 30.0)], &[]);
                let ev_l = hm.frame(&[], std::slice::from_ref(&loss));
                assert!(!ev_l.contains(&UiEvent::Activated(btn)));
                let ev_l1 = hm.frame(&[mouse_left(true)], l1_lifecycle);
                assert!(!ev_l1.contains(&UiEvent::Activated(btn)));
                assert!(hm.tree().last_pointer().unwrap().down, "mouse L+1 {loss:?}");
                let ev_l2 = hm.frame(&[mouse_left(false)], &[]);
                assert_eq!(ev_l2, vec![UiEvent::Activated(btn)], "mouse L+2 {loss:?}");

                // Mouse (held before L, OS drops release while unfocused): L-1 press -> L loss
                // (mouse_forgotten = true) -> L+1 fresh press (clears mouse_forgotten) -> L+2
                // release => Activated.
                let mut hm2 = UiHarness::new(true);
                let btn = hm2
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                let _ = hm2.frame(&[cursor_move(30.0, 30.0), mouse_left(true)], &[]);
                let ev_l = hm2.frame(&[], std::slice::from_ref(&loss));
                assert!(!ev_l.contains(&UiEvent::Activated(btn)));
                let ev_l1 = hm2.frame(&[mouse_left(true)], l1_lifecycle);
                assert!(!ev_l1.contains(&UiEvent::Activated(btn)));
                assert!(
                    hm2.tree().last_pointer().unwrap().down,
                    "mouse2 L+1 {loss:?}"
                );
                let ev_l2 = hm2.frame(&[mouse_left(false)], &[]);
                assert_eq!(ev_l2, vec![UiEvent::Activated(btn)], "mouse2 L+2 {loss:?}");

                // Touch: L loss -> L+1 Started -> L+2 Ended => Activated.
                let mut ht = UiHarness::new(true);
                let btn = ht
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                let _ = ht.frame(&[], &[]);
                let _ = ht.frame(&[], std::slice::from_ref(&loss));
                let ev_l1 = ht.frame(
                    &[touch(5, TouchPhaseKind::Started, 30.0, 30.0)],
                    l1_lifecycle,
                );
                assert!(!ev_l1.contains(&UiEvent::Activated(btn)));
                assert!(ht.tree().last_pointer().unwrap().down, "touch L+1 {loss:?}");
                let ev_l2 = ht.frame(&[touch(5, TouchPhaseKind::Ended, 30.0, 30.0)], &[]);
                assert_eq!(ev_l2, vec![UiEvent::Activated(btn)], "touch L+2 {loss:?}");
            }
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

        // Direct tree contract check (D2): !down && !just_released cancels pending press.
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

            let _ = h.frame(&[touch(42, TouchPhaseKind::Started, 10.0, 10.0)], &[]);
            assert!(h.tree().last_pointer().unwrap().down);
            let _ = h.frame(&[], std::slice::from_ref(&loss));
            assert!(!h.tree().last_pointer().unwrap().down);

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

            let evs = h.frame(&[touch(42, TouchPhaseKind::Ended, 55.0, 50.0)], &[]);
            assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));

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
            // (a) End-to-end keyboard held across loss with InputPlugin + OS key_repeat after regain.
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

            let _ = h.frame_dt(&[], std::slice::from_ref(&loss), Duration::from_millis(50));
            assert_eq!(h.tree().focused(), Some(items[2]), "{loss:?}");
            let _ = h.frame_dt(
                &[key_repeat(KeyCode::ArrowDown, true)],
                &[FOCUS_GAINED],
                Duration::from_millis(50),
            );
            for _ in 0..10 {
                let _ = h.frame_dt(
                    &[key_repeat(KeyCode::ArrowDown, true)],
                    &[],
                    Duration::from_millis(50),
                );
            }
            assert_eq!(h.tree().focused(), Some(items[2]), "{loss:?}");

            let _ = h.frame_dt(
                &[key(KeyCode::ArrowDown, true)],
                &[],
                Duration::from_millis(50),
            );
            assert_eq!(h.tree().focused(), Some(items[3]), "{loss:?}");

            // (b) Pure keyboard InputBinding::key(KeyCode::ArrowDown) remaining pressed in InputState
            // across FocusChanged(false) / VisibilityChanged(false) (e.g. a custom host feeding
            // InputState without InputPlugin, or an action co-held by a persistent binding):
            // proves plugin.rs's own nav suppression AND `self.held = None` reset are both needed!
            let mut hk = App::new(AppConfig {
                worker_threads: Some(1),
                ..AppConfig::default()
            });
            hk.add_plugin(PlatformPlugin::default());
            hk.insert_resource(ActionMap::default_navigation());
            hk.insert_resource(InputState::default());
            hk.insert_resource(UiSettings {
                repeat_delay: 0.16,
                repeat_interval: 0.08,
                ..UiSettings::default()
            });
            hk.add_plugin(UiPlugin);
            let k_col = hk.resources.get_mut::<UiTree>().unwrap().add_root(
                Node::container()
                    .size_px(80, 200)
                    .arrange(Arrange::Column { gap: 2 }),
            );
            let k_items: Vec<UiId> = (0..6)
                .map(|_| {
                    hk.resources
                        .get_mut::<UiTree>()
                        .unwrap()
                        .add(Some(k_col), Node::button("btn").size_px(60, 16))
                })
                .collect();
            hk.tick_frame_with_dt(Duration::from_millis(16));
            assert_eq!(
                hk.resources.get::<UiTree>().unwrap().focused(),
                Some(k_items[0])
            );

            // Frame 1: press KeyCode::ArrowDown in InputState -> moves 0 -> 1.
            hk.resources.get_mut::<InputState>().unwrap().begin_frame();
            hk.resources
                .get_mut::<InputState>()
                .unwrap()
                .set_binding_state(
                    InputBinding::key(KeyCode::ArrowDown),
                    true,
                    ActiveInputDevice::KeyboardMouse,
                );
            hk.tick_frame_with_dt(Duration::from_millis(50));
            assert_eq!(
                hk.resources.get::<UiTree>().unwrap().focused(),
                Some(k_items[1])
            );

            // Clear just_pressed while keeping KeyCode::ArrowDown continuously held in InputState.
            hk.resources.get_mut::<InputState>().unwrap().begin_frame();
            for _ in 0..4 {
                hk.tick_frame_with_dt(Duration::from_millis(50));
            }
            assert_eq!(
                hk.resources.get::<UiTree>().unwrap().focused(),
                Some(k_items[2])
            );

            // Send loss while KeyCode::ArrowDown stays pressed in InputState -> suppresses repeat
            // in the loss frame AND clears `self.held` across all subsequent frames!
            hk.resources.send_event(loss.clone());
            hk.tick_frame_with_dt(Duration::from_millis(80));
            assert_eq!(
                hk.resources.get::<UiTree>().unwrap().focused(),
                Some(k_items[2]),
                "keyboard loss frame {loss:?}"
            );
            for _ in 0..8 {
                hk.tick_frame_with_dt(Duration::from_millis(80));
                assert_eq!(
                    hk.resources.get::<UiTree>().unwrap().focused(),
                    Some(k_items[2]),
                    "keyboard post-loss frame {loss:?}"
                );
            }

            // (c) Gamepad DPadDown held continuously across loss -> repeat stops until fresh press.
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
            let _ = hg.frame_dt(&[], &[], Duration::from_millis(50));
            assert_eq!(hg.tree().focused(), Some(g_items[1]), "{loss:?}");
            for _ in 0..4 {
                let _ = hg.frame_dt(&[], &[], Duration::from_millis(50));
            }
            assert_eq!(hg.tree().focused(), Some(g_items[2]), "{loss:?}");

            let _ = hg.frame_dt(&[], std::slice::from_ref(&loss), Duration::from_millis(80));
            assert_eq!(hg.tree().focused(), Some(g_items[2]), "{loss:?}");
            for _ in 0..10 {
                let _ = hg.frame_dt(&[], &[], Duration::from_millis(80));
                assert_eq!(hg.tree().focused(), Some(g_items[2]), "{loss:?}");
            }

            dpad_state.store(2, std::sync::atomic::Ordering::SeqCst);
            let _ = hg.frame_dt(&[], &[], Duration::from_millis(50));
            dpad_state.store(1, std::sync::atomic::Ordering::SeqCst);
            let _ = hg.frame_dt(&[], &[], Duration::from_millis(50));
            assert_eq!(hg.tree().focused(), Some(g_items[3]), "{loss:?}");

            // (d) Post-PreUpdate loss sent in an Update system before UiPlugin on the threshold frame.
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
            fire_late_loss.store(true, std::sync::atomic::Ordering::SeqCst);
            hp.tick_frame_with_dt(Duration::from_millis(80));
            assert_eq!(
                hp.resources.get::<UiTree>().unwrap().focused(),
                Some(p_items[1])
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

    /// D1 + D3:
    /// - D1: both release-in-loss-frame cases are dropped (press in L-1 + release in L -> 0 Activated,
    ///   and press + release inside L -> 0 Activated), for both mouse and touch, including loss+regain.
    /// - D3: press-time action edges (`confirm` and initial `nav` step) still fire in a loss frame
    ///   (without keeping `nav` held), and a cancelled pointer/touch press in a loss frame still
    ///   moves keyboard focus to the hit widget without activating it.
    #[test]
    fn loss_frame_drops_both_release_cases_and_preserves_press_time_confirm_nav_and_focus_move() {
        let sequences: &[&[WindowLifecycleEvent]] = &[
            &[FOCUS_LOST],
            &[HIDDEN],
            &[FOCUS_LOST, FOCUS_GAINED],
            &[FOCUS_GAINED, FOCUS_LOST],
            &[HIDDEN, SHOWN],
            &[SHOWN, HIDDEN],
        ];

        for seq in sequences {
            // D1a: Mouse press in L-1, release in L -> 0 Activated (contrasting with InputState
            // keeping just_released on the low-level button binding).
            {
                let mut h = UiHarness::new(true);
                let btn = h
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                let _ = h.frame(&[], &[]);
                let _ = h.frame(&[cursor_move(30.0, 30.0), mouse_left(true)], &[]);
                assert!(h.tree().last_pointer().unwrap().down);
                let evs = h.frame(&[mouse_left(false)], seq);
                assert!(
                    !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                    "D1a mouse {seq:?}: {evs:?}"
                );
                let p = h.tree().last_pointer().unwrap();
                assert!(!p.down && !p.just_released, "D1a mouse {seq:?}: {p:?}");
                let _ = btn;
            }

            // D1a Touch: Started in L-1, Ended in L -> 0 Activated.
            {
                let mut h = UiHarness::new(true);
                let btn = h
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                let _ = h.frame(&[], &[]);
                let _ = h.frame(&[touch(9, TouchPhaseKind::Started, 30.0, 30.0)], &[]);
                let evs = h.frame(&[touch(9, TouchPhaseKind::Ended, 30.0, 30.0)], seq);
                assert!(
                    !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                    "D1a touch {seq:?}: {evs:?}"
                );
                let p = h.tree().last_pointer().unwrap();
                assert!(!p.down && !p.just_released);
                let _ = btn;
            }

            // D1b + D3 focus transfer: Mouse press (and press+release pair) inside L moves focus
            // to `btn_b`, ends with down=false, unpressed visuals, and 0 Activated in L or L+1!
            for raw in [
                vec![mouse_left(true)],
                vec![mouse_left(true), mouse_left(false)],
            ] {
                let mut h = UiHarness::new(true);
                let btn_a = h
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                let btn_b = h
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(100, 20));
                h.tree_mut()
                    .add(Some(btn_b), Node::label("b", "").anchor(Anchor::Center));
                // Disable hover_focuses so only the press itself can move focus to btn_b!
                h.app
                    .resources
                    .get_mut::<UiSettings>()
                    .unwrap()
                    .hover_focuses = false;
                let _ = h.frame(&[cursor_move(110.0, 30.0)], &[]);
                assert_eq!(h.tree().focused(), Some(btn_a));
                let resting_y = h.glyph_y(100, 140);

                let evs = h.frame(&raw, seq);
                assert!(
                    !evs.iter().any(|e| matches!(e, UiEvent::Activated(_))),
                    "D1b mouse {seq:?} {raw:?}: {evs:?}"
                );
                assert_eq!(
                    h.tree().focused(),
                    Some(btn_b),
                    "D3 cancelled press in loss frame still focuses hit widget {seq:?}"
                );
                let p = h.tree().last_pointer().unwrap();
                assert!(
                    !p.down && p.just_pressed && !p.just_released,
                    "{seq:?}: {p:?}"
                );
                assert_eq!(h.glyph_y(100, 140), resting_y, "{seq:?}");

                let evs = h.frame(&[mouse_left(false)], &[]);
                assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            }

            // D1b + D3 Touch: Started (and Started+Ended pair) inside L moves focus to `btn_b`,
            // ends with down=false and 0 Activated.
            for raw in [
                vec![touch(9, TouchPhaseKind::Started, 110.0, 30.0)],
                vec![
                    touch(9, TouchPhaseKind::Started, 110.0, 30.0),
                    touch(9, TouchPhaseKind::Ended, 110.0, 30.0),
                ],
            ] {
                let mut h = UiHarness::new(true);
                let btn_a = h
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
                let btn_b = h
                    .tree_mut()
                    .add_root(Node::button("btn").size_px(40, 20).offset(100, 20));
                h.tree_mut()
                    .add(Some(btn_b), Node::label("b", "").anchor(Anchor::Center));
                let _ = h.frame(&[], &[]);
                assert_eq!(h.tree().focused(), Some(btn_a));
                let resting_y = h.glyph_y(100, 140);

                let evs = h.frame(&raw, seq);
                assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
                assert_eq!(h.tree().focused(), Some(btn_b), "D3 touch focus {seq:?}");
                let p = h.tree().last_pointer().unwrap();
                assert!(!p.down && p.just_pressed && !p.just_released);
                assert_eq!(h.glyph_y(100, 140), resting_y);

                let evs = h.frame(&[touch(9, TouchPhaseKind::Ended, 110.0, 30.0)], &[]);
                assert!(!evs.iter().any(|e| matches!(e, UiEvent::Activated(_))));
            }

            // D3 press-time edges: keyboard `confirm` (Enter) and initial `nav` step pressed in
            // the loss frame still fire once, while `nav` does not stay held!
            {
                let mut h = UiHarness::new(true);
                h.app.resources.insert(UiSettings {
                    repeat_delay: 0.12,
                    repeat_interval: 0.06,
                    ..UiSettings::default()
                });
                h.app.resources.get_mut::<ActionMap>().unwrap().bind_all(
                    "down",
                    [
                        InputBinding::key(KeyCode::ArrowDown),
                        InputBinding::Gamepad(GamepadButtonKind::DPadDown),
                    ],
                );
                let col = h.tree_mut().add_root(
                    Node::container()
                        .size_px(80, 200)
                        .arrange(Arrange::Column { gap: 2 }),
                );
                let items: Vec<UiId> = (0..4)
                    .map(|_| {
                        h.tree_mut()
                            .add(Some(col), Node::button("btn").size_px(60, 16))
                    })
                    .collect();
                let _ = h.frame(&[], &[]);
                assert_eq!(h.tree().focused(), Some(items[0]));

                // Confirm pressed in loss frame activates focused widget once.
                let evs = h.frame(&[key(KeyCode::Enter, true)], seq);
                assert_eq!(
                    evs,
                    vec![UiEvent::Activated(items[0])],
                    "D3 confirm {seq:?}"
                );

                // Initial Gamepad nav press in loss frame steps 0 -> 1 once, then stays unheld!
                h.app.add_system(Stage::PreUpdate, move |_w, res| {
                    res.get_mut::<InputState>().unwrap().set_binding_state(
                        InputBinding::Gamepad(GamepadButtonKind::DPadDown),
                        true,
                        ActiveInputDevice::Gamepad,
                    );
                });
                let _ = h.frame_dt(&[], seq, Duration::from_millis(50));
                assert_eq!(h.tree().focused(), Some(items[1]), "D3 initial nav {seq:?}");
                for _ in 0..10 {
                    let _ = h.frame_dt(&[], &[], Duration::from_millis(60));
                    assert_eq!(
                        h.tree().focused(),
                        Some(items[1]),
                        "{seq:?}: same-frame nav press + loss must not stay held"
                    );
                }
            }
        }
    }

    /// P1: Pins all three `mouse_forgotten` boundaries through observable `UiEvent::Activated`
    /// transitions:
    /// 1. Flag cleared after swallowing one late `Left`-up: a second stray `Left`-up over a
    ///    touch-pressed button activates as on baseline.
    /// 2. Flag not set when the mouse was not held at loss (neither idle nor a press+release pair
    ///    inside the loss frame): a subsequent stray `Left`-up over a touch-pressed button
    ///    activates.
    /// 3. Flag not cleared by `Right` or `Middle` mouse buttons (or a second loss / idle frames):
    ///    the first late `Left`-up over a touch-pressed button is still swallowed (`0`
    ///    `Activated`), and the next stray `Left`-up activates.
    #[test]
    fn mouse_forgotten_flag_clears_after_one_swallow_ignores_other_buttons_and_requires_held_mouse()
    {
        let mouse_btn =
            |button: MouseButton, pressed: bool| RawInputEvent::MouseButton { button, pressed };

        for loss in [FOCUS_LOST, HIDDEN] {
            // (1) + (3): Held Left across loss -> Right/Middle presses & releases + second loss +
            // idle frames do NOT clear `mouse_forgotten` -> first `Left`-up over a touch-pressed
            // button is swallowed (`0` `Activated`), and a second stray `Left`-up activates!
            let mut h = UiHarness::new(true);
            let btn = h
                .tree_mut()
                .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
            let _ = h.frame(&[cursor_move(30.0, 30.0), mouse_left(true)], &[]);
            let _ = h.frame(&[], std::slice::from_ref(&loss));
            let _ = h.frame(
                &[
                    mouse_btn(MouseButton::Right, true),
                    mouse_btn(MouseButton::Middle, true),
                ],
                &[FOCUS_GAINED],
            );
            let _ = h.frame(
                &[
                    mouse_btn(MouseButton::Right, false),
                    mouse_btn(MouseButton::Middle, false),
                ],
                &[],
            );
            let _ = h.frame(&[], &[HIDDEN]);
            for _ in 0..30 {
                let _ = h.frame(&[], &[]);
            }
            let _ = h.frame(&[touch(3, TouchPhaseKind::Started, 30.0, 30.0)], &[SHOWN]);
            let first_up = h.frame(&[mouse_left(false)], &[]);
            assert!(
                first_up.is_empty(),
                "{loss:?}: first late Left-up must stay swallowed after Right/Middle buttons: {first_up:?}"
            );
            let second_up = h.frame(&[mouse_left(false)], &[]);
            assert_eq!(
                second_up,
                vec![UiEvent::Activated(btn)],
                "{loss:?}: second stray Left-up over touch-pressed button must activate"
            );

            // (2a): Loss with mouse never held -> `mouse_forgotten` stays false -> stray `Left`-up
            // over a touch-pressed button activates.
            let mut h_idle = UiHarness::new(true);
            let btn_idle = h_idle
                .tree_mut()
                .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
            let _ = h_idle.frame(&[cursor_move(30.0, 30.0)], &[]);
            let _ = h_idle.frame(&[], std::slice::from_ref(&loss));
            let _ = h_idle.frame(
                &[touch(4, TouchPhaseKind::Started, 30.0, 30.0)],
                &[FOCUS_GAINED],
            );
            assert_eq!(
                h_idle.frame(&[mouse_left(false)], &[]),
                vec![UiEvent::Activated(btn_idle)],
                "{loss:?}: loss without mouse held must not swallow later Left-up"
            );

            // (2b): Complete Left press+release pair inside the loss frame ends with `mouse_down ==
            // false` before the loss check -> `mouse_forgotten` stays false -> later stray
            // `Left`-up over a touch-pressed button activates.
            let mut h_pair = UiHarness::new(true);
            let btn_pair = h_pair
                .tree_mut()
                .add_root(Node::button("btn").size_px(40, 20).offset(20, 20));
            let _ = h_pair.frame(&[cursor_move(30.0, 30.0)], &[]);
            assert!(
                h_pair
                    .frame(
                        &[mouse_left(true), mouse_left(false)],
                        std::slice::from_ref(&loss)
                    )
                    .is_empty()
            );
            let _ = h_pair.frame(
                &[touch(5, TouchPhaseKind::Started, 30.0, 30.0)],
                &[FOCUS_GAINED],
            );
            assert_eq!(
                h_pair.frame(&[mouse_left(false)], &[]),
                vec![UiEvent::Activated(btn_pair)],
                "{loss:?}: press+release pair in loss frame must leave mouse_forgotten clear"
            );
        }
    }

    /// P2/P3: Direct `UiTree::update` callers passing hand-built `PointerInput` with
    /// `!down && !just_released` cancel pending press and drag state in production `UiTree`,
    /// contrasting with the pre-`T-162` (`90b69b9`) baseline helper.
    #[test]
    fn hand_built_pointer_down_false_cancels_pending_press_unlike_90b69b9_baseline() {
        let fx = Fixture::new();
        let over = IVec2::new(20, 20);

        // Production UiTree cancels on `!down && !just_released`:
        let mut prod = UiTree::new();
        let _btn_prod = prod.add_root(Node::button("btn").size_px(40, 20).offset(10, 10));
        let _ = fx.step(&mut prod, UiInput::default());
        assert!(
            fx.step(
                &mut prod,
                pointer(over, PointerKind::Mouse, false, true, false)
            )
            .is_empty()
        );
        assert!(
            fx.step(
                &mut prod,
                pointer(over, PointerKind::Mouse, false, false, true)
            )
            .is_empty(),
            "press frame with down=false cancels pending press before next-frame release"
        );
        assert!(
            fx.step(
                &mut prod,
                pointer(over, PointerKind::Mouse, true, true, false)
            )
            .is_empty()
        );
        assert!(
            fx.step(
                &mut prod,
                pointer(over, PointerKind::Mouse, false, false, false)
            )
            .is_empty()
        );
        assert!(
            fx.step(
                &mut prod,
                pointer(over, PointerKind::Mouse, false, false, true)
            )
            .is_empty(),
            "edge-less frame with down=false cancels held press before release"
        );

        // Pre-T-162 (`90b69b9`) baseline helper retains `pressed` across `!down && !just_released`:
        let mut base = UiTree::new();
        let btn_base = base.add_root(Node::button("btn").size_px(40, 20).offset(10, 10));
        step_90b69b9_baseline_tree(&mut base, 0.016, &UiInput::default(), &fx.ctx());
        let _ = base.drain_events();
        step_90b69b9_baseline_tree(
            &mut base,
            0.016,
            &pointer(over, PointerKind::Mouse, false, true, false),
            &fx.ctx(),
        );
        assert!(base.drain_events().is_empty());
        step_90b69b9_baseline_tree(
            &mut base,
            0.016,
            &pointer(over, PointerKind::Mouse, false, false, true),
            &fx.ctx(),
        );
        assert_eq!(base.drain_events(), vec![UiEvent::Activated(btn_base)]);
    }

    /// Exact pre-T-162 (`90b69b9`) `UiTree::update` pointer behaviour (without the
    /// `else if !pointer.down` press/drag cancellation), kept strictly in `tests.rs` so
    /// production `UiTree` carries zero `#[cfg(test)]` switches.
    fn step_90b69b9_baseline_tree(
        tree: &mut UiTree,
        dt: f32,
        input: &UiInput,
        ctx: &UiContext<'_>,
    ) {
        let prev_pressed = tree.pressed;
        let prev_drag = tree.drag;
        tree.update(dt, input, ctx);
        if let Some(p) = input.pointer
            && !p.just_released
            && !p.down
        {
            if p.just_pressed {
                tree.pressed = tree.hit_test(p.position, p.kind, ctx);
                tree.drag = if p.kind == PointerKind::Touch {
                    tree.scroll_at(p.position)
                        .map(|scroll| crate::tree::TouchDrag {
                            scroll,
                            last: p.position,
                            travelled: 0,
                        })
                } else {
                    prev_drag
                };
            } else {
                tree.pressed = prev_pressed;
                tree.drag = prev_drag;
            }
        }
    }

    /// Exact pre-T-162 (`90b69b9`) `UiInputTracker` logic, paired with
    /// `step_90b69b9_baseline_tree`, used in B2 to prove 0 divergences over 12 x 3,000-frame
    /// consistent and stray streams.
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

    fn setup_identical_scene(tree: &mut UiTree) -> [UiId; 2] {
        let root = tree.add_root(
            Node::panel("box")
                .size_px(240, 160)
                .offset(20, 20)
                .arrange(Arrange::Row { gap: 8 }),
        );
        let list1 = tree.add(
            Some(root),
            Node::scroll(Arrange::Column { gap: 2 }).size_px(90, 120),
        );
        for _ in 0..8 {
            let b = tree.add(
                Some(list1),
                Node::button("btn").size(Dim::Fill, Dim::Px(18)),
            );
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
        let list2 = tree.add_root(
            Node::scroll(Arrange::Column { gap: 1 })
                .size_px(60, 40)
                .offset(270, 180),
        );
        for _ in 0..6 {
            let b = tree.add(
                Some(list2),
                Node::button("btn").size(Dim::Fill, Dim::Px(12)),
            );
            tree.add(Some(b), Node::label("x", "").anchor(Anchor::Center));
        }
        [list1, list2]
    }

    /// B2: Compares BOTH `UiInputTracker` AND `UiTree` (against `BaselineTracker` +
    /// `step_90b69b9_baseline_tree`, plus an app without `Events<WindowLifecycleEvent>`) across
    /// `12 x 3,000 = 36,000` frames (`6` seeds x `consistent` + `stray` streams with unpaired left
    /// presses/releases, Right/Middle mouse buttons, multi-touch active contacts, second-finger
    /// and orphan touch ids in all 4 phases, stray key releases, wheel steps, and variable dt).
    #[test]
    fn apps_without_lifecycle_bus_and_twelve_seeded_no_loss_streams_match_90b69b9_identically() {
        let seeds: [u64; 6] = [
            0x9E37_79B9_7F4A_7C15,
            0x2545_F491_4F6C_DD1D,
            0xDEAD_BEEF_CAFE_BABE,
            0x0123_4567_89AB_CDEF,
            0xF00D_FACE_1234_5678,
            0x7777_3333_AAAA_5555,
        ];
        let nav_keys = [
            KeyCode::ArrowUp,
            KeyCode::ArrowDown,
            KeyCode::ArrowLeft,
            KeyCode::ArrowRight,
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::KeyW,
            KeyCode::KeyS,
        ];
        let non_loss = non_loss_lifecycle_events();

        for (seed_idx, &seed) in seeds.iter().enumerate() {
            for stray in [false, true] {
                let mut with_bus = UiHarness::new(true);
                let mut without_bus = UiHarness::new(false);
                assert!(
                    without_bus
                        .app
                        .resources
                        .events::<WindowLifecycleEvent>()
                        .is_none()
                );
                let scrolls_with = setup_identical_scene(with_bus.tree_mut());
                let scrolls_without = setup_identical_scene(without_bus.tree_mut());

                let mut head_mirror = UiInputTracker::default();
                let mut base_tracker = BaselineTracker::default();
                let fx = Fixture::new();
                let mut base_tree = UiTree::new();
                let scrolls_base = setup_identical_scene(&mut base_tree);

                let mut held_keys = [false; 8];
                let mut mouse_down = false;
                let mut live_touches: Vec<u64> = Vec::new();
                let mut rng = seed ^ (u64::from(stray) * 0xA5A5_5A5A_F0F0_0F0F);
                let mut next_u32 = || -> u32 {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    (rng >> 16) as u32
                };

                for step in 0..3_000usize {
                    let mut raw = Vec::new();
                    let count = (next_u32() % 6) as usize;
                    for _ in 0..count {
                        let pick = next_u32() % if stray { 13 } else { 7 };
                        match pick {
                            0 | 1 => {
                                let x = (next_u32() % 340) as f32;
                                let y = (next_u32() % 240) as f32;
                                raw.push(cursor_move(x, y));
                            }
                            2 => {
                                mouse_down = !mouse_down;
                                raw.push(mouse_left(mouse_down));
                            }
                            3 => {
                                let dy = (next_u32() % 5) as f32 - 2.0;
                                raw.push(RawInputEvent::MouseWheel {
                                    delta: Vec2::new(0.0, dy * 0.5),
                                });
                            }
                            4 => {
                                let x = (next_u32() % 340) as f32;
                                let y = (next_u32() % 240) as f32;
                                if live_touches.is_empty() || (stray && next_u32() % 3 == 0) {
                                    let id = u64::from(next_u32() % 4 + 1);
                                    if !live_touches.contains(&id) {
                                        live_touches.push(id);
                                        raw.push(touch(id, TouchPhaseKind::Started, x, y));
                                    }
                                } else if next_u32() % 3 != 0 {
                                    let id =
                                        live_touches[(next_u32() as usize) % live_touches.len()];
                                    raw.push(touch(id, TouchPhaseKind::Moved, x, y));
                                } else {
                                    let i = (next_u32() as usize) % live_touches.len();
                                    let id = live_touches.remove(i);
                                    let phase = if next_u32() % 4 == 0 {
                                        TouchPhaseKind::Cancelled
                                    } else {
                                        TouchPhaseKind::Ended
                                    };
                                    raw.push(touch(id, phase, x, y));
                                }
                            }
                            5 => {
                                let idx = (next_u32() as usize) % nav_keys.len();
                                held_keys[idx] = !held_keys[idx];
                                raw.push(key(nav_keys[idx], held_keys[idx]));
                            }
                            6 => {
                                let idx = (next_u32() as usize) % nav_keys.len();
                                if held_keys[idx] {
                                    raw.push(key_repeat(nav_keys[idx], true));
                                }
                            }
                            // Stray-only events: unpaired Left up/down, Right/Middle buttons,
                            // orphan/second-finger touch ids in every phase, stray key up/down.
                            7 | 8 => {
                                raw.push(mouse_left(next_u32() % 3 == 0));
                            }
                            9 => {
                                let button = if next_u32() % 2 == 0 {
                                    MouseButton::Right
                                } else {
                                    MouseButton::Middle
                                };
                                raw.push(RawInputEvent::MouseButton {
                                    button,
                                    pressed: next_u32() % 2 == 0,
                                });
                            }
                            10 | 11 => {
                                let id = u64::from(next_u32() % 5 + 1);
                                let phase = match next_u32() % 4 {
                                    0 => TouchPhaseKind::Started,
                                    1 => TouchPhaseKind::Moved,
                                    2 => TouchPhaseKind::Ended,
                                    _ => TouchPhaseKind::Cancelled,
                                };
                                let x = (next_u32() % 340) as f32;
                                let y = (next_u32() % 240) as f32;
                                raw.push(touch(id, phase, x, y));
                            }
                            _ => {
                                let idx = (next_u32() as usize) % nav_keys.len();
                                raw.push(key(nav_keys[idx], next_u32() % 2 == 0));
                            }
                        }
                    }

                    let lifecycle: &[WindowLifecycleEvent] = if step % 5 == 0 {
                        std::slice::from_ref(&non_loss[(step + seed_idx) % non_loss.len()])
                    } else {
                        &[]
                    };
                    let dt = Duration::from_millis(u64::from(1 + next_u32() % 50));

                    let ev_with = with_bus.frame_dt(&raw, lifecycle, dt);
                    let ev_without = without_bus.frame_dt(&raw, &[], dt);

                    let actual_dt = with_bus
                        .app
                        .resources
                        .get::<engine_core::Time>()
                        .map_or(0.0, engine_core::Time::delta_secs);
                    let head_in = head_mirror.build(
                        &with_bus.app.resources,
                        &UiActions::default(),
                        &UiSettings::default(),
                        1,
                        actual_dt,
                    );
                    let base_in = base_tracker.build(
                        &without_bus.app.resources,
                        &UiActions::default(),
                        &UiSettings::default(),
                        1,
                        actual_dt,
                    );
                    step_90b69b9_baseline_tree(&mut base_tree, actual_dt, &base_in, &fx.ctx());
                    let ev_base = base_tree.drain_events();

                    assert_eq!(
                        head_in, base_in,
                        "seed {seed:#x} stray={stray} step {step}: UiInputTracker != 90b69b9"
                    );
                    assert_eq!(
                        ev_with, ev_without,
                        "seed {seed:#x} stray={stray} step {step}"
                    );
                    assert_eq!(
                        ev_with, ev_base,
                        "seed {seed:#x} stray={stray} step {step}: UiEvents != 90b69b9"
                    );
                    assert_eq!(with_bus.tree().focused(), without_bus.tree().focused());
                    assert_eq!(with_bus.tree().focused(), base_tree.focused());
                    assert_eq!(with_bus.tree().hovered(), without_bus.tree().hovered());
                    assert_eq!(with_bus.tree().hovered(), base_tree.hovered());
                    for k in 0..2 {
                        assert_eq!(
                            format!("{:?}", with_bus.tree().get(scrolls_with[k]).unwrap().widget),
                            format!(
                                "{:?}",
                                without_bus.tree().get(scrolls_without[k]).unwrap().widget
                            )
                        );
                        assert_eq!(
                            format!("{:?}", with_bus.tree().get(scrolls_with[k]).unwrap().widget),
                            format!("{:?}", base_tree.get(scrolls_base[k]).unwrap().widget)
                        );
                    }
                    assert_eq!(
                        with_bus.tree().draw_list().len(),
                        without_bus.tree().draw_list().len()
                    );
                    assert_eq!(
                        with_bus.tree().draw_list().len(),
                        base_tree.draw_list().len()
                    );
                    for ((qa, qb), qc) in with_bus
                        .tree()
                        .draw_list()
                        .iter()
                        .zip(without_bus.tree().draw_list().iter())
                        .zip(base_tree.draw_list().iter())
                    {
                        assert_eq!(qa.position, qb.position);
                        assert_eq!(qa.position, qc.position);
                        assert_eq!(qa.size, qb.size);
                        assert_eq!(qa.size, qc.size);
                        assert_eq!(qa.source, qb.source);
                        assert_eq!(qa.source, qc.source);
                        assert_eq!(qa.tint, qb.tint);
                        assert_eq!(qa.tint, qc.tint);
                    }
                }
            }
        }
    }
}
