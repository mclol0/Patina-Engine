#![forbid(unsafe_code)]
//! Retained, pixel-crisp game UI (ADR-0004) drawn into `engine_render`'s separate,
//! integer-scaled UI layer.
//!
//! - **Widgets** ([`Widget`]): panels (solid and / or 9-slice whose edges stretch or tile),
//!   labels (BMFont / grid fonts, colour markup, wrapping, typewriter), buttons (normal /
//!   hover / focused / pressed / disabled), progress bars quantised to whole UI pixels (and
//!   segmented), ring gauges, icons, scrollable lists and grids, and a modal stack.
//! - **Layout** ([`Layout`]): anchors, offsets, margins, padding, `Px` / `Auto` / `Fill`
//!   sizes, overlay / row / column / grid arrangement, all in whole UI pixels, inside the
//!   canvas safe area.
//! - **Input**: keyboard and gamepad focus navigation through `ActionMap` actions (spatial,
//!   with explicit overrides and optional wrap), a visible focus outline, mouse hover and
//!   click, touch with minimum hit targets of
//!   `max(design size, ceil(css_px × devicePixelRatio / ui_scale))` ([`touch_target_size`]),
//!   wheel and drag scrolling.
//! - **Theme** ([`UiTheme`]): JSON with images, colours, fonts, text styles, 9-slices, panels,
//!   buttons, bars, rings, icons, focus style, spacing, touch size, pointer sprite and layout
//!   breakpoints; styles can `extends` each other.
//! - **HUD blocks** ([`DialogueBox`], [`StatusBadge`], [`CommandDock`]).
//!
//! Add [`UiPlugin`] (after `RenderPlugin`, `InputPlugin` and `TextPlugin`), insert a
//! [`UiTheme`], build nodes in the [`UiTree`] resource and read `Events<UiEvent>`.

#[cfg(feature = "accessibility")]
pub mod accessibility;
mod bars;
mod geometry;
mod hud;
mod input;
#[cfg(feature = "modern-text")]
pub mod modern;
mod nine_slice;
mod node;
mod plugin;
mod theme;
mod tree;

pub use bars::{bar_fill_pixels, gauge_frame, segment_spans, segmented_fill};
pub use geometry::{IRect, Insets};
pub use hud::{
    CommandDock, CommandDockConfig, CommandSpec, DialogueAdvance, DialogueBox, DialogueBoxConfig,
    Placement, StatusBadge, StatusBadgeConfig,
};
pub use input::{
    NavDirection, PointerInput, PointerKind, UiInput, spatial_neighbor, touch_hit_rect,
    touch_target_size, wrap_neighbor,
};
pub use nine_slice::{SliceMode, SliceQuad, nine_slice, tile_runs};
pub use node::{Anchor, Arrange, Dim, IconSource, Label, Layout, NavOverrides, Node, UiId, Widget};
pub use plugin::{UiActions, UiInputTracker, UiPlugin, canvas_for_window, extract_ui, ui_update};
pub use theme::{
    BarStyle, Breakpoint, ButtonStyle, CursorStyle, FillThreshold, FocusStyle, IconStyle,
    NineSliceStyle, PanelStyle, RingStyle, TextStyle, ThemeError, TouchStyle, UiTheme,
};
pub use tree::{UiCanvas, UiContext, UiEvent, UiSettings, UiTree};

#[cfg(test)]
mod tests;
