//! Widget nodes and their layout description.

use engine_assets::{Handle, ImageAsset};
use engine_core::Color;
use engine_render::SpriteRect;
use engine_text::{TextAlign, Typewriter, TypewriterConfig, parse_markup, plain_text};
use glam::{IVec2, UVec2};
use serde::{Deserialize, Serialize};

use crate::geometry::{IRect, Insets};

/// Stable handle to a node of a [`crate::UiTree`] (generational: stale ids are rejected).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

/// Where a node sits inside its parent's content box (overlay parents), or how it is aligned
/// on the cross axis (row / column parents) and inside its cell (grid parents).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// Top-left corner.
    #[default]
    TopLeft,
    /// Top edge, centred.
    Top,
    /// Top-right corner.
    TopRight,
    /// Left edge, centred vertically.
    Left,
    /// Centre.
    Center,
    /// Right edge, centred vertically.
    Right,
    /// Bottom-left corner.
    BottomLeft,
    /// Bottom edge, centred.
    Bottom,
    /// Bottom-right corner.
    BottomRight,
}

/// Start, centre or end of an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AxisAlign {
    Start,
    Center,
    End,
}

impl Anchor {
    pub(crate) fn horizontal(self) -> AxisAlign {
        match self {
            Self::TopLeft | Self::Left | Self::BottomLeft => AxisAlign::Start,
            Self::Top | Self::Center | Self::Bottom => AxisAlign::Center,
            Self::TopRight | Self::Right | Self::BottomRight => AxisAlign::End,
        }
    }

    pub(crate) fn vertical(self) -> AxisAlign {
        match self {
            Self::TopLeft | Self::Top | Self::TopRight => AxisAlign::Start,
            Self::Left | Self::Center | Self::Right => AxisAlign::Center,
            Self::BottomLeft | Self::Bottom | Self::BottomRight => AxisAlign::End,
        }
    }
}

/// Size of a node along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dim {
    /// Fit the content (text, icon, children) plus padding.
    #[default]
    Auto,
    /// Exactly this many UI pixels.
    Px(u32),
    /// The space the parent gives (overlay: the content box minus margins; row / column: an
    /// equal share of the leftover length on the main axis).
    Fill,
}

/// How a node places its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Arrange {
    /// Each child is anchored independently inside the content box.
    #[default]
    Overlay,
    /// Children left to right with `gap` pixels between them.
    Row {
        /// Pixels between children.
        gap: i32,
    },
    /// Children top to bottom with `gap` pixels between them.
    Column {
        /// Pixels between children.
        gap: i32,
    },
    /// Children in row-major cells.
    Grid {
        /// Cells per row.
        columns: u32,
        /// Cell size; `0` on an axis means "share the width" (x) or "tallest child" (y).
        cell: UVec2,
        /// Pixels between cells.
        gap: IVec2,
    },
}

/// Layout description of a node, resolved to whole UI pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Layout {
    /// Placement inside the parent.
    pub anchor: Anchor,
    /// Extra displacement after anchoring (+X right, +Y down).
    pub offset: IVec2,
    /// Width rule.
    pub width: Dim,
    /// Height rule.
    pub height: Dim,
    /// Space kept around the node inside its parent.
    pub margin: Insets,
    /// Space between the node's edge and its content (added to the theme style padding).
    pub padding: Insets,
    /// How children are placed.
    pub arrange: Arrange,
    /// Lower bound of the node's size.
    pub min_size: UVec2,
    /// Root nodes only: lay out against the whole canvas, ignoring the safe-area insets.
    pub ignore_safe_area: bool,
}

/// Explicit focus targets that override spatial navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NavOverrides {
    /// Target of `Up`.
    pub up: Option<UiId>,
    /// Target of `Down`.
    pub down: Option<UiId>,
    /// Target of `Left`.
    pub left: Option<UiId>,
    /// Target of `Right`.
    pub right: Option<UiId>,
}

/// A label: markup text in a theme text style, with optional wrapping and typewriter reveal.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    /// Text with `[c=…]` colour markup (theme colour names allowed).
    pub text: String,
    /// Replaceable message binding and the revision last used to format it.
    #[cfg(feature = "i18n")]
    pub message: Option<(engine_text::i18n::Message, Option<u64>)>,
    /// Theme text style.
    pub style: String,
    /// Colour override (else the enclosing button's text colour, else the style colour).
    pub color: Option<Color>,
    /// Line alignment inside the node.
    pub align: TextAlign,
    /// Wrap at the node's width.
    pub wrap: bool,
    /// Typewriter reveal; `None` shows the whole text.
    pub typewriter: Option<Typewriter>,
}

impl Label {
    pub(crate) fn replace_text(&mut self, text: String) {
        self.text = text;
        if self.typewriter.is_some() {
            let total = self.plain_chars().len();
            if let Some(reveal) = &mut self.typewriter {
                reveal.restart(total);
            }
        }
    }

    /// The characters of the text without markup (what the typewriter reveals).
    pub fn plain_chars(&self) -> Vec<char> {
        plain_text(&parse_markup(&self.text, |_| None))
            .chars()
            .collect()
    }
}

/// Image shown by an [`Widget::Icon`].
#[derive(Debug, Clone, PartialEq, Default)]
pub enum IconSource {
    /// Nothing (an empty icon slot).
    #[default]
    None,
    /// A theme icon by name.
    Theme(String),
    /// A region of an image.
    Image {
        /// The image.
        image: Handle<ImageAsset>,
        /// Region (`None` = whole image).
        rect: Option<SpriteRect>,
    },
}

/// What a node draws and how it behaves.
#[derive(Debug, Clone, PartialEq)]
pub enum Widget {
    /// Invisible grouping node.
    Container,
    /// A theme panel (solid fill and / or 9-slice).
    Panel {
        /// Panel style name.
        style: String,
    },
    /// Text.
    Label(Label),
    /// A focusable, clickable 9-slice with per-state looks; its children are its content.
    Button {
        /// Button style name.
        style: String,
    },
    /// A horizontal bar showing `value / max`, quantised to whole pixels.
    ProgressBar {
        /// Bar style name.
        style: String,
        /// Current value.
        value: f32,
        /// Maximum value.
        max: f32,
    },
    /// A ring or gauge frame chosen from a sheet by `value / max`.
    Ring {
        /// Ring style name.
        style: String,
        /// Current value.
        value: f32,
        /// Maximum value.
        max: f32,
    },
    /// An image region.
    Icon {
        /// What to show.
        source: IconSource,
        /// Tint.
        tint: Color,
        /// Bob up by one pixel twice per second (off with reduced motion).
        bob: bool,
    },
    /// A clipping, scrollable container (list or grid through its `Arrange`).
    Scroll {
        /// Scroll offset in UI pixels (content moves by `-offset`).
        offset: IVec2,
        /// Pixels per mouse-wheel step.
        step: i32,
    },
}

/// One node of the retained tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    #[cfg(feature = "accessibility")]
    pub semantics: crate::accessibility::Semantics,
    /// What the node draws.
    pub widget: Widget,
    /// Mirror direct children around this container’s horizontal center for RTL locales.
    #[cfg(feature = "i18n")]
    pub mirror_for_locale: bool,
    /// How the node is sized and placed.
    pub layout: Layout,
    /// Hidden nodes (and their subtrees) take no space and are not drawn.
    pub visible: bool,
    /// Disabled nodes cannot be focused or activated.
    pub enabled: bool,
    /// Whether keyboard / gamepad focus and pointer activation reach this node.
    pub focusable: bool,
    /// Explicit navigation targets.
    pub nav: NavOverrides,
    /// Optional name for lookups and debugging.
    pub name: Option<String>,
    pub(crate) parent: Option<UiId>,
    pub(crate) children: Vec<UiId>,
    pub(crate) rect: IRect,
    pub(crate) clip: Option<IRect>,
    pub(crate) shown: bool,
}

impl Node {
    /// A node drawing `widget` with the default layout.
    pub fn new(widget: Widget) -> Self {
        let focusable = matches!(widget, Widget::Button { .. });
        Self {
            widget,
            #[cfg(feature = "i18n")]
            mirror_for_locale: false,
            #[cfg(feature = "accessibility")]
            semantics: Default::default(),
            layout: Layout::default(),
            visible: true,
            enabled: true,
            focusable,
            nav: NavOverrides::default(),
            name: None,
            parent: None,
            children: Vec::new(),
            rect: IRect::default(),
            clip: None,
            shown: false,
        }
    }

    /// An invisible grouping node.
    pub fn container() -> Self {
        Self::new(Widget::Container)
    }

    /// A panel in theme style `style`.
    pub fn panel(style: impl Into<String>) -> Self {
        Self::new(Widget::Panel {
            style: style.into(),
        })
    }

    /// A label with markup `text` in theme text style `style`.
    pub fn label(text: impl Into<String>, style: impl Into<String>) -> Self {
        Self::new(Widget::Label(Label {
            text: text.into(),
            #[cfg(feature = "i18n")]
            message: None,
            style: style.into(),
            color: None,
            align: TextAlign::Left,
            wrap: false,
            typewriter: None,
        }))
    }

    /// A wrapping label revealed by a typewriter.
    pub fn typewriter_label(
        text: impl Into<String>,
        style: impl Into<String>,
        config: TypewriterConfig,
    ) -> Self {
        let mut node = Self::label(text, style);
        if let Widget::Label(label) = &mut node.widget {
            label.wrap = true;
            let total = label.plain_chars().len();
            label.typewriter = Some(Typewriter::with_config(total, config));
        }
        node
    }

    /// A focusable button in theme style `style`.
    pub fn button(style: impl Into<String>) -> Self {
        Self::new(Widget::Button {
            style: style.into(),
        })
    }

    /// A progress bar.
    pub fn progress_bar(style: impl Into<String>, value: f32, max: f32) -> Self {
        Self::new(Widget::ProgressBar {
            style: style.into(),
            value,
            max,
        })
    }

    /// A ring gauge.
    pub fn ring(style: impl Into<String>, value: f32, max: f32) -> Self {
        Self::new(Widget::Ring {
            style: style.into(),
            value,
            max,
        })
    }

    /// A theme icon (an empty name gives an empty slot).
    pub fn icon(name: impl Into<String>) -> Self {
        let name = name.into();
        Self::new(Widget::Icon {
            source: if name.is_empty() {
                IconSource::None
            } else {
                IconSource::Theme(name)
            },
            tint: Color::WHITE,
            bob: false,
        })
    }

    /// An icon from an image region.
    pub fn image(image: Handle<ImageAsset>, rect: Option<SpriteRect>) -> Self {
        Self::new(Widget::Icon {
            source: IconSource::Image { image, rect },
            tint: Color::WHITE,
            bob: false,
        })
    }

    /// A clipping scroll container arranging its children with `arrange`.
    pub fn scroll(arrange: Arrange) -> Self {
        let mut node = Self::new(Widget::Scroll {
            offset: IVec2::ZERO,
            step: 8,
        });
        node.layout.arrange = arrange;
        node
    }

    /// Builder: replaces the whole layout.
    #[must_use]
    pub fn with_layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    /// Builder: anchor.
    #[must_use]
    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.layout.anchor = anchor;
        self
    }

    /// Builder: offset.
    #[must_use]
    pub fn offset(mut self, x: i32, y: i32) -> Self {
        self.layout.offset = IVec2::new(x, y);
        self
    }

    /// Builder: both size rules.
    #[must_use]
    pub fn size(mut self, width: Dim, height: Dim) -> Self {
        self.layout.width = width;
        self.layout.height = height;
        self
    }

    /// Builder: fixed size in UI pixels.
    #[must_use]
    pub fn size_px(self, width: u32, height: u32) -> Self {
        self.size(Dim::Px(width), Dim::Px(height))
    }

    /// Builder: margin.
    #[must_use]
    pub fn margin(mut self, margin: Insets) -> Self {
        self.layout.margin = margin;
        self
    }

    /// Builder: padding.
    #[must_use]
    pub fn padding(mut self, padding: Insets) -> Self {
        self.layout.padding = padding;
        self
    }

    /// Treat direct child placement as logical start/end placement. Reading order in the
    /// accessibility tree stays the same when the selected locale mirrors their coordinates.
    #[cfg(feature = "i18n")]
    #[must_use]
    pub fn mirror_children_with_locale(mut self) -> Self {
        self.mirror_for_locale = true;
        self
    }

    /// Builder: child arrangement.
    #[must_use]
    pub fn arrange(mut self, arrange: Arrange) -> Self {
        self.layout.arrange = arrange;
        self
    }

    /// Builder: focusability.
    #[must_use]
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    /// Builder: name.
    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Builder: label alignment (labels only).
    #[must_use]
    pub fn align(mut self, align: TextAlign) -> Self {
        if let Widget::Label(label) = &mut self.widget {
            label.align = align;
        }
        self
    }

    /// Builder: label wrapping (labels only).
    #[must_use]
    pub fn wrap(mut self, wrap: bool) -> Self {
        if let Widget::Label(label) = &mut self.widget {
            label.wrap = wrap;
        }
        self
    }

    /// Builder: icon bobbing (icons only).
    #[must_use]
    pub fn bob(mut self, bob: bool) -> Self {
        if let Widget::Icon { bob: b, .. } = &mut self.widget {
            *b = bob;
        }
        self
    }

    /// Builder: visibility.
    #[must_use]
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Absolute rectangle from the last layout (UI pixels).
    pub fn rect(&self) -> IRect {
        self.rect
    }

    /// Whether the node was laid out and drawn in the last update (it and every ancestor are
    /// visible).
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// Parent node.
    pub fn parent(&self) -> Option<UiId> {
        self.parent
    }

    /// Child nodes in order.
    pub fn children(&self) -> &[UiId] {
        &self.children
    }
}
