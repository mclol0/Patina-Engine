//! The retained widget tree: integer box layout, modal stack, focus navigation, pointer and
//! touch input, typewriters and the per-frame draw list.

use std::collections::HashMap;

use engine_assets::AssetServer;
use engine_core::Color;
use engine_render::{SpriteRect, UiQuad};
use engine_text::{
    Font, Fonts, LayoutOptions, TextDrawStyle, TextLayout, TextShadow, parse_markup,
};
use glam::{IVec2, UVec2};

use crate::bars::{bar_fill_pixels, gauge_frame, segmented_fill};
use crate::geometry::{IRect, Insets};
use crate::input::{
    NavDirection, PointerInput, PointerKind, UiInput, spatial_neighbor, touch_hit_rect,
    wrap_neighbor,
};
use crate::nine_slice::nine_slice;
use crate::node::{Arrange, AxisAlign, Dim, IconSource, Label, Node, UiId, Widget};
use crate::theme::{TextStyle, UiTheme};

/// The UI canvas: its size in UI pixels, integer scale, the device pixel ratio and safe-area
/// insets (notches, rounded corners), all set by `UiPlugin` from the window every frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiCanvas {
    /// Canvas size in UI pixels.
    pub size: UVec2,
    /// Output pixels per UI pixel.
    pub scale: u32,
    /// Physical pixels per CSS / logical pixel (browser `devicePixelRatio`).
    pub device_pixel_ratio: f64,
    /// Space kept clear on each side for root nodes (in UI pixels).
    pub safe_area: Insets,
}

impl Default for UiCanvas {
    fn default() -> Self {
        Self {
            size: UVec2::new(640, 360),
            scale: 1,
            device_pixel_ratio: 1.0,
            safe_area: Insets::ZERO,
        }
    }
}

/// Player-facing UI options (accessibility and input feel). A resource.
#[derive(Debug, Clone, PartialEq)]
pub struct UiSettings {
    #[cfg(feature = "accessibility")]
    pub high_contrast: bool,
    /// Use each text style's `large_font` / `large_scale`.
    pub large_text: bool,
    /// Extra integer text scale for every label.
    pub text_scale: u32,
    /// Disable UI pulsing and bobbing (also on when `ViewportConfig::reduced_motion` is set).
    pub reduced_motion: bool,
    /// Allow the theme focus pulse.
    pub pulse: bool,
    /// Allow brief button-activation highlights.
    pub flash: bool,
    /// Moving the mouse over a focusable widget focuses it (one shared cursor).
    pub hover_focuses: bool,
    /// Navigation past the last widget wraps to the first.
    pub nav_wrap: bool,
    /// Focus the first focusable widget when nothing (valid) is focused.
    pub auto_focus: bool,
    /// Overrides the theme's touch minimum in CSS pixels.
    pub touch_min_css_px: Option<f32>,
    /// Safe-area insets in UI pixels added to the canvas.
    pub safe_area: Insets,
    /// Seconds a direction must be held before it repeats.
    pub repeat_delay: f32,
    /// Seconds between repeats while held.
    pub repeat_interval: f32,
    /// Draw the theme's pointer sprite while the mouse is in use.
    pub show_cursor: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            #[cfg(feature = "accessibility")]
            high_contrast: false,
            large_text: false,
            text_scale: 1,
            reduced_motion: false,
            pulse: true,
            flash: true,
            hover_focuses: true,
            nav_wrap: false,
            auto_focus: true,
            touch_min_css_px: None,
            safe_area: Insets::ZERO,
            repeat_delay: 0.35,
            repeat_interval: 0.12,
            show_cursor: false,
        }
    }
}

/// Something the UI reports to the game (sent into `Events<UiEvent>` by `UiPlugin`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiEvent {
    /// A button was confirmed, clicked or tapped.
    Activated(UiId),
    /// Cancel was pressed; `modal` is the top modal root, if any.
    Cancelled {
        /// Top of the modal stack.
        modal: Option<UiId>,
    },
    /// Focus moved.
    FocusChanged {
        /// Previous focus.
        from: Option<UiId>,
        /// New focus.
        to: Option<UiId>,
    },
    /// A typewriter label revealed a character (play a dialogue blip here).
    TypewriterChar {
        /// The label.
        node: UiId,
        /// Character index.
        index: usize,
        /// The character.
        ch: char,
    },
    /// A typewriter label finished revealing.
    TypewriterFinished(UiId),
}

/// Borrowed data the tree needs to measure and draw.
#[derive(Debug, Clone, Copy)]
pub struct UiContext<'a> {
    /// The skin.
    pub theme: &'a UiTheme,
    /// Fonts by name.
    pub fonts: &'a Fonts,
    /// Asset server, used to size images whose rect is not given in the theme.
    pub assets: Option<&'a AssetServer>,
    /// Player options.
    pub settings: &'a UiSettings,
}

#[derive(Debug, Clone)]
struct Slot {
    generation: u32,
    node: Option<Node>,
}

#[derive(Debug, Clone, Copy)]
struct ModalLayer {
    root: UiId,
    restore_focus: Option<UiId>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TouchDrag {
    pub(crate) scroll: UiId,
    pub(crate) last: IVec2,
    pub(crate) travelled: i32,
}

/// Text colour and style inherited from an enclosing button.
#[derive(Debug, Clone, Copy, Default)]
struct Inherited<'a> {
    color: Option<Color>,
    style: Option<&'a str>,
}

/// The retained UI (a resource). Build nodes with [`UiTree::add`], update it once per frame
/// with [`UiTree::update`] (done by `UiPlugin`), and read [`UiEvent`]s.
#[derive(Debug, Clone, Default)]
pub struct UiTree {
    slots: Vec<Slot>,
    #[cfg(feature = "i18n")]
    locale_rtl: bool,
    free: Vec<u32>,
    roots: Vec<UiId>,
    focused: Option<UiId>,
    hovered: Option<UiId>,
    pub(crate) pressed: Option<UiId>,
    press_flash: Option<(UiId, f32)>,
    pub(crate) drag: Option<TouchDrag>,
    modals: Vec<ModalLayer>,
    canvas: UiCanvas,
    /// Content extent and viewport size of every scroll container.
    scroll_extent: HashMap<UiId, (UVec2, UVec2)>,
    events: Vec<UiEvent>,
    draw_list: Vec<UiQuad>,
    #[cfg(feature = "modern-text")]
    pub(crate) modern_labels: HashMap<UiId, crate::modern::PreparedLabel>,
    time: f32,
    pointer: Option<PointerInput>,
}

const PRESS_FLASH_SECS: f32 = 0.1;
const DRAG_THRESHOLD: i32 = 4;

impl UiTree {
    /// An empty tree on a default 640×360 canvas.
    pub fn new() -> Self {
        Self::default()
    }

    // ----------------------------------------------------------------- structure

    /// Adds `node` under `parent` (or as a root) and returns its id.
    pub fn add(&mut self, parent: Option<UiId>, mut node: Node) -> UiId {
        let parent = parent.filter(|p| self.contains(*p));
        node.parent = parent;
        node.children.clear();
        let id = match self.free.pop() {
            Some(index) => {
                let slot = &mut self.slots[index as usize];
                slot.node = Some(node);
                UiId {
                    index,
                    generation: slot.generation,
                }
            }
            None => {
                self.slots.push(Slot {
                    generation: 0,
                    node: Some(node),
                });
                UiId {
                    index: self.slots.len() as u32 - 1,
                    generation: 0,
                }
            }
        };
        match parent.and_then(|p| self.get_mut(p)) {
            Some(p) => p.children.push(id),
            None => self.roots.push(id),
        }
        id
    }

    /// Adds `node` as a root.
    pub fn add_root(&mut self, node: Node) -> UiId {
        self.add(None, node)
    }

    /// Removes `id` and its subtree. Returns `false` for stale ids.
    pub fn remove(&mut self, id: UiId) -> bool {
        let Some(node) = self.get(id) else {
            return false;
        };
        let parent = node.parent;
        let children = node.children.clone();
        for child in children {
            self.remove(child);
        }
        match parent.and_then(|p| self.get_mut(p)) {
            Some(p) => p.children.retain(|c| *c != id),
            None => self.roots.retain(|r| *r != id),
        }
        let slot = &mut self.slots[id.index as usize];
        slot.node = None;
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(id.index);
        for state in [&mut self.focused, &mut self.hovered, &mut self.pressed] {
            if *state == Some(id) {
                *state = None;
            }
        }
        self.modals.retain(|m| m.root != id);
        self.scroll_extent.remove(&id);
        #[cfg(feature = "modern-text")]
        self.modern_labels.remove(&id);
        true
    }

    /// Whether `id` refers to a live node.
    pub fn contains(&self, id: UiId) -> bool {
        self.get(id).is_some()
    }

    /// The node `id`.
    pub fn get(&self, id: UiId) -> Option<&Node> {
        self.slots
            .get(id.index as usize)
            .filter(|s| s.generation == id.generation)
            .and_then(|s| s.node.as_ref())
    }

    /// The node `id`, mutably.
    pub fn get_mut(&mut self, id: UiId) -> Option<&mut Node> {
        self.slots
            .get_mut(id.index as usize)
            .filter(|s| s.generation == id.generation)
            .and_then(|s| s.node.as_mut())
    }

    /// Root nodes in order.
    pub fn roots(&self) -> &[UiId] {
        &self.roots
    }

    /// Number of live nodes.
    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.node.is_some()).count()
    }

    /// Whether the tree has no nodes.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The first node (in tree order) named `name`.
    pub fn find(&self, name: &str) -> Option<UiId> {
        self.tree_order()
            .into_iter()
            .find(|id| self.get(*id).and_then(|n| n.name.as_deref()) == Some(name))
    }

    /// Rectangle of `id` from the last layout.
    pub fn rect(&self, id: UiId) -> Option<IRect> {
        self.get(id).map(|n| n.rect)
    }

    /// Whether `id` is `ancestor` or inside it.
    pub fn is_descendant_of(&self, id: UiId, ancestor: UiId) -> bool {
        let mut current = Some(id);
        while let Some(c) = current {
            if c == ancestor {
                return true;
            }
            current = self.get(c).and_then(|n| n.parent);
        }
        false
    }

    // ----------------------------------------------------------------- convenience setters

    /// Shows or hides `id`.
    pub fn set_visible(&mut self, id: UiId, visible: bool) {
        if let Some(node) = self.get_mut(id) {
            node.visible = visible;
        }
    }

    /// Enables or disables `id`.
    pub fn set_enabled(&mut self, id: UiId, enabled: bool) {
        if let Some(node) = self.get_mut(id) {
            node.enabled = enabled;
        }
    }

    /// The label of `id`, if it is one.
    pub fn label(&self, id: UiId) -> Option<&Label> {
        match &self.get(id)?.widget {
            Widget::Label(label) => Some(label),
            _ => None,
        }
    }

    /// The label of `id`, mutably.
    pub fn label_mut(&mut self, id: UiId) -> Option<&mut Label> {
        match &mut self.get_mut(id)?.widget {
            Widget::Label(label) => Some(label),
            _ => None,
        }
    }

    /// Replaces a label's text; a typewriter label restarts its reveal.
    pub fn set_text(&mut self, id: UiId, text: impl Into<String>) {
        if let Some(label) = self.label_mut(id) {
            #[cfg(feature = "i18n")]
            {
                label.message = None;
            }
            label.replace_text(text.into());
        }
    }

    /// Binds a message to a label. UiPlugin resolves it before layout and on locale changes.
    #[cfg(feature = "i18n")]
    pub fn set_message(&mut self, id: UiId, message: engine_text::i18n::Message) {
        if let Some(label) = self.label_mut(id) {
            label.message = Some((message, None));
        }
    }

    /// Refresh bound labels; repeated updates preserve typewriter progress.
    #[cfg(feature = "i18n")]
    pub fn resolve_messages(&mut self, locale: &engine_text::i18n::Localizer) {
        self.locale_rtl = locale.is_rtl();
        for slot in &mut self.slots {
            let Some(Node {
                widget: Widget::Label(label),
                ..
            }) = &mut slot.node
            else {
                continue;
            };
            let Some((message, revision)) = &mut label.message else {
                continue;
            };
            if *revision == Some(locale.revision()) {
                continue;
            }
            let value = locale.get(message);
            let new_binding = revision.is_none();
            *revision = Some(locale.revision());
            if new_binding || value != label.text {
                label.replace_text(value);
            }
        }
    }

    /// Reveals a typewriter label's remaining text. Returns `true` if anything was skipped.
    pub fn skip_typewriter(&mut self, id: UiId) -> bool {
        let skipped = self
            .label_mut(id)
            .and_then(|l| l.typewriter.as_mut())
            .is_some_and(|tw| tw.skip() > 0);
        if skipped {
            self.events.push(UiEvent::TypewriterFinished(id));
        }
        skipped
    }

    /// Whether a typewriter label is still revealing.
    pub fn is_typing(&self, id: UiId) -> bool {
        self.label(id)
            .and_then(|l| l.typewriter.as_ref())
            .is_some_and(|tw| !tw.is_finished())
    }

    /// Sets the value (and maximum) of a progress bar or ring.
    pub fn set_value(&mut self, id: UiId, new_value: f32, new_max: f32) {
        if let Some(node) = self.get_mut(id) {
            match &mut node.widget {
                Widget::ProgressBar { value, max, .. } | Widget::Ring { value, max, .. } => {
                    *value = new_value;
                    *max = new_max;
                }
                _ => {}
            }
        }
    }

    /// Replaces an icon's source.
    pub fn set_icon(&mut self, id: UiId, icon: IconSource) {
        if let Some(Widget::Icon { source, .. }) = self.get_mut(id).map(|n| &mut n.widget) {
            *source = icon;
        }
    }

    // ----------------------------------------------------------------- canvas, modals, focus

    /// The canvas.
    pub fn canvas(&self) -> UiCanvas {
        self.canvas
    }

    /// Sets the canvas (`UiPlugin` does this every frame from the window).
    pub fn set_canvas(&mut self, canvas: UiCanvas) {
        self.canvas = canvas;
    }

    /// Seconds of UI time (drives pulses and bobbing).
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Pushes `root` as a modal layer: focus and pointer input stay inside it until it is
    /// popped, it draws above every other root, and its first focusable widget is focused.
    pub fn push_modal(&mut self, root: UiId) {
        if !self.contains(root) || self.modals.iter().any(|m| m.root == root) {
            return;
        }
        self.modals.push(ModalLayer {
            root,
            restore_focus: self.focused,
        });
        self.set_visible(root, true);
        let first = self
            .tree_order_from(root)
            .into_iter()
            .find(|id| self.get(*id).is_some_and(|n| n.focusable && n.enabled));
        self.set_focus(first);
    }

    /// Pops the top modal layer and restores the focus it saved. Returns its root.
    pub fn pop_modal(&mut self) -> Option<UiId> {
        let layer = self.modals.pop()?;
        let restore = layer.restore_focus.filter(|f| self.contains(*f));
        self.set_focus(restore);
        Some(layer.root)
    }

    /// The top modal root.
    pub fn top_modal(&self) -> Option<UiId> {
        self.modals.last().map(|m| m.root)
    }

    /// Number of modal layers.
    pub fn modal_depth(&self) -> usize {
        self.modals.len()
    }

    /// The focused node.
    pub fn focused(&self) -> Option<UiId> {
        self.focused.filter(|f| self.contains(*f))
    }

    /// The node under the mouse.
    pub fn hovered(&self) -> Option<UiId> {
        self.hovered
    }

    /// Focuses `id` (if it can take focus in the current modal scope). Returns success.
    pub fn focus(&mut self, id: UiId) -> bool {
        let ok = self
            .get(id)
            .is_some_and(|n| n.focusable && n.enabled && n.visible)
            && self.in_scope(id);
        if ok {
            self.set_focus(Some(id));
            self.ensure_visible(id);
            true
        } else {
            false
        }
    }

    fn set_focus(&mut self, to: Option<UiId>) {
        if self.focused != to {
            let from = self.focused;
            #[cfg(feature = "accessibility")]
            if let Some(node) = from.and_then(|id| self.get_mut(id))
                && let Some(entry) = &mut node.semantics.entry
                && entry.composing()
                && let Widget::Label(label) = &mut node.widget
            {
                entry.edit(crate::accessibility::Input::CancelComposition);
                label.replace_text(entry.display().replace('[', "[["));
            }
            self.focused = to;
            self.events.push(UiEvent::FocusChanged { from, to });
        }
    }

    fn in_scope(&self, id: UiId) -> bool {
        self.modals
            .last()
            .is_none_or(|m| self.is_descendant_of(id, m.root))
    }

    /// Whether `id` can take focus now (scrolled-out list items can: focusing scrolls them in).
    fn can_focus(&self, id: UiId) -> bool {
        self.get(id)
            .is_some_and(|n| n.focusable && n.enabled && n.shown && !n.rect.is_empty())
            && self.in_scope(id)
    }

    /// The part of `id`'s rectangle not clipped away by scroll containers.
    fn visible_rect(&self, id: UiId) -> Option<IRect> {
        let node = self.get(id)?;
        match node.clip {
            Some(clip) => node.rect.intersect(&clip),
            None => (!node.rect.is_empty()).then_some(node.rect),
        }
    }

    /// Focusable widgets in the current scope with their rectangles, in tree order.
    pub fn focus_candidates(&self) -> Vec<(UiId, IRect)> {
        self.draw_order()
            .into_iter()
            .filter(|id| self.can_focus(*id))
            .filter_map(|id| self.get(id).map(|n| (id, n.rect)))
            .collect()
    }

    /// Moves focus towards `direction` (explicit override, then spatial, then wrap if
    /// `wrap`). Returns the new focus.
    pub fn navigate(&mut self, direction: NavDirection, wrap: bool) -> Option<UiId> {
        let candidates = self.focus_candidates();
        let Some(current) = self.focused().filter(|f| self.can_focus(*f)) else {
            let first = candidates.first().map(|(id, _)| *id);
            self.set_focus(first);
            return first;
        };
        let node = self.get(current)?;
        let explicit = match direction {
            NavDirection::Up => node.nav.up,
            NavDirection::Down => node.nav.down,
            NavDirection::Left => node.nav.left,
            NavDirection::Right => node.nav.right,
        }
        .filter(|t| self.can_focus(*t));
        let from = node.rect;
        let others: Vec<(UiId, IRect)> = candidates
            .into_iter()
            .filter(|(id, _)| *id != current)
            .collect();
        let target = explicit
            .or_else(|| spatial_neighbor(from, direction, &others))
            .or_else(|| {
                wrap.then(|| wrap_neighbor(from, direction, &others))
                    .flatten()
            })?;
        self.set_focus(Some(target));
        self.ensure_visible(target);
        Some(target)
    }

    /// Activates `id` (as if confirmed): emits [`UiEvent::Activated`] when it is an enabled,
    /// focusable widget in scope.
    pub fn activate(&mut self, id: UiId) -> bool {
        let ok = self
            .get(id)
            .is_some_and(|n| n.focusable && n.enabled && n.shown)
            && self.in_scope(id);
        if ok {
            self.events.push(UiEvent::Activated(id));
            self.press_flash = Some((id, PRESS_FLASH_SECS));
        }
        ok
    }

    /// Scrolls every scroll container around `id` so `id` is fully visible.
    pub fn ensure_visible(&mut self, id: UiId) {
        let Some(target) = self.rect(id) else {
            return;
        };
        let mut ancestor = self.get(id).and_then(|n| n.parent);
        while let Some(a) = ancestor {
            let parent = self.get(a).and_then(|n| n.parent);
            let extent = self.scroll_extent.get(&a).copied();
            if let Some(node) = self.get_mut(a)
                && let Widget::Scroll { offset, .. } = &mut node.widget
            {
                let view = node
                    .clip
                    .and_then(|c| node.rect.intersect(&c))
                    .unwrap_or(node.rect);
                let mut delta = IVec2::ZERO;
                for axis in 0..2 {
                    if target.min[axis] < view.min[axis] {
                        delta[axis] = target.min[axis] - view.min[axis];
                    } else if target.max()[axis] > view.max()[axis] {
                        delta[axis] = (target.max()[axis] - view.max()[axis])
                            .min(target.min[axis] - view.min[axis]);
                    }
                }
                *offset = clamp_scroll(*offset + delta, extent);
            }
            ancestor = parent;
        }
    }

    // ----------------------------------------------------------------- per-frame update

    /// Advances the UI by `dt` seconds with `input`: layout, pointer / touch / wheel input,
    /// keyboard and gamepad navigation, confirm / cancel, typewriters, and the draw list.
    ///
    /// Callers constructing [`PointerInput`] directly must set `down = true` on any press frame
    /// that has not yet released (`just_pressed && !just_released`): whenever `!pointer.down &&
    /// !pointer.just_released`, any pending widget press and touch scroll drag are cancelled
    /// without emitting [`UiEvent::Activated`].
    pub fn update(&mut self, dt: f32, input: &UiInput, ctx: &UiContext<'_>) {
        self.time += dt.max(0.0);
        if let Some((id, t)) = self.press_flash {
            let t = t - dt;
            self.press_flash = (t > 0.0).then_some((id, t));
        }
        self.layout(ctx);
        if ctx.settings.auto_focus && self.focused().is_none_or(|f| !self.can_focus(f)) {
            let first = self.focus_candidates().first().map(|(id, _)| *id);
            if first.is_some() || self.focused.is_some() {
                self.set_focus(first);
            }
        }

        let mut relayout = false;
        self.pointer = input.pointer;
        match input.pointer {
            Some(pointer) => relayout |= self.handle_pointer(&pointer, input.scroll, ctx),
            None => {
                self.hovered = None;
                self.drag = None;
            }
        }
        if let Some(direction) = input.nav {
            self.navigate(direction, ctx.settings.nav_wrap);
            relayout = true;
        }
        if input.confirm
            && let Some(focused) = self.focused()
        {
            self.activate(focused);
        }
        if input.cancel {
            self.events.push(UiEvent::Cancelled {
                modal: self.top_modal(),
            });
        }
        if relayout {
            self.layout(ctx);
        }
        self.advance_typewriters(dt);
        self.build_draw_list(ctx);
    }

    fn handle_pointer(
        &mut self,
        pointer: &PointerInput,
        scroll: IVec2,
        ctx: &UiContext<'_>,
    ) -> bool {
        let mut relayout = false;
        let hit = self.hit_test(pointer.position, pointer.kind, ctx);
        match pointer.kind {
            PointerKind::Mouse => {
                self.hovered = hit;
                if pointer.moved
                    && ctx.settings.hover_focuses
                    && let Some(h) = hit
                    && self.focused != Some(h)
                {
                    self.set_focus(Some(h));
                }
            }
            PointerKind::Touch => self.hovered = None,
        }
        if pointer.just_pressed {
            self.pressed = hit;
            if let Some(h) = hit {
                self.set_focus(Some(h));
            }
            if pointer.kind == PointerKind::Touch {
                self.drag = self.scroll_at(pointer.position).map(|scroll| TouchDrag {
                    scroll,
                    last: pointer.position,
                    travelled: 0,
                });
            }
        }
        if pointer.down
            && pointer.moved
            && let Some(mut drag) = self.drag
        {
            let delta = drag.last - pointer.position;
            drag.travelled += delta.x.abs() + delta.y.abs();
            drag.last = pointer.position;
            if drag.travelled > DRAG_THRESHOLD {
                self.pressed = None; // a drag is not a tap
                relayout |= self.scroll_by(drag.scroll, delta);
            }
            self.drag = Some(drag);
        }
        if pointer.just_released {
            if let Some(pressed) = self.pressed.take()
                && self.hit_test(pointer.position, pointer.kind, ctx) == Some(pressed)
            {
                self.activate(pressed);
            }
            self.drag = None;
        } else if !pointer.down {
            self.pressed = None;
            self.drag = None;
        }
        if scroll != IVec2::ZERO
            && let Some(view) = self.scroll_at(pointer.position)
        {
            let step = match self.get(view).map(|n| &n.widget) {
                Some(Widget::Scroll { step, .. }) => *step,
                _ => 8,
            };
            relayout |= self.scroll_by(view, scroll * step);
        }
        relayout
    }

    /// Scrolls `view` by `delta` pixels (clamped). Returns whether it moved.
    pub fn scroll_by(&mut self, view: UiId, delta: IVec2) -> bool {
        let extent = self.scroll_extent.get(&view).copied();
        let Some(node) = self.get_mut(view) else {
            return false;
        };
        if let Widget::Scroll { offset, .. } = &mut node.widget {
            let new = clamp_scroll(*offset + delta, extent);
            let moved = new != *offset;
            *offset = new;
            moved
        } else {
            false
        }
    }

    pub(crate) fn scroll_at(&self, point: IVec2) -> Option<UiId> {
        self.draw_order().into_iter().rev().find(|id| {
            self.in_scope(*id)
                && self
                    .get(*id)
                    .is_some_and(|n| n.shown && matches!(n.widget, Widget::Scroll { .. }))
                && self.visible_rect(*id).is_some_and(|r| r.contains(point))
        })
    }

    /// The interactive widget at `point` (UI pixels): the topmost exact hit, or for touch the
    /// nearest widget whose enlarged hit rectangle (see [`crate::touch_hit_rect`]) contains it.
    pub fn hit_test(&self, point: IVec2, kind: PointerKind, ctx: &UiContext<'_>) -> Option<UiId> {
        let candidates: Vec<(UiId, IRect, Option<IRect>)> = self
            .draw_order()
            .into_iter()
            .filter(|id| self.can_focus(*id))
            .filter_map(|id| {
                let node = self.get(id)?;
                Some((id, self.visible_rect(id)?, node.clip))
            })
            .collect();
        let exact = candidates
            .iter()
            .rev()
            .find(|(_, r, _)| r.contains(point))
            .map(|(id, _, _)| *id);
        if exact.is_some() || kind == PointerKind::Mouse {
            return exact;
        }
        let css = ctx
            .settings
            .touch_min_css_px
            .unwrap_or(ctx.theme.touch.min_target_css_px);
        let p2 = point * 2 + IVec2::ONE;
        candidates
            .iter()
            .filter_map(|(id, rect, clip)| {
                let hit = touch_hit_rect(
                    *rect,
                    css,
                    self.canvas.device_pixel_ratio,
                    self.canvas.scale,
                );
                let hit = match clip {
                    Some(c) => hit.intersect(c)?,
                    None => hit,
                };
                hit.contains(point)
                    .then(|| (*id, (rect.center2() - p2).as_i64vec2().length_squared()))
            })
            .min_by_key(|(_, d)| *d)
            .map(|(id, _)| id)
    }

    fn advance_typewriters(&mut self, dt: f32) {
        let events = &mut self.events;
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(node) = slot.node.as_mut() else {
                continue;
            };
            if !node.shown {
                continue;
            }
            let id = UiId {
                index: index as u32,
                generation: slot.generation,
            };
            let Widget::Label(label) = &mut node.widget else {
                continue;
            };
            let chars = label.plain_chars();
            let Some(tw) = label.typewriter.as_mut() else {
                continue;
            };
            if tw.is_finished() {
                continue;
            }
            let revealed = tw.update(dt, &chars, |c| {
                events.push(UiEvent::TypewriterChar {
                    node: id,
                    index: c.index,
                    ch: c.ch,
                });
            });
            if revealed > 0 && tw.is_finished() {
                events.push(UiEvent::TypewriterFinished(id));
            }
        }
    }

    /// Takes the events produced since the last call.
    pub fn drain_events(&mut self) -> Vec<UiEvent> {
        std::mem::take(&mut self.events)
    }

    /// Quads of the last update, in painter's order (UI pixels).
    pub fn draw_list(&self) -> &[UiQuad] {
        &self.draw_list
    }

    #[cfg(test)]
    pub(crate) fn last_pointer(&self) -> Option<PointerInput> {
        self.pointer
    }

    // ----------------------------------------------------------------- ordering

    fn tree_order_from(&self, root: UiId) -> Vec<UiId> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if let Some(node) = self.get(id) {
                out.push(id);
                stack.extend(node.children.iter().rev());
            }
        }
        out
    }

    pub(crate) fn tree_order(&self) -> Vec<UiId> {
        self.roots
            .iter()
            .flat_map(|r| self.tree_order_from(*r))
            .collect()
    }

    /// Roots in draw order: ordinary roots first, then pushed modal roots, bottom to top.
    fn root_draw_order(&self) -> Vec<UiId> {
        let modal = |r: &UiId| self.modals.iter().any(|m| m.root == *r);
        self.roots
            .iter()
            .copied()
            .filter(|r| !modal(r))
            .chain(self.modals.iter().map(|m| m.root))
            .collect()
    }

    fn draw_order(&self) -> Vec<UiId> {
        self.root_draw_order()
            .into_iter()
            .flat_map(|r| self.tree_order_from(r))
            .collect()
    }

    // ----------------------------------------------------------------- layout

    /// Lays every visible node out in whole UI pixels.
    pub fn layout(&mut self, ctx: &UiContext<'_>) {
        for slot in &mut self.slots {
            if let Some(node) = slot.node.as_mut() {
                node.shown = false;
            }
        }
        let canvas = IRect::from_pos_size(IVec2::ZERO, self.canvas.size);
        let safe_insets = Insets::new(
            self.canvas.safe_area.left + ctx.settings.safe_area.left,
            self.canvas.safe_area.top + ctx.settings.safe_area.top,
            self.canvas.safe_area.right + ctx.settings.safe_area.right,
            self.canvas.safe_area.bottom + ctx.settings.safe_area.bottom,
        );
        let safe = canvas.shrink(safe_insets);
        for root in self.roots.clone() {
            let Some(node) = self.get(root) else {
                continue;
            };
            if !node.visible {
                continue;
            }
            let area = if node.layout.ignore_safe_area {
                canvas
            } else {
                safe
            };
            let rect = self.place_in(root, area, ctx);
            self.arrange(root, rect, None, ctx);
        }
    }

    /// Size and position of `id` anchored inside `area` (overlay placement).
    fn place_in(&self, id: UiId, area: IRect, ctx: &UiContext<'_>) -> IRect {
        let Some(node) = self.get(id) else {
            return IRect::default();
        };
        let l = node.layout;
        let avail = area.shrink(l.margin);
        let w =
            resolve_dim(l.width, avail.size.x, || self.measure(id, ctx, None).x).max(l.min_size.x);
        let h = resolve_dim(l.height, avail.size.y, || self.measure(id, ctx, Some(w)).y)
            .max(l.min_size.y);
        let x = align(l.anchor.horizontal(), avail.min.x, avail.size.x, w) + l.offset.x;
        let y = align(l.anchor.vertical(), avail.min.y, avail.size.y, h) + l.offset.y;
        IRect::new(x, y, w, h)
    }

    pub(crate) fn padding(&self, node: &Node, theme: &UiTheme) -> Insets {
        let style = match &node.widget {
            Widget::Panel { style } => theme.panels.get(style).map(|p| p.padding),
            Widget::Button { style } => theme.buttons.get(style).map(|b| b.padding),
            _ => None,
        }
        .unwrap_or_default();
        let p = node.layout.padding;
        Insets::new(
            p.left + style.left,
            p.top + style.top,
            p.right + style.right,
            p.bottom + style.bottom,
        )
    }

    /// Size of `id` without margins; `width` is the final outer width when known (wrapping
    /// labels need it to measure their height).
    fn measure(&self, id: UiId, ctx: &UiContext<'_>, width: Option<u32>) -> UVec2 {
        let Some(node) = self.get(id) else {
            return UVec2::ZERO;
        };
        let l = node.layout;
        let pad = self.padding(node, ctx.theme);
        let outer_w = match (l.width, width) {
            (_, Some(w)) => Some(w),
            (Dim::Px(w), None) => Some(w),
            _ => None,
        };
        let inner_w = outer_w.map(|w| (w as i32 - pad.horizontal()).max(0) as u32);
        let content = self.measure_content(id, node, ctx, inner_w);
        let w = match l.width {
            Dim::Px(w) => w,
            _ => (content.x as i32 + pad.horizontal()).max(0) as u32,
        };
        let h = match l.height {
            Dim::Px(h) => h,
            _ => (content.y as i32 + pad.vertical()).max(0) as u32,
        };
        UVec2::new(w, h).max(l.min_size)
    }

    fn measure_content(
        &self,
        id: UiId,
        node: &Node,
        ctx: &UiContext<'_>,
        inner_w: Option<u32>,
    ) -> UVec2 {
        #[cfg(feature = "modern-text")]
        if let Some(label) = self.modern_labels.get(&id) {
            return label.size;
        }
        match &node.widget {
            Widget::Label(label) => self
                .label_layout(id, label, ctx, inner_w, Color::WHITE)
                .map_or(UVec2::ZERO, |(layout, _, _, scale)| {
                    let w = if label.wrap {
                        layout.size.x
                    } else {
                        layout.content_width
                    };
                    UVec2::new(w, layout.size.y) * scale
                }),
            Widget::Icon { source, .. } => {
                icon_source(source, ctx).map_or(UVec2::ZERO, |(_, rect)| rect.size())
            }
            Widget::Ring { style, .. } => ctx
                .theme
                .rings
                .get(style)
                .map_or(UVec2::ZERO, |r| UVec2::from(r.frame_size)),
            Widget::ProgressBar { style, .. } => {
                UVec2::new(0, ctx.theme.bars.get(style).map_or(4, |b| b.height))
            }
            Widget::Container
            | Widget::Panel { .. }
            | Widget::Button { .. }
            | Widget::Scroll { .. } => self.measure_children(node, ctx, inner_w),
        }
    }

    fn measure_children(&self, node: &Node, ctx: &UiContext<'_>, inner_w: Option<u32>) -> UVec2 {
        let children: Vec<(UVec2, Insets)> = node
            .children
            .iter()
            .filter_map(|c| {
                let child = self.get(*c)?;
                child.visible.then(|| {
                    let width = match child.layout.width {
                        Dim::Fill => inner_w
                            .map(|w| (w as i32 - child.layout.margin.horizontal()).max(0) as u32),
                        _ => None,
                    };
                    (self.measure(*c, ctx, width), child.layout.margin)
                })
            })
            .collect();
        if children.is_empty() {
            return UVec2::ZERO;
        }
        let outer = |(s, m): &(UVec2, Insets)| {
            IVec2::new(s.x as i32 + m.horizontal(), s.y as i32 + m.vertical()).max(IVec2::ZERO)
        };
        let n = children.len() as i32;
        let size = match node.layout.arrange {
            Arrange::Overlay => children.iter().map(outer).fold(IVec2::ZERO, IVec2::max),
            Arrange::Row { gap } => {
                let w: i32 = children.iter().map(|c| outer(c).x).sum::<i32>() + gap * (n - 1);
                let h = children.iter().map(|c| outer(c).y).max().unwrap_or(0);
                IVec2::new(w, h)
            }
            Arrange::Column { gap } => {
                let w = children.iter().map(|c| outer(c).x).max().unwrap_or(0);
                let h: i32 = children.iter().map(|c| outer(c).y).sum::<i32>() + gap * (n - 1);
                IVec2::new(w, h)
            }
            Arrange::Grid { columns, cell, gap } => {
                let cols = (columns.max(1) as i32).min(n);
                let rows = (n + cols - 1) / cols;
                let cell_w = if cell.x > 0 {
                    cell.x as i32
                } else {
                    children.iter().map(|c| outer(c).x).max().unwrap_or(0)
                };
                let cell_h = if cell.y > 0 {
                    cell.y as i32
                } else {
                    children.iter().map(|c| outer(c).y).max().unwrap_or(0)
                };
                IVec2::new(
                    cols * cell_w + (cols - 1) * gap.x,
                    rows * cell_h + (rows - 1) * gap.y,
                )
            }
        };
        size.max(IVec2::ZERO).as_uvec2()
    }

    fn arrange(&mut self, id: UiId, rect: IRect, clip: Option<IRect>, ctx: &UiContext<'_>) {
        let Some(node) = self.get_mut(id) else {
            return;
        };
        node.rect = rect;
        node.clip = clip;
        node.shown = true;
        let node = self.get(id).cloned().unwrap_or_else(Node::container);
        let pad = self.padding(&node, ctx.theme);
        let content = rect.shrink(pad);
        let (child_clip, shift) = match node.widget {
            Widget::Scroll { offset, .. } => (
                Some(clip.map_or(content, |c| c.intersect(&content).unwrap_or_default())),
                -offset,
            ),
            _ => (clip, IVec2::ZERO),
        };
        let children: Vec<UiId> = node
            .children
            .iter()
            .copied()
            .filter(|c| self.get(*c).is_some_and(|n| n.visible))
            .collect();
        if children.is_empty() {
            return;
        }
        let rects = self.child_rects(&node, &children, content, ctx);
        let mut extent = IVec2::ZERO;
        for (child, child_rect) in children.iter().zip(rects) {
            let margin = self.get(*child).map_or(Insets::ZERO, |c| c.layout.margin);
            extent = extent
                .max(child_rect.max() + IVec2::new(margin.right, margin.bottom) - content.min);
            #[cfg(feature = "i18n")]
            let child_rect = if node.mirror_for_locale && self.locale_rtl {
                let x = content.max().x - (child_rect.max().x - content.min.x);
                IRect::new(x, child_rect.min.y, child_rect.size.x, child_rect.size.y)
            } else {
                child_rect
            };
            self.arrange(*child, child_rect.translate(shift), child_clip, ctx);
        }
        if matches!(node.widget, Widget::Scroll { .. }) {
            let extent = extent.max(IVec2::ZERO).as_uvec2();
            self.scroll_extent.insert(id, (extent, content.size));
            // Keep the offset valid when the content shrinks.
            let size = content.size;
            if let Some(Widget::Scroll { offset, .. }) = self.get_mut(id).map(|n| &mut n.widget) {
                *offset = clamp_scroll_to(*offset, extent, size);
            }
        }
    }

    fn child_rects(
        &self,
        node: &Node,
        children: &[UiId],
        content: IRect,
        ctx: &UiContext<'_>,
    ) -> Vec<IRect> {
        match node.layout.arrange {
            Arrange::Overlay => children
                .iter()
                .map(|c| self.place_in(*c, content, ctx))
                .collect(),
            Arrange::Row { gap } => self.stack_rects(children, content, gap, true, ctx),
            Arrange::Column { gap } => self.stack_rects(children, content, gap, false, ctx),
            Arrange::Grid { columns, cell, gap } => {
                let cols = columns.max(1);
                let cell_w = if cell.x > 0 {
                    cell.x
                } else {
                    let gaps = gap.x.max(0) as u32 * (cols - 1);
                    content.size.x.saturating_sub(gaps) / cols
                };
                let cell_h = if cell.y > 0 {
                    cell.y
                } else {
                    children
                        .iter()
                        .filter_map(|c| {
                            let n = self.get(*c)?;
                            let m = n.layout.margin;
                            let w = (cell_w as i32 - m.horizontal()).max(0) as u32;
                            Some(
                                (self.measure(*c, ctx, Some(w)).y as i32 + m.vertical()).max(0)
                                    as u32,
                            )
                        })
                        .max()
                        .unwrap_or(0)
                };
                children
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let (col, row) = (i as u32 % cols, i as u32 / cols);
                        let cell_rect = IRect::new(
                            content.min.x + col as i32 * (cell_w as i32 + gap.x),
                            content.min.y + row as i32 * (cell_h as i32 + gap.y),
                            cell_w,
                            cell_h,
                        );
                        self.place_in(*c, cell_rect, ctx)
                    })
                    .collect()
            }
        }
    }

    /// Row (`horizontal`) or column placement with `Fill` sharing the leftover length.
    fn stack_rects(
        &self,
        children: &[UiId],
        content: IRect,
        gap: i32,
        horizontal: bool,
        ctx: &UiContext<'_>,
    ) -> Vec<IRect> {
        let main_len = if horizontal {
            content.size.x
        } else {
            content.size.y
        } as i32;
        let cross_len = if horizontal {
            content.size.y
        } else {
            content.size.x
        } as i32;
        // First pass: fixed main sizes.
        let mut mains: Vec<Option<i32>> = Vec::with_capacity(children.len());
        let mut used = gap * (children.len() as i32 - 1);
        let mut fills = 0;
        for c in children {
            let Some(n) = self.get(*c) else {
                mains.push(Some(0));
                continue;
            };
            let l = n.layout;
            let (dim, margin) = if horizontal {
                (l.width, l.margin.horizontal())
            } else {
                (l.height, l.margin.vertical())
            };
            used += margin;
            let size = match dim {
                Dim::Px(v) => Some(v as i32),
                Dim::Fill => None,
                Dim::Auto => {
                    let m = if horizontal {
                        self.measure(*c, ctx, None).x
                    } else {
                        let cross = match l.width {
                            Dim::Fill => Some((cross_len - l.margin.horizontal()).max(0) as u32),
                            _ => None,
                        };
                        self.measure(*c, ctx, cross).y
                    };
                    Some(m as i32)
                }
            };
            let min = if horizontal {
                l.min_size.x
            } else {
                l.min_size.y
            } as i32;
            let size = size.map(|s| s.max(min));
            match size {
                Some(s) => used += s,
                None => fills += 1,
            }
            mains.push(size);
        }
        let leftover = (main_len - used).max(0);
        let (share, mut extra) = if fills > 0 {
            (leftover / fills, leftover % fills)
        } else {
            (0, 0)
        };
        let mut cursor = if horizontal {
            content.min.x
        } else {
            content.min.y
        };
        let mut out = Vec::with_capacity(children.len());
        for (c, main) in children.iter().zip(mains) {
            let Some(n) = self.get(*c) else {
                out.push(IRect::default());
                continue;
            };
            let l = n.layout;
            let main = main.unwrap_or_else(|| {
                let bonus = i32::from(extra > 0);
                extra -= bonus;
                share + bonus
            });
            let (m_start, m_len, c_start, c_len) = if horizontal {
                (
                    l.margin.left,
                    l.margin.horizontal(),
                    l.margin.top,
                    l.margin.vertical(),
                )
            } else {
                (
                    l.margin.top,
                    l.margin.vertical(),
                    l.margin.left,
                    l.margin.horizontal(),
                )
            };
            let cross_avail = (cross_len - c_len).max(0);
            let cross_dim = if horizontal { l.height } else { l.width };
            let cross = match cross_dim {
                Dim::Px(v) => v as i32,
                Dim::Fill => cross_avail,
                Dim::Auto => {
                    if horizontal {
                        self.measure(*c, ctx, Some(main.max(0) as u32)).y as i32
                    } else {
                        self.measure(*c, ctx, None).x as i32
                    }
                }
            }
            .max(if horizontal {
                l.min_size.y
            } else {
                l.min_size.x
            } as i32);
            let cross_align = if horizontal {
                l.anchor.vertical()
            } else {
                l.anchor.horizontal()
            };
            let cross_origin = if horizontal {
                content.min.y
            } else {
                content.min.x
            } + c_start;
            let cross_pos = align(
                cross_align,
                cross_origin,
                cross_avail.max(0) as u32,
                cross.max(0) as u32,
            );
            let main_pos = cursor + m_start;
            let rect = if horizontal {
                IRect::new(main_pos, cross_pos, main.max(0) as u32, cross.max(0) as u32)
            } else {
                IRect::new(cross_pos, main_pos, cross.max(0) as u32, main.max(0) as u32)
            };
            out.push(rect.translate(l.offset));
            cursor += m_len + main + gap;
        }
        out
    }

    // ----------------------------------------------------------------- text helpers

    pub(crate) fn label_style_name<'a>(
        &'a self,
        id: UiId,
        label: &'a Label,
        theme: &'a UiTheme,
    ) -> Option<&'a str> {
        if !label.style.is_empty() {
            return Some(label.style.as_str());
        }
        let mut current = self.get(id).and_then(|n| n.parent);
        while let Some(c) = current {
            let node = self.get(c)?;
            if let Widget::Button { style } = &node.widget {
                return theme.buttons.get(style)?.text_style.as_deref();
            }
            current = node.parent;
        }
        None
    }

    /// Lays a label out for an inner width; returns the layout, its font, style and scale.
    fn label_layout<'a>(
        &self,
        id: UiId,
        label: &Label,
        ctx: &UiContext<'a>,
        inner_w: Option<u32>,
        color: Color,
    ) -> Option<(TextLayout, &'a Font, &'a TextStyle, u32)> {
        let style = ctx
            .theme
            .text_style(self.label_style_name(id, label, ctx.theme)?)?;
        let large = ctx.settings.large_text;
        let font_name = if large {
            style.large_font.as_deref().unwrap_or(&style.font)
        } else {
            &style.font
        };
        let font = ctx.fonts.get(font_name)?;
        let scale = if large {
            style.large_scale.unwrap_or(style.scale)
        } else {
            style.scale
        }
        .max(1)
            * ctx.settings.text_scale.max(1);
        let options = LayoutOptions {
            max_width: if label.wrap {
                inner_w.map(|w| w / scale)
            } else {
                None
            },
            align: label.align,
            line_spacing: style.line_spacing,
            letter_spacing: style.letter_spacing,
            color,
        };
        let spans = parse_markup(&label.text, |name| ctx.theme.color(name));
        Some((font.layout(&spans, &options), font, style, scale))
    }

    // ----------------------------------------------------------------- drawing

    fn build_draw_list(&mut self, ctx: &UiContext<'_>) {
        let mut out = Vec::new();
        let dim = ctx
            .theme
            .modal_dim
            .as_deref()
            .and_then(|c| ctx.theme.color(c));
        for root in self.root_draw_order() {
            if let (Some(color), true) = (dim, self.modals.iter().any(|m| m.root == root)) {
                let canvas = IRect::from_pos_size(IVec2::ZERO, self.canvas.size);
                push_solid(&mut out, ctx.theme, canvas, color, None);
            }
            self.draw_node(root, ctx, &mut out, Inherited::default(), IVec2::ZERO);
        }
        if let Some(focused) = self.focused().filter(|f| self.can_focus(*f)) {
            self.draw_focus(focused, ctx, &mut out);
        }
        if ctx.settings.show_cursor
            && let Some(pointer) = self.pointer.filter(|p| p.kind == PointerKind::Mouse)
            && let Some(cursor) = &ctx.theme.cursor
            && let Some((image, rect)) = ctx.theme.icon_source(&cursor.icon, ctx.assets)
        {
            out.push(UiQuad::new(
                image,
                rect,
                pointer.position - ctx.theme.cursor_hotspot(),
            ));
        }
        self.draw_list = out;
    }

    fn is_pressed_look(&self, id: UiId, flash: bool) -> bool {
        let pointer_down = self.pointer.is_some_and(|p| p.down);
        (self.pressed == Some(id) && pointer_down)
            || (flash && self.press_flash.is_some_and(|(f, _)| f == id))
    }

    fn draw_node<'a>(
        &'a self,
        id: UiId,
        ctx: &UiContext<'a>,
        out: &mut Vec<UiQuad>,
        inherited: Inherited<'a>,
        shift: IVec2,
    ) {
        let Some(node) = self.get(id) else {
            return;
        };
        if !node.shown {
            return;
        }
        let rect = node.rect.translate(shift);
        let clip = node.clip;
        let theme = ctx.theme;
        let mut child_inherited = inherited;
        let mut child_shift = shift;
        match &node.widget {
            Widget::Container | Widget::Scroll { .. } => {}
            Widget::Panel { style } => {
                if let Some(panel) = theme.panels.get(style) {
                    if let Some(color) = panel.color.as_deref().and_then(|c| theme.color(c)) {
                        push_solid(out, theme, rect, color, clip);
                    }
                    if let Some(slice) = &panel.slice {
                        let tint = panel
                            .tint
                            .as_deref()
                            .and_then(|t| theme.color(t))
                            .unwrap_or(Color::WHITE);
                        push_slice(out, ctx, slice, rect, tint, clip);
                    }
                }
            }
            Widget::Button { style } => {
                if let Some(button) = theme.buttons.get(style) {
                    let pressed = self
                        .is_pressed_look(id, ctx.settings.flash && !ctx.settings.reduced_motion);
                    let focused = self.focused == Some(id);
                    let hovered = self.hovered == Some(id);
                    let (slice, tint) = if !node.enabled {
                        (
                            pick(&[&button.disabled, &button.normal]),
                            pick(&[&button.disabled_tint, &button.tint]),
                        )
                    } else if pressed {
                        (
                            pick(&[
                                &button.pressed,
                                &button.focused,
                                &button.hover,
                                &button.normal,
                            ]),
                            pick(&[&button.pressed_tint, &button.hover_tint, &button.tint]),
                        )
                    } else if focused {
                        (
                            pick(&[&button.focused, &button.hover, &button.normal]),
                            pick(&[&button.hover_tint, &button.tint]),
                        )
                    } else if hovered {
                        (
                            pick(&[&button.hover, &button.normal]),
                            pick(&[&button.hover_tint, &button.tint]),
                        )
                    } else {
                        (pick(&[&button.normal]), pick(&[&button.tint]))
                    };
                    if let Some(slice) = slice {
                        let tint = tint.and_then(|t| theme.color(t)).unwrap_or(Color::WHITE);
                        push_slice(out, ctx, slice, rect, tint, clip);
                    }
                    let text_color = if node.enabled {
                        button.text_color.as_deref()
                    } else {
                        button
                            .disabled_text_color
                            .as_deref()
                            .or(button.text_color.as_deref())
                    };
                    child_inherited = Inherited {
                        color: text_color.and_then(|c| theme.color(c)).or(inherited.color),
                        style: button.text_style.as_deref().or(inherited.style),
                    };
                    if pressed {
                        child_shift += IVec2::from(button.pressed_offset);
                    }
                }
            }
            Widget::Label(label) => self.draw_label(id, node, label, rect, ctx, out, inherited),
            Widget::ProgressBar { style, value, max } => {
                if let Some(bar) = theme.bars.get(style) {
                    draw_bar(out, ctx, bar, rect, *value, *max, clip);
                }
            }
            Widget::Ring { style, value, max } => {
                if let Some(ring) = theme.rings.get(style)
                    && let Some(image) = theme.image(&ring.image)
                {
                    let frame = gauge_frame(*value, *max, ring.frames);
                    let src = ring.frame_rect(frame);
                    let pos = centered(rect, src.size());
                    push_quad(out, UiQuad::new(image.clone(), src, pos), clip);
                }
            }
            Widget::Icon { source, tint, bob } => {
                if let Some((image, src)) = icon_source(source, ctx) {
                    let mut pos = centered(rect, src.size());
                    let motion = !ctx.settings.reduced_motion;
                    if *bob && motion && (self.time * 2.0) as i64 % 2 == 1 {
                        pos.y -= 1;
                    }
                    push_quad(out, UiQuad::new(image, src, pos).with_tint(*tint), clip);
                }
            }
        }
        for child in &node.children {
            self.draw_node(*child, ctx, out, child_inherited, child_shift);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_label(
        &self,
        id: UiId,
        node: &Node,
        label: &Label,
        rect: IRect,
        ctx: &UiContext<'_>,
        out: &mut Vec<UiQuad>,
        inherited: Inherited<'_>,
    ) {
        let pad = self.padding(node, ctx.theme);
        let inner = rect.shrink(pad);
        let theme = ctx.theme;
        let style_color = self
            .label_style_name(id, label, theme)
            .and_then(|s| theme.text_style(s))
            .and_then(|s| theme.color(&s.color));
        let color = label
            .color
            .or(inherited.color)
            .or(style_color)
            .unwrap_or(Color::WHITE);
        #[cfg(feature = "modern-text")]
        if let Some(shaped) = self.modern_labels.get(&id) {
            let offset = shaped.origin(inner);
            let visible = label
                .typewriter
                .as_ref()
                .map_or(usize::MAX, |t| t.visible_chars());
            for glyph in shaped.quads.iter().filter(|g| g.reveal <= visible) {
                let mut quad = glyph.quad.clone();
                quad.position += offset;
                quad.tint = glyph.color.unwrap_or(color);
                push_quad(out, quad, node.clip);
            }
            #[cfg(feature = "accessibility")]
            if self.focused == Some(id)
                && let Some(entry) = &node.semantics.entry
            {
                let marks = entry.marks();
                let cursor = |byte| {
                    let (p, h) = shaped.cursor(byte);
                    (p + offset, h)
                };
                draw_entry_marks(marks, cursor, inner, ctx.theme, color, node.clip, out);
            }
            return;
        }
        let Some((layout, font, style, scale)) =
            self.label_layout(id, label, ctx, Some(inner.size.x), color)
        else {
            return;
        };
        let mut origin = inner.min;
        if !label.wrap {
            let text_w = layout.content_width * scale;
            let spare = inner.size.x as i32 - text_w as i32;
            origin.x += match label.align {
                engine_text::TextAlign::Left => 0,
                engine_text::TextAlign::Center => spare.div_euclid(2),
                engine_text::TextAlign::Right => spare,
            };
        }
        let shadow = style
            .shadow
            .as_deref()
            .and_then(|c| theme.color(c))
            .map(|c| TextShadow {
                color: c,
                offset: IVec2::from(style.shadow_offset),
            });
        let draw_style = TextDrawStyle { shadow, scale };
        let visible = label.typewriter.as_ref().map(|t| t.visible_chars());
        font.for_each_quad(
            &layout,
            origin,
            &draw_style,
            visible,
            |image, src, pos, size, tint| {
                push_quad(
                    out,
                    UiQuad {
                        image: image.clone(),
                        source: Some(src),
                        position: pos,
                        size,
                        tint,
                        flip_x: false,
                        flip_y: false,
                    },
                    node.clip,
                );
            },
        );
        #[cfg(feature = "accessibility")]
        if self.focused == Some(id)
            && let Some(entry) = &node.semantics.entry
        {
            let display = entry.display();
            let cursor = |byte| {
                let index = display[..byte].chars().count();
                let line = layout
                    .lines
                    .iter()
                    .find(|l| l.chars.contains(&index))
                    .or_else(|| layout.lines.last());
                let mut pen = line.map_or(0, |l| l.x);
                let start = line.map_or(0, |l| l.chars.start);
                let mut prev = None;
                for ch in layout.chars[start..index.min(layout.chars.len())]
                    .iter()
                    .copied()
                {
                    pen += prev.map_or(0, |c| font.metrics.kerning(c, ch))
                        + font
                            .metrics
                            .glyph_or_fallback(ch)
                            .map_or(0, |g| g.x_advance)
                        + style.letter_spacing;
                    prev = Some(ch);
                }
                (
                    origin + IVec2::new(pen, line.map_or(0, |l| l.y)) * scale as i32,
                    font.metrics.line_height() * scale,
                )
            };
            draw_entry_marks(entry.marks(), cursor, inner, theme, color, node.clip, out);
        }
    }

    fn draw_focus(&self, id: UiId, ctx: &UiContext<'_>, out: &mut Vec<UiQuad>) {
        let Some(node) = self.get(id) else {
            return;
        };
        let focus = &ctx.theme.focus;
        let theme = ctx.theme;
        // The outline stays on the widget's resting rectangle (not the pressed offset).
        let rect = node.rect.grow(Insets::all(focus.offset));
        let clip = node.clip.map(|c| c.grow(Insets::all(focus.offset.max(0))));
        let pulse = focus.pulse_hz.clamp(0.0, 2.0);
        let use_alt = pulse > 0.0
            && ctx.settings.pulse
            && !ctx.settings.reduced_motion
            && (self.time * pulse).fract() >= 0.5;
        let color_name = if use_alt {
            focus.alt_color.as_deref().unwrap_or(&focus.color)
        } else {
            &focus.color
        };
        let color = theme.color(color_name).unwrap_or(Color::WHITE);
        if let Some(slice) = &focus.slice {
            push_slice(out, ctx, slice, rect, color, clip);
            return;
        }
        let w = focus
            .width
            .max(1)
            .min(rect.size.x / 2)
            .min(rect.size.y / 2)
            .max(1);
        let (x, y) = (rect.min.x, rect.min.y);
        let (rw, rh) = (rect.size.x, rect.size.y);
        if rw < 2 || rh < 2 {
            return;
        }
        let mut segments: Vec<IRect> = Vec::new();
        if focus.corner_length == 0 {
            segments.push(IRect::new(x, y, rw, w));
            segments.push(IRect::new(x, y + (rh - w) as i32, rw, w));
            segments.push(IRect::new(x, y + w as i32, w, rh - 2 * w));
            segments.push(IRect::new(x + (rw - w) as i32, y + w as i32, w, rh - 2 * w));
        } else {
            let lx = focus.corner_length.min(rw / 2);
            let ly = focus.corner_length.min(rh / 2);
            let right = x + (rw - lx) as i32;
            let bottom = y + (rh - w) as i32;
            for (cx, cy) in [(x, y), (right, y), (x, bottom), (right, bottom)] {
                segments.push(IRect::new(cx, cy, lx, w));
            }
            let right_x = x + (rw - w) as i32;
            let lower = y + (rh - ly) as i32;
            for (cx, cy) in [(x, y), (right_x, y), (x, lower), (right_x, lower)] {
                segments.push(IRect::new(cx, cy, w, ly));
            }
        }
        for segment in segments {
            push_solid(out, theme, segment, color, clip);
        }
    }
}

// --------------------------------------------------------------------- free helpers

/// The first `Some` name.
fn pick<'a>(names: &[&'a Option<String>]) -> Option<&'a str> {
    names.iter().find_map(|n| n.as_deref())
}

fn resolve_dim(dim: Dim, avail: u32, measured: impl FnOnce() -> u32) -> u32 {
    match dim {
        Dim::Px(v) => v,
        Dim::Fill => avail,
        Dim::Auto => measured(),
    }
}

fn align(a: AxisAlign, start: i32, avail: u32, size: u32) -> i32 {
    let spare = avail as i32 - size as i32;
    match a {
        AxisAlign::Start => start,
        AxisAlign::Center => start + spare.div_euclid(2),
        AxisAlign::End => start + spare,
    }
}

fn centered(rect: IRect, size: UVec2) -> IVec2 {
    rect.min + (rect.size.as_ivec2() - size.as_ivec2()).max(IVec2::ZERO) / 2
}

fn clamp_scroll(offset: IVec2, extent: Option<(UVec2, UVec2)>) -> IVec2 {
    match extent {
        Some((extent, view)) => clamp_scroll_to(offset, extent, view),
        None => offset.max(IVec2::ZERO),
    }
}

fn clamp_scroll_to(offset: IVec2, extent: UVec2, view: UVec2) -> IVec2 {
    let max = (extent.as_ivec2() - view.as_ivec2()).max(IVec2::ZERO);
    offset.clamp(IVec2::ZERO, max)
}

fn icon_source(
    source: &IconSource,
    ctx: &UiContext<'_>,
) -> Option<(engine_assets::Handle<engine_assets::ImageAsset>, SpriteRect)> {
    match source {
        IconSource::None => None,
        IconSource::Theme(name) => ctx.theme.icon_source(name, ctx.assets),
        IconSource::Image { image, rect } => {
            let rect = match rect {
                Some(r) => *r,
                None => {
                    let i = ctx.assets?.get(image)?;
                    SpriteRect::new(0, 0, i.width, i.height)
                }
            };
            Some((image.clone(), rect))
        }
    }
}

/// Pushes `quad` cut to `clip` (source cropped in proportion; exact for unscaled quads).
fn push_quad(out: &mut Vec<UiQuad>, quad: UiQuad, clip: Option<IRect>) {
    let dest = IRect::from_pos_size(quad.position, quad.size);
    let Some(clip) = clip else {
        if !dest.is_empty() {
            out.push(quad);
        }
        return;
    };
    let Some(visible) = dest.intersect(&clip) else {
        return;
    };
    if visible == dest {
        out.push(quad);
        return;
    }
    let Some(src) = quad.source else {
        return; // whole-image quads inside scroll views need an explicit rect
    };
    let map = |d: i32, dest_len: u32, src_len: u32| -> u32 {
        (i64::from(d) * i64::from(src_len) / i64::from(dest_len.max(1))) as u32
    };
    let cut0 = visible.min - dest.min;
    let cut1 = visible.max() - dest.min;
    let (mut x0, mut x1) = (
        map(cut0.x, dest.size.x, src.width),
        map(cut1.x, dest.size.x, src.width),
    );
    let (mut y0, mut y1) = (
        map(cut0.y, dest.size.y, src.height),
        map(cut1.y, dest.size.y, src.height),
    );
    if quad.flip_x {
        (x0, x1) = (src.width - x1, src.width - x0);
    }
    if quad.flip_y {
        (y0, y1) = (src.height - y1, src.height - y0);
    }
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    out.push(UiQuad {
        source: Some(SpriteRect::new(src.x + x0, src.y + y0, x1 - x0, y1 - y0)),
        position: visible.min,
        size: visible.size,
        ..quad
    });
}

#[cfg(feature = "accessibility")]
fn draw_entry_marks(
    marks: (usize, std::ops::Range<usize>),
    cursor: impl Fn(usize) -> (IVec2, u32),
    inner: IRect,
    theme: &UiTheme,
    color: Color,
    clip: Option<IRect>,
    out: &mut Vec<UiQuad>,
) {
    if inner.is_empty() {
        return;
    }
    let Some(clip) = clip.map_or(Some(inner), |c| c.intersect(&inner)) else {
        return;
    };
    let (pos, height) = cursor(marks.0);
    // A steady insertion mark stays readable when motion and flashes are disabled.
    let x = pos.x.clamp(inner.min.x, inner.max().x - 1);
    push_solid(
        out,
        theme,
        IRect::new(x, pos.y, 1, height),
        color,
        Some(clip),
    );
    if !marks.1.is_empty() {
        let (a, _) = cursor(marks.1.start);
        let (b, h) = cursor(marks.1.end);
        if a.y == b.y {
            push_solid(
                out,
                theme,
                IRect::new(
                    a.x.min(b.x),
                    a.y + h.saturating_sub(1) as i32,
                    a.x.abs_diff(b.x).max(1),
                    1,
                ),
                color,
                Some(clip),
            );
        }
    }
}

fn push_solid(
    out: &mut Vec<UiQuad>,
    theme: &UiTheme,
    rect: IRect,
    color: Color,
    clip: Option<IRect>,
) {
    if let Some(white) = theme.white_pixel() {
        push_quad(
            out,
            UiQuad::new(white.clone(), SpriteRect::new(0, 0, 1, 1), rect.min)
                .with_size(rect.size)
                .with_tint(color),
            clip,
        );
    }
}

fn push_slice(
    out: &mut Vec<UiQuad>,
    ctx: &UiContext<'_>,
    slice: &str,
    rect: IRect,
    tint: Color,
    clip: Option<IRect>,
) {
    let Some((style, image, src)) = ctx.theme.slice_source(slice, ctx.assets) else {
        return;
    };
    for q in nine_slice(src, style.border, rect, style.edges, style.center) {
        push_quad(
            out,
            UiQuad::new(image.clone(), q.source, q.dest.min)
                .with_size(q.dest.size)
                .with_tint(tint),
            clip,
        );
    }
}

fn draw_bar(
    out: &mut Vec<UiQuad>,
    ctx: &UiContext<'_>,
    bar: &crate::theme::BarStyle,
    rect: IRect,
    value: f32,
    max: f32,
    clip: Option<IRect>,
) {
    let theme = ctx.theme;
    if let Some(color) = bar.track_color.as_deref().and_then(|c| theme.color(c)) {
        push_solid(out, theme, rect, color, clip);
    }
    if let Some(track) = &bar.track {
        push_slice(out, ctx, track, rect, Color::WHITE, clip);
    }
    let area = rect.shrink(bar.fill_inset);
    if area.is_empty() {
        return;
    }
    let ratio = if max > 0.0 && value.is_finite() {
        (value / max).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut thresholds: Vec<_> = bar.fill_colors.iter().collect();
    thresholds.sort_by(|a, b| a.below.total_cmp(&b.below));
    let fill_name = thresholds
        .iter()
        .find(|t| ratio <= t.below)
        .map_or(bar.fill_color.as_str(), |t| t.color.as_str());
    let fill = theme.color(fill_name).unwrap_or(Color::WHITE);
    let highlight = bar.fill_highlight.as_deref().and_then(|c| theme.color(c));
    let fill_run = |x: i32, w: u32, out: &mut Vec<UiQuad>| {
        if w == 0 {
            return;
        }
        let run = IRect::new(x, area.min.y, w, area.size.y);
        push_solid(out, theme, run, fill, clip);
        if let Some(h) = highlight {
            push_solid(out, theme, IRect::new(x, area.min.y, w, 1), h, clip);
        }
    };
    if bar.segments > 0 {
        let empty = bar.empty_color.as_deref().and_then(|c| theme.color(c));
        for (x, filled, w) in segmented_fill(value, max, area.size.x, bar.segments, bar.segment_gap)
        {
            let sx = area.min.x + x as i32;
            if let Some(e) = empty {
                push_solid(
                    out,
                    theme,
                    IRect::new(sx, area.min.y, w, area.size.y),
                    e,
                    clip,
                );
            }
            fill_run(sx, filled, out);
        }
    } else {
        let px = bar_fill_pixels(value, max, area.size.x);
        fill_run(area.min.x, px, out);
    }
}
