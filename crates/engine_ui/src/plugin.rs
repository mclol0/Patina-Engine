//! `UiPlugin`: canvas sizing from the window, input from `engine_input` actions and raw pointer
//! events, the per-frame tree update, `Events<UiEvent>` and the `ExtractedUi` draw list.

use engine_assets::AssetServer;
use engine_core::{App, EventReader, Plugin, Resources, Stage, Time, ViewportConfig, World};
use engine_input::{ActionMap, InputState};
use engine_platform::{RawInputEvent, TouchPhaseKind, WindowLifecycleEvent, WindowResource};
use engine_render::{ExtractedUi, UiTarget, ViewportLayout};
use engine_text::Fonts;
use glam::{IVec2, UVec2, Vec2};

use crate::input::{NavDirection, PointerInput, PointerKind, UiInput};
use crate::theme::UiTheme;
use crate::tree::{UiCanvas, UiContext, UiEvent, UiSettings, UiTree};

/// Names of the `ActionMap` actions the UI listens to (defaults match
/// `ActionMap::default_navigation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiActions {
    /// Focus up.
    pub up: String,
    /// Focus down.
    pub down: String,
    /// Focus left.
    pub left: String,
    /// Focus right.
    pub right: String,
    /// Activate the focused widget.
    pub confirm: String,
    /// Cancel / back.
    pub cancel: String,
}

impl Default for UiActions {
    fn default() -> Self {
        Self {
            up: "up".into(),
            down: "down".into(),
            left: "left".into(),
            right: "right".into(),
            confirm: "confirm".into(),
            cancel: "cancel".into(),
        }
    }
}

/// UI canvas for an output of `physical_size` pixels: the integer UI scale is
/// `ViewportConfig::ui_scale`, else the world's composite scale (as `engine_render` computes).
pub fn canvas_for_window(
    viewport: &ViewportConfig,
    physical_size: UVec2,
    device_pixel_ratio: f64,
) -> UiCanvas {
    let world_scale = ViewportLayout::compute(viewport, physical_size).scale;
    let target = UiTarget::compute(viewport, physical_size, world_scale);
    UiCanvas {
        size: target.logical_size,
        scale: target.scale,
        device_pixel_ratio,
        ..UiCanvas::default()
    }
}

/// Turns actions and raw pointer events into [`UiInput`], with held-direction auto-repeat.
///
/// When `Events<WindowLifecycleEvent>` is present in [`Resources`], `build` also reads it with a
/// persistent [`EventReader`]: in a frame carrying [`WindowLifecycleEvent::FocusChanged`]`(false)`
/// or [`WindowLifecycleEvent::VisibilityChanged`]`(false)`, after applying that frame's
/// [`RawInputEvent`]s:
/// - any held left mouse button is marked forgotten and cleared (`mouse_down = false`), any active
///   touch contact is cleared (`touch = None`), and `pointer.just_released` is cleared to `false`.
///   Unlike `InputState` (`engine_input`), which keeps both press and release edges on low-level
///   bindings in a loss frame, `UiInputTracker` drops any release edge in the loss frame (whether
///   the press started in an earlier frame or inside the loss frame itself) and swallows the
///   single late `MouseButton { button: Left, pressed: false }` of a mouse press forgotten by a
///   loss, so neither the loss nor a late physical release can emit [`UiEvent::Activated`]. A
///   pointer/touch press reported in the loss frame still sets `just_pressed = true` (moving focus
///   to the hit widget) while ending with `down = false` so the press itself is cancelled; a
///   forgotten touch's subsequent `Moved` and `Ended` events stay ignored for good, while the next
///   [`TouchPhaseKind::Started`] contact — including one that reuses the same touch id — becomes
///   the active touch;
/// - press-time action edges (`confirm`, `cancel`, and an initial `nav` step from
///   `action_just_pressed`) still fire in the loss frame, while held navigation auto-repeat is
///   suppressed and `held` is cleared so no direction stays repeating into subsequent frames until
///   a fresh press arrives.
///
/// Before the first focus or visibility loss, every frame — including unpaired mouse releases or
/// stray events — behaves identically to an app without lifecycle events.
#[derive(Debug, Default)]
pub struct UiInputTracker {
    #[cfg(feature = "accessibility")]
    scan: crate::accessibility::preferences::SwitchScan,
    raw: EventReader<RawInputEvent>,
    lifecycle: EventReader<WindowLifecycleEvent>,
    held: Option<NavDirection>,
    held_time: f32,
    next_repeat: f32,
    cursor: Option<Vec2>,
    mouse_down: bool,
    mouse_forgotten: bool,
    touch: Option<u64>,
    kind: PointerKind,
    wheel: f32,
}

impl UiInputTracker {
    /// Builds this frame's input. `scale` converts physical pixels to UI pixels.
    pub fn build(
        &mut self,
        res: &Resources,
        actions: &UiActions,
        settings: &UiSettings,
        scale: u32,
        dt: f32,
    ) -> UiInput {
        let mut focus_lost = false;
        if let Some(events) = res.events::<WindowLifecycleEvent>() {
            for event in self.lifecycle.read(events) {
                focus_lost |= matches!(
                    event,
                    WindowLifecycleEvent::FocusChanged(false)
                        | WindowLifecycleEvent::VisibilityChanged(false)
                );
            }
        }

        let mut input = UiInput::default();
        if let (Some(state), Some(map)) = (res.get::<InputState>(), res.get::<ActionMap>()) {
            let dirs = [
                (NavDirection::Up, actions.up.as_str()),
                (NavDirection::Down, actions.down.as_str()),
                (NavDirection::Left, actions.left.as_str()),
                (NavDirection::Right, actions.right.as_str()),
            ];
            if let Some((dir, _)) = dirs.iter().find(|(_, a)| state.action_just_pressed(map, a)) {
                input.nav = Some(*dir);
                self.held = Some(*dir);
                self.held_time = 0.0;
                self.next_repeat = settings.repeat_delay.max(0.05);
            } else if !focus_lost && let Some(held) = self.held {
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
        if focus_lost {
            self.held = None;
            self.held_time = 0.0;
            self.next_repeat = 0.0;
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
                        if *button == engine_input::MouseButton::Left {
                            self.kind = PointerKind::Mouse;
                            self.mouse_down = *pressed;
                            if *pressed {
                                self.mouse_forgotten = false;
                                pointer.just_pressed = true;
                            } else if self.mouse_forgotten {
                                self.mouse_forgotten = false;
                            } else {
                                pointer.just_released = true;
                            }
                        }
                    }
                    RawInputEvent::MouseWheel { delta } => {
                        // winit: positive y scrolls up (content down); the UI's +Y scrolls down.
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
        if focus_lost {
            self.mouse_forgotten |= self.mouse_down;
            self.mouse_down = false;
            self.touch = None;
            pointer.just_released = false;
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

/// Runs one UI frame on `res` (what `UiPlugin`'s `Update` system does): sizes the canvas from
/// the window, prepares the theme, builds the input, updates the tree and sends its events.
pub fn ui_update(res: &mut Resources, tracker: &mut UiInputTracker) {
    let dt = res.get::<Time>().map_or(0.0, Time::delta_secs);
    let viewport = res.get::<ViewportConfig>().cloned().unwrap_or_default();

    // Theme images (and the white pixel) once an asset server exists.
    let needs_prepare = res
        .get::<UiTheme>()
        .is_some_and(|t| t.white_pixel().is_none());
    if needs_prepare && let Some(mut theme) = res.remove::<UiTheme>() {
        if let Some(mut assets) = res.remove::<AssetServer>() {
            let mut fonts = res.remove::<Fonts>();
            theme.prepare(&mut assets, fonts.as_mut());
            res.insert(assets);
            if let Some(fonts) = fonts {
                res.insert(fonts);
            }
        }
        res.insert(theme);
    }

    let Some(mut tree) = res.remove::<UiTree>() else {
        return;
    };
    #[cfg(feature = "i18n")]
    if let Some(locale) = res.get::<engine_text::i18n::Localizer>() {
        tree.resolve_messages(locale);
    }
    if let Some(window) = res.get::<WindowResource>() {
        let safe_area = tree.canvas().safe_area;
        let mut canvas = canvas_for_window(&viewport, window.physical_size, window.scale_factor);
        canvas.safe_area = safe_area;
        tree.set_canvas(canvas);
    }
    let mut settings = res.get::<UiSettings>().cloned().unwrap_or_default();
    settings.reduced_motion |= viewport.reduced_motion;
    if let Some(effects) = res.get::<engine_core::EffectPreferences>() {
        settings.flash &= effects.flash;
        settings.pulse &= effects.pulse;
    }
    let actions = res.get::<UiActions>().cloned().unwrap_or_default();
    let input = tracker.build(res, &actions, &settings, tree.canvas().scale, dt);

    let fallback_theme = UiTheme::default();
    let fallback_fonts = Fonts::new();
    #[cfg(feature = "accessibility")]
    if let Some(bridge) = res.get::<crate::accessibility::Bridge>() {
        for req in bridge.drain() {
            tree.accessible_action(req);
        }
    }
    #[cfg(feature = "modern-text")]
    crate::modern::prepare_ui(res, &mut tree, &settings, &fallback_theme, &fallback_fonts);
    {
        let ctx = UiContext {
            theme: res.get::<UiTheme>().unwrap_or(&fallback_theme),
            fonts: res.get::<Fonts>().unwrap_or(&fallback_fonts),
            assets: res.get::<AssetServer>(),
            settings: &settings,
        };
        tree.update(dt, &input, &ctx);
    }
    #[cfg(feature = "accessibility")]
    if let Some(bridge) = res.get::<crate::accessibility::Bridge>() {
        let title = res
            .get::<engine_core::AppConfig>()
            .map_or("Game", |c| c.title.as_str());
        let interval = res
            .get::<crate::accessibility::preferences::PlayerPreferences>()
            .and_then(|p| p.scan_interval_ms);
        tracker.scan.update(interval, dt, &mut tree);
        bridge.publish(tree.accessibility_tree(title));
    }
    let events = tree.drain_events();
    res.insert(tree);
    for event in events {
        res.send_event(event);
    }
}

/// Extract system: copies the tree's draw list into the render world's [`ExtractedUi`].
pub fn extract_ui(_world: &World, res: &Resources, render_world: &mut Resources) {
    let out = render_world.get_or_insert_default::<ExtractedUi>();
    out.quads.clear();
    out.scale = None;
    if let Some(tree) = res.get::<UiTree>() {
        out.quads.extend_from_slice(tree.draw_list());
        out.scale = Some(tree.canvas().scale);
    }
}

/// Registers the retained UI: [`UiTree`], [`UiSettings`], [`UiActions`], an empty [`UiTheme`]
/// and `Fonts` when missing, `Events<UiEvent>`, an `Update` system ([`ui_update`]) and the
/// [`extract_ui`] extract system.
///
/// Insert your own `UiTheme` (and register fonts) before or after adding the plugin; the
/// theme's images are prepared on the first frame an `AssetServer` exists. Read
/// `Events<UiEvent>` in `Update` systems registered after this plugin, or in `PostUpdate`.
///
/// When `PlatformPlugin` (or another owner) has registered `Events<WindowLifecycleEvent>`,
/// [`UiInputTracker`] reads it each frame to cancel active pointer/touch presses and stop held
/// navigation auto-repeat on focus or visibility loss.
#[derive(Debug, Default)]
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        if !app.resources.contains::<UiTree>() {
            app.insert_resource(UiTree::new());
        }
        if !app.resources.contains::<UiSettings>() {
            app.insert_resource(UiSettings::default());
        }
        if !app.resources.contains::<UiActions>() {
            app.insert_resource(UiActions::default());
        }
        if !app.resources.contains::<UiTheme>() {
            app.insert_resource(UiTheme::default());
        }
        if !app.resources.contains::<Fonts>() {
            app.insert_resource(Fonts::new());
        }
        #[cfg(feature = "accessibility")]
        app.resources
            .get_or_insert_default::<crate::accessibility::Bridge>();
        app.add_event::<UiEvent>();
        let mut tracker = UiInputTracker::default();
        app.add_system(Stage::Update, move |_world, res| {
            ui_update(res, &mut tracker)
        });
        app.add_extract_system(extract_ui);
    }
}
