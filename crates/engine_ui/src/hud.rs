//! Generic HUD building blocks assembled from theme styles: a dialogue box with a name tab and
//! typewriter text, a name / HP badge with a bar and a level ring, and a command dock.
//!
//! Every look (colours, frames, fonts) comes from the [`crate::UiTheme`] style names in the
//! configs, so the same blocks reskin for any game.

use engine_text::{TextAlign, TypewriterConfig};
use glam::{IVec2, UVec2};

use crate::geometry::Insets;
use crate::node::{Anchor, Arrange, Dim, Layout, Node, UiId};
use crate::tree::UiTree;

/// Placement of a HUD block inside its parent (or the canvas).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// Anchor inside the parent.
    pub anchor: Anchor,
    /// Size in UI pixels (`None` = fit the content).
    pub size: Option<UVec2>,
    /// Displacement after anchoring.
    pub offset: IVec2,
    /// Margin inside the parent.
    pub margin: Insets,
}

impl Placement {
    /// A fixed-size block at `anchor`.
    pub const fn new(anchor: Anchor, width: u32, height: u32) -> Self {
        Self {
            anchor,
            size: Some(UVec2::new(width, height)),
            offset: IVec2::ZERO,
            margin: Insets::ZERO,
        }
    }

    /// Builder: margin.
    #[must_use]
    pub const fn with_margin(mut self, margin: Insets) -> Self {
        self.margin = margin;
        self
    }

    /// Builder: offset.
    #[must_use]
    pub const fn with_offset(mut self, x: i32, y: i32) -> Self {
        self.offset = IVec2::new(x, y);
        self
    }

    fn layout(&self) -> Layout {
        let (width, height) = match self.size {
            Some(s) => (Dim::Px(s.x), Dim::Px(s.y)),
            None => (Dim::Auto, Dim::Auto),
        };
        Layout {
            anchor: self.anchor,
            offset: self.offset,
            width,
            height,
            margin: self.margin,
            ..Layout::default()
        }
    }
}

/// Styles and placement of a [`DialogueBox`].
#[derive(Debug, Clone, PartialEq)]
pub struct DialogueBoxConfig {
    /// Where the box goes.
    pub placement: Placement,
    /// Panel style of the box.
    pub panel_style: String,
    /// Panel style of the name tab.
    pub tab_style: String,
    /// Text style of the speaker name.
    pub name_style: String,
    /// Text style of the body.
    pub text_style: String,
    /// Optional panel style of a vertical accent bar on the left.
    pub accent_style: Option<String>,
    /// Accent bar width.
    pub accent_width: u32,
    /// Optional theme icon shown (bobbing) when the text is complete.
    pub next_icon: Option<String>,
    /// Name tab position relative to the box's top-left corner.
    pub tab_offset: IVec2,
    /// Reveal pacing.
    pub typewriter: TypewriterConfig,
}

impl Default for DialogueBoxConfig {
    fn default() -> Self {
        Self {
            placement: Placement::new(Anchor::Bottom, 400, 64).with_margin(Insets::all(8)),
            panel_style: "dialogue".into(),
            tab_style: "name_tab".into(),
            name_style: "name".into(),
            text_style: "dialogue".into(),
            accent_style: None,
            accent_width: 3,
            next_icon: None,
            tab_offset: IVec2::new(12, -12),
            typewriter: TypewriterConfig::default(),
        }
    }
}

/// What [`DialogueBox::advance`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogueAdvance {
    /// The text was still typing and is now fully shown.
    Revealed,
    /// The text was already complete: the game should show the next line or close the box.
    Finished,
}

/// A dialogue box: a panel with typewriter body text, a name tab, an optional accent bar and
/// a "more" indicator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogueBox {
    /// Root container (show / hide this).
    pub root: UiId,
    /// The box panel.
    pub panel: UiId,
    /// Accent bar.
    pub accent: Option<UiId>,
    /// Typewriter body label.
    pub body: UiId,
    /// Name tab panel.
    pub tab: UiId,
    /// Speaker name label.
    pub name: UiId,
    /// "More" indicator.
    pub next: Option<UiId>,
}

impl DialogueBox {
    /// Builds the box under `parent` (or as a root).
    pub fn build(tree: &mut UiTree, parent: Option<UiId>, config: &DialogueBoxConfig) -> Self {
        let root = tree.add(
            parent,
            Node::container()
                .with_layout(config.placement.layout())
                .named("dialogue"),
        );
        let panel = tree.add(
            Some(root),
            Node::panel(config.panel_style.clone()).size(Dim::Fill, Dim::Fill),
        );
        let accent = config.accent_style.as_ref().map(|style| {
            tree.add(
                Some(panel),
                Node::panel(style.clone())
                    .anchor(Anchor::Left)
                    .size(Dim::Px(config.accent_width), Dim::Fill),
            )
        });
        let text_left = if accent.is_some() {
            config.accent_width as i32 + 5
        } else {
            0
        };
        let body = tree.add(
            Some(panel),
            Node::typewriter_label("", config.text_style.clone(), config.typewriter.clone())
                .size(Dim::Fill, Dim::Fill)
                .margin(Insets::new(text_left, 0, 10, 0)),
        );
        let next = config.next_icon.as_ref().map(|icon| {
            tree.add(
                Some(panel),
                Node::icon(icon.clone())
                    .anchor(Anchor::BottomRight)
                    .bob(true)
                    .visible(false),
            )
        });
        let tab = tree.add(
            Some(root),
            Node::panel(config.tab_style.clone())
                .anchor(Anchor::TopLeft)
                .offset(config.tab_offset.x, config.tab_offset.y),
        );
        let name = tree.add(Some(tab), Node::label("", config.name_style.clone()));
        Self {
            root,
            panel,
            accent,
            body,
            tab,
            name,
            next,
        }
    }

    /// Shows `name` in the tab, or hides the tab for `None`.
    pub fn set_speaker(&self, tree: &mut UiTree, name: Option<&str>) {
        tree.set_visible(self.tab, name.is_some());
        tree.set_text(self.name, name.unwrap_or_default());
    }

    /// Starts revealing `text` (colour markup allowed).
    pub fn set_text(&self, tree: &mut UiTree, text: &str) {
        tree.set_text(self.body, text);
        if let Some(next) = self.next {
            tree.set_visible(next, false);
        }
    }

    /// Starts a line using its catalog key and typed arguments.
    #[cfg(feature = "i18n")]
    pub fn set_message(&self, tree: &mut UiTree, message: engine_text::i18n::Message) {
        tree.set_message(self.body, message);
        if let Some(next) = self.next {
            tree.set_visible(next, false);
        }
    }

    /// Whether the body is still typing.
    pub fn is_typing(&self, tree: &UiTree) -> bool {
        tree.is_typing(self.body)
    }

    /// Confirm on the box: reveals the rest of the line, or reports that it is finished.
    pub fn advance(&self, tree: &mut UiTree) -> DialogueAdvance {
        if tree.skip_typewriter(self.body) {
            self.sync(tree);
            DialogueAdvance::Revealed
        } else {
            DialogueAdvance::Finished
        }
    }

    /// Shows the "more" indicator once the text is complete (call once per frame).
    pub fn sync(&self, tree: &mut UiTree) {
        if let Some(next) = self.next {
            let typing = self.is_typing(tree);
            tree.set_visible(next, !typing);
        }
    }
}

/// Styles and placement of a [`StatusBadge`].
#[derive(Debug, Clone, PartialEq)]
pub struct StatusBadgeConfig {
    /// Where the badge goes.
    pub placement: Placement,
    /// Panel style of the badge.
    pub panel_style: String,
    /// Panel style of the name tab.
    pub tab_style: String,
    /// Text style of the name.
    pub name_style: String,
    /// Text style of the "HP" caption.
    pub caption_style: String,
    /// Text style of the HP numbers.
    pub value_style: String,
    /// Progress bar style.
    pub bar_style: String,
    /// Bar height in UI pixels.
    pub bar_height: u32,
    /// Optional ring style for the level ring (for example experience progress).
    pub ring_style: Option<String>,
    /// Text style of the level number inside the ring.
    pub level_style: String,
    /// Optional panel style of a vertical accent bar on the left.
    pub accent_style: Option<String>,
    /// Accent bar width.
    pub accent_width: u32,
    /// Theme icons shown in a row (for example type icons).
    pub icons: Vec<String>,
    /// Name tab position relative to the badge's top-left corner.
    pub tab_offset: IVec2,
    /// Caption before the bar's numbers.
    pub caption: String,
}

impl Default for StatusBadgeConfig {
    fn default() -> Self {
        Self {
            placement: Placement::new(Anchor::TopRight, 150, 52).with_margin(Insets::all(8)),
            panel_style: "badge".into(),
            tab_style: "name_tab".into(),
            name_style: "name".into(),
            caption_style: "caption".into(),
            value_style: "value".into(),
            bar_style: "hp".into(),
            bar_height: 6,
            ring_style: Some("level_ring".into()),
            level_style: "level".into(),
            accent_style: None,
            accent_width: 3,
            icons: Vec::new(),
            tab_offset: IVec2::new(8, -12),
            caption: "HP".into(),
        }
    }
}

/// A name / HP badge: name tab, icon row, HP bar with caption and numbers, and a level ring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusBadge {
    /// Root container.
    pub root: UiId,
    /// Badge panel.
    pub panel: UiId,
    /// Name tab panel.
    pub tab: UiId,
    /// Name label.
    pub name: UiId,
    /// Icon slots.
    pub icons: Vec<UiId>,
    /// HP bar.
    pub bar: UiId,
    /// Caption label.
    pub caption: UiId,
    /// Numbers label.
    pub value: UiId,
    /// Level ring.
    pub ring: Option<UiId>,
    /// Level label (inside the ring when there is one).
    pub level: UiId,
}

impl StatusBadge {
    /// Builds the badge under `parent` (or as a root).
    pub fn build(tree: &mut UiTree, parent: Option<UiId>, config: &StatusBadgeConfig) -> Self {
        let root = tree.add(
            parent,
            Node::container()
                .with_layout(config.placement.layout())
                .named("status_badge"),
        );
        let panel = tree.add(
            Some(root),
            Node::panel(config.panel_style.clone()).size(Dim::Fill, Dim::Fill),
        );
        let left = match &config.accent_style {
            Some(style) => {
                tree.add(
                    Some(panel),
                    Node::panel(style.clone())
                        .anchor(Anchor::Left)
                        .size(Dim::Px(config.accent_width), Dim::Fill),
                );
                config.accent_width as i32 + 4
            }
            None => 0,
        };
        let column = tree.add(
            Some(panel),
            Node::container()
                .size(Dim::Fill, Dim::Fill)
                .margin(Insets::new(left, 0, 0, 0))
                .arrange(Arrange::Column { gap: 2 }),
        );
        // Row 1: icons, then the level ring on the right.
        let top = tree.add(
            Some(column),
            Node::container()
                .size(Dim::Fill, Dim::Auto)
                .arrange(Arrange::Row { gap: 2 }),
        );
        let icons = config
            .icons
            .iter()
            .map(|icon| tree.add(Some(top), Node::icon(icon.clone()).anchor(Anchor::Left)))
            .collect();
        tree.add(Some(top), Node::container().size(Dim::Fill, Dim::Px(1)));
        let (ring, level) = match &config.ring_style {
            Some(style) => {
                let ring = tree.add(Some(top), Node::ring(style.clone(), 0.0, 1.0));
                let level = tree.add(
                    Some(ring),
                    Node::label("", config.level_style.clone()).anchor(Anchor::Center),
                );
                (Some(ring), level)
            }
            None => (
                None,
                tree.add(Some(top), Node::label("", config.level_style.clone())),
            ),
        };
        // Row 2: the bar.
        let bar = tree.add(
            Some(column),
            Node::progress_bar(config.bar_style.clone(), 1.0, 1.0)
                .size(Dim::Fill, Dim::Px(config.bar_height)),
        );
        // Row 3: caption left, numbers right.
        let bottom = tree.add(Some(column), Node::container().size(Dim::Fill, Dim::Auto));
        let caption = tree.add(
            Some(bottom),
            Node::label(config.caption.clone(), config.caption_style.clone()).anchor(Anchor::Left),
        );
        let value = tree.add(
            Some(bottom),
            Node::label("", config.value_style.clone())
                .anchor(Anchor::Right)
                .align(TextAlign::Right),
        );
        let tab = tree.add(
            Some(root),
            Node::panel(config.tab_style.clone())
                .anchor(Anchor::TopLeft)
                .offset(config.tab_offset.x, config.tab_offset.y),
        );
        let name = tree.add(Some(tab), Node::label("", config.name_style.clone()));
        Self {
            root,
            panel,
            tab,
            name,
            icons,
            bar,
            caption,
            value,
            ring,
            level,
        }
    }

    /// Sets the name in the tab.
    pub fn set_name(&self, tree: &mut UiTree, name: &str) {
        tree.set_text(self.name, name);
    }

    /// Sets the bar to `current / max` and the numbers to `"current / max"`.
    pub fn set_hp(&self, tree: &mut UiTree, current: u32, max: u32) {
        tree.set_value(self.bar, current as f32, max as f32);
        tree.set_text(self.value, format!("{current} / {max}"));
    }

    /// Sets the bar and shows a percentage instead of numbers (for opponents).
    pub fn set_hp_percent(&self, tree: &mut UiTree, current: u32, max: u32) {
        tree.set_value(self.bar, current as f32, max as f32);
        let percent = if max == 0 {
            0
        } else {
            (u64::from(current) * 100).div_ceil(u64::from(max)).min(100)
        };
        tree.set_text(self.value, format!("{percent}%"));
    }

    /// Sets the level number and the ring's progress (`value / max`).
    pub fn set_level(&self, tree: &mut UiTree, level: u32, progress: f32, max: f32) {
        tree.set_text(self.level, level.to_string());
        if let Some(ring) = self.ring {
            tree.set_value(ring, progress, max);
        }
    }
}

/// One command of a [`CommandDock`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    /// Button caption.
    pub label: String,
    /// Button style (for example one per type colour).
    pub style: String,
    /// Theme icon for the icon slot (empty = an empty slot).
    pub icon: String,
}

impl CommandSpec {
    /// A command with a caption, button style and icon.
    pub fn new(
        label: impl Into<String>,
        style: impl Into<String>,
        icon: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            style: style.into(),
            icon: icon.into(),
        }
    }
}

/// Styles and placement of a [`CommandDock`].
#[derive(Debug, Clone, PartialEq)]
pub struct CommandDockConfig {
    /// Where the dock goes (`size: None` fits the buttons).
    pub placement: Placement,
    /// Panel style of the dock.
    pub panel_style: String,
    /// Text style of the button captions.
    pub label_style: String,
    /// Buttons, left to right.
    pub commands: Vec<CommandSpec>,
    /// Size of every button.
    pub button_size: UVec2,
    /// Pixels between buttons.
    pub gap: i32,
    /// Optional tab above the dock (for example "Pip's turn").
    pub tab_text: Option<String>,
    /// Tab panel style.
    pub tab_style: String,
    /// Tab text style.
    pub tab_text_style: String,
    /// Optional tab icon.
    pub tab_icon: Option<String>,
    /// Tab position relative to the dock's top-left corner.
    pub tab_offset: IVec2,
}

impl Default for CommandDockConfig {
    fn default() -> Self {
        Self {
            placement: Placement {
                anchor: Anchor::BottomRight,
                size: None,
                offset: IVec2::ZERO,
                margin: Insets::all(8),
            },
            panel_style: "dock".into(),
            label_style: "command".into(),
            commands: Vec::new(),
            button_size: UVec2::new(44, 34),
            gap: 4,
            tab_text: None,
            tab_style: "turn_tab".into(),
            tab_text_style: "tab".into(),
            tab_icon: None,
            tab_offset: IVec2::new(8, -11),
        }
    }
}

/// A row of command buttons, each with an icon slot and a caption, inside a panel, with an
/// optional tab. Buttons navigate with Left / Right and report `UiEvent::Activated`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDock {
    /// Root container.
    pub root: UiId,
    /// Dock panel.
    pub panel: UiId,
    /// Buttons, left to right.
    pub buttons: Vec<UiId>,
    /// Icon slot of each button.
    pub icons: Vec<UiId>,
    /// Caption of each button.
    pub labels: Vec<UiId>,
    /// Tab panel.
    pub tab: Option<UiId>,
    /// Tab label.
    pub tab_label: Option<UiId>,
}

impl CommandDock {
    /// Builds the dock under `parent` (or as a root).
    pub fn build(tree: &mut UiTree, parent: Option<UiId>, config: &CommandDockConfig) -> Self {
        let root = tree.add(
            parent,
            Node::container()
                .with_layout(config.placement.layout())
                .named("command_dock"),
        );
        let panel = tree.add(
            Some(root),
            Node::panel(config.panel_style.clone())
                .size(
                    if config.placement.size.is_some() {
                        Dim::Fill
                    } else {
                        Dim::Auto
                    },
                    if config.placement.size.is_some() {
                        Dim::Fill
                    } else {
                        Dim::Auto
                    },
                )
                .arrange(Arrange::Row { gap: config.gap }),
        );
        let mut buttons = Vec::new();
        let mut icons = Vec::new();
        let mut labels = Vec::new();
        for command in &config.commands {
            let button = tree.add(
                Some(panel),
                Node::button(command.style.clone())
                    .size_px(config.button_size.x, config.button_size.y)
                    .anchor(Anchor::Center)
                    .arrange(Arrange::Column { gap: 1 })
                    .named(command.label.clone()),
            );
            icons.push(tree.add(
                Some(button),
                Node::icon(command.icon.clone()).anchor(Anchor::Top),
            ));
            labels.push(tree.add(
                Some(button),
                Node::label(command.label.clone(), config.label_style.clone()).anchor(Anchor::Top),
            ));
            buttons.push(button);
        }
        let (tab, tab_label) = match &config.tab_text {
            Some(text) => {
                let tab = tree.add(
                    Some(root),
                    Node::panel(config.tab_style.clone())
                        .anchor(Anchor::TopLeft)
                        .offset(config.tab_offset.x, config.tab_offset.y)
                        .arrange(Arrange::Row { gap: 2 }),
                );
                if let Some(icon) = &config.tab_icon {
                    tree.add(Some(tab), Node::icon(icon.clone()).anchor(Anchor::Left));
                }
                let label = tree.add(
                    Some(tab),
                    Node::label(text.clone(), config.tab_text_style.clone()).anchor(Anchor::Left),
                );
                (Some(tab), Some(label))
            }
            None => (None, None),
        };
        Self {
            root,
            panel,
            buttons,
            icons,
            labels,
            tab,
            tab_label,
        }
    }

    /// Index of the button `id`.
    pub fn index_of(&self, id: UiId) -> Option<usize> {
        self.buttons.iter().position(|b| *b == id)
    }

    /// Enables or disables button `index`.
    pub fn set_enabled(&self, tree: &mut UiTree, index: usize, enabled: bool) {
        if let Some(b) = self.buttons.get(index) {
            tree.set_enabled(*b, enabled);
        }
    }

    /// Replaces the caption of button `index`.
    pub fn set_label(&self, tree: &mut UiTree, index: usize, text: &str) {
        if let Some(l) = self.labels.get(index) {
            tree.set_text(*l, text);
        }
    }

    /// Replaces the tab text.
    pub fn set_tab_text(&self, tree: &mut UiTree, text: &str) {
        if let Some(l) = self.tab_label {
            tree.set_text(l, text);
        }
    }
}
