# Patina Studio: visual design

Visual references, tokens and icons for **Patina Studio**, the Patina engine's desktop editor. Codex owns the flows ([studio-workspace.md](../design/studio-workspace.md), [studio-map-editor.md](../design/studio-map-editor.md), [studio-script-editor.md](../design/studio-script-editor.md)). The structure follows the UX lead's Simple Map baseline: a large viewport, a contextual panel on the left with **Tiles | Place | Inspector**, a labelled tool and layer, and **Problems** kept apart from a distinct **Play**. This folder adds the finished look: the tokens, type, icons and states, in light and dark and at compact size, populated with the Keepkin game art.

All the PNGs here are **design mockups** rendered from HTML. They are not screenshots of the running app.

![Contact sheet](preview.png)

## Contents

| Path | What |
|---|---|
| [design-system.md](design-system.md) | colour tokens with contrast ratios, type, spacing, radii, elevation, density, every component state, viewport overlays, icon rules |
| [tokens.json](tokens.json) | the same tokens for tools (generated) |
| [icons/](icons) | 69 original SVG icons, 24 px grid, 1.75 px stroke, `currentColor`; sheet: [icons-sheet.png](icons-sheet.png) |
| `mockups/src/*.html` | mockup sources (templates) |
| `mockups/*.html` | built, standalone pages: CSS and icons inlined, nothing loaded from the network |
| `mockups/assets/` | game art used by the mocks, copied at native resolution from `MonsterGame/assets/art-tests` |
| `tools/tokens.py` | token source of truth; writes `tokens.json` and `mockups/tokens.css` and prints the contrast table |
| `tools/build.py` | builds the pages, renders the PNGs with headless Edge or Chrome, and (with `prepare`) refreshes the art |

## Screens

| PNG | Size | Shows |
|---|---|---|
| [map-workspace-dark.png](map-workspace-dark.png) | 1920 × 1080 | Simple mode, **Tiles** tab, Brush active. Tile palette with real terrain and the 16 Dirt path tiles, footprint, layers (Ground editing, Collision hidden), the layer dropdown in the toolbar, the map at 2× nearest-neighbour with a grid, a brush footprint and cursor label on the hovered cell, Rowan the guide selected (outline and name only, because Brush is active), Problems (2 warnings), and copper Play |
| [map-workspace-light.png](map-workspace-light.png) | 1920 × 1080 | the same in the light theme |
| [map-workspace-inspector-dark.png](map-workspace-inspector-dark.png) | 1920 × 1080 | **Inspector** tab with the Select tool: name, sprite picker with thumbnail, walk-speed slider with the prefab default mark, the modified dot and Reset, **keyboard focus ring and its tooltip**, facing dropdown, checkbox, dialogue text with a counter, attached behaviour and Add behavior. In the viewport: handles, the move gizmo and the foot-pivot label |
| [map-workspace-inspector-light.png](map-workspace-inspector-light.png) | 1920 × 1080 | the same in the light theme |
| [map-workspace-compact-dark.png](map-workspace-compact-dark.png) | 1024 × 640 | compact layout: one side panel, Simple/Advanced moved to the View menu, secondary actions in **More**, shortcut hints hidden, active tool and **Ground** still labelled, and the **map focused from the keyboard** (inset focus ring, cell cursor and keyboard hints) |
| [map-workspace-dark@2x.png](map-workspace-dark@2x.png) | 3840 × 2160 | the map workspace captured at 200% display scaling: the UI scales, and the art stays integer-scaled and crisp (4× physical) |
| [script-editor-dark.png](script-editor-dark.png) | 1920 × 1080 | `guide.pscript` in **Text** view while a preview runs an older revision: **Stop** with the badge **Preview: rev 12 · edited since**, the **Cards / Text** toggle, ← Map, Outline tab, highlighted Patina Script (`param gift: Asset<Item>`), change and error markers in the gutter, completion for `inventory.`, a plain-English diagnostic with a one-click fix and **Learn more (F1)**, and the offline **F1 help** for `say`, which shows line 9 as the full call `do patina.show_dialogue(text: greeting, to: player)`, plus **Run example**, Copy to project and a game-art preview |
| [script-editor-light.png](script-editor-light.png) | 1920 × 1080 | the same in the light theme |
| [script-editor-broken-play-dark.png](script-editor-broken-play-dark.png) | 1920 × 1080 | Play pressed on a draft with an error: no preview starts, the banner says **Fix 1 problem to play**, the Problems tab opens with that error selected, and keyboard focus jumps to the squiggled line (inset focus ring on the editor, the span highlighted) with the error card open and **Enter** applying the fix |
| [start-screen-dark.png](start-screen-dark.png) | 1920 × 1080 | Open sample (keyboard focus), New from template with game-art thumbnails, Recent projects with a recovery copy and a moved folder (Locate / Remove), Learn in five minutes, What's new |
| [explorer-map-dark.png](explorer-map-dark.png) | 1920 × 1080 | **Files** ([studio-project-files.md](../design/studio-project-files.md)): the labelled activity rail (Map, Files, Search) and the project tree (Maps, Scripts, Sprites, Sounds, Prefabs, Libraries) with type icons, unsaved dots, problem badges, a **Missing** label, filter and quick filters. Libraries split *in this project, editable* from *installed, read-only* (version pill with a lock). Document tabs with unsaved markers. `nana_wren.sprite` is being dragged onto a map cell, with the keyboard alternative (**Place on map…**, Ctrl+Enter, arrows, Enter) shown beside it |
| [explorer-script-dark.png](explorer-script-dark.png) | 1920 × 1080 | the first implementation proof: the map and Rowan's `guide.pscript` side by side, the greeting being edited in Text and previewed on the map as a draft, the preview badge (rev 12, edited since), and a hover preview of a sound with its waveform and loop range |
| [explorer-sprite-dark.png](explorer-sprite-dark.png) | 1920 × 1080 | the sprite/animation tab: frame strip, timeline with per-frame durations, onion skin, editable duration (keyboard focus) and foot pivot, Open original; and a reference-safe rename: **Rename updates 3 references** |
| [explorer-compact-dark.png](explorer-compact-dark.png) | 1024 × 640 | compact: only the Files panel beside the map, folders collapsed, and the context menu (Open, Place on map…, New, Rename F2, Duplicate, Move to Trash (undoable), Reveal in folder, Copy relative path) |
| [preview.png](preview.png) | 1920 × 1080 | contact sheet of all of the above plus the icon set and the token swatches |

## Re-render

Requirements: Python 3 with Pillow, and Microsoft Edge or Google Chrome (headless).

```sh
python docs/studio-design/tools/build.py                 # tokens, pages and every PNG
python docs/studio-design/tools/build.py html            # pages only
python docs/studio-design/tools/build.py render script-editor-dark.png   # one PNG (or a template name)
python docs/studio-design/tools/build.py prepare         # refresh mockups/assets from the game art first
python docs/studio-design/tools/tokens.py                # tokens + contrast table only
```

`render` runs, for each page,
`msedge --headless=new --disable-gpu --hide-scrollbars --window-size=W,H --force-device-scale-factor=S --screenshot=out.png file:///…/mockups/<page>.html`
with a throwaway profile, then re-saves the PNG optimised. `prepare` reads `../MonsterGame/assets/art-tests` next to the engine checkout (override it with `PATINA_ART`). It uses `2026-11-30-b2w2/stills/overworld_S_4k.png`, reduced to its native 640 × 360. The later `2026-11-30-flavour` still bakes in game UI (a dialogue card and a location badge) and 4K effects, so it is not used as an editor viewport; the platform mockups use it as a game screenshot instead. It extends that frame with meadow above and below using the same tiles and layout, adds the guide (Rowan) on the cottage path, copies the 32 px Wang tiles (the path set's grass is shifted onto the tall-grass green, as the game compositor does), the sprites and the start-screen thumbnails. Every page shows art at whole-number scales with `image-rendering: pixelated`.

Template shorthands, expanded by `build.py`: `{i:brush}` or `{i:brush 18}` inlines an icon, `{logo 24}` the Patina mark, `<!--INCLUDE titlebar-->` a partial from `mockups/src/partials/`, and `<!--IF inspector-->…<!--ELSE-->…<!--ENDIF-->` a page variant (variants are listed in `PAGES`; blocks nest, `a|b` matches either variant and `default` matches the page without one).

The mocks use Segoe UI and Cascadia Code because they are installed on Windows. The shipped fonts are **Inter** and **JetBrains Mono** (both under the SIL Open Font License). Their metrics are close but not identical, so expect about ±3% difference in text widths.

## Implementing it in egui (0.37) and egui_dock

### Token to egui mapping

| Token | egui field | Notes |
|---|---|---|
| `bg.panel` | `Visuals::panel_fill` | side panels, document header, toolbars |
| `bg.overlay` | `Visuals::window_fill` | windows, menus, popups |
| `bg.sunken` | `Visuals::extreme_bg_color`, `text_edit_bg_color`, `code_bg_color` | inputs, code, scroll tracks |
| `bg.raised` | `Visuals::faint_bg_color`, `widgets.inactive.bg_fill` / `weak_bg_fill`, `widgets.open.bg_fill` | buttons and cards |
| `bg.hover` | `widgets.hovered.bg_fill` / `weak_bg_fill` | |
| `bg.pressed` | `widgets.active.bg_fill` / `weak_bg_fill` | |
| `border.subtle` | `widgets.noninteractive.bg_stroke` | separators |
| `border.default` | `widgets.inactive.bg_stroke`, `Visuals::window_stroke` | |
| `border.control` | `widgets.hovered.bg_stroke`, `widgets.open.bg_stroke` | add it to custom inputs' frames as well |
| `text.primary` | `widgets.inactive/hovered/active.fg_stroke`, `selection.stroke` | |
| `text.secondary` | `widgets.noninteractive.fg_stroke` | labels |
| `text.tertiary` | `Visuals::weak_text_color` | `RichText::weak()` |
| `accent.text` | `Visuals::hyperlink_color`, `text_cursor.stroke` | |
| `selection.text` | `Visuals::selection.bg_fill` | text selection and selectable labels |
| `focus` | `widgets.active.bg_stroke` (2 px) | egui uses `active` for pressed *and* focused widgets |
| `warning`, `error` | `Visuals::warn_fg_color`, `error_fg_color` | |
| `radius.lg` / `md` / `sm` | `window_corner_radius`, `menu_corner_radius`, `widgets.*.corner_radius` | |
| e2 / e3 shadows | `popup_shadow`, `window_shadow` | |
| type scale | `Style::text_styles` (Heading 20, Body 15, Button 14, Small 13, Monospace 14) | |
| spacing | `Style::spacing` (`item_spacing` 8, `button_padding` 12 × 6, `window_margin` 16, `indent` 16, `interact_size` 32) | |
| `accent`, `copper`, `success`, `info`, status `*.subtle`, syntax | no Visuals field | use `PatinaPalette` directly in custom widgets (Play button, chips, the code editor's `LayoutJob`) |

### `patina_theme()`

Ready to paste. It compiles with `egui = "0.37"` and is clippy-clean (checked in a scratch crate outside this repo). It is **not** added to any crate. `crates/engine_editor/src/theme.rs` currently has its own palette (`#2EC4A6` teal and an emerald Play); swapping these values in is Antigravity's call.

```rust
//! Patina Studio theme for egui 0.37. Values mirror docs/studio-design/tokens.json.
//! Paste into the editor crate (for example `theme.rs`) and call `apply_patina(ctx, PatinaTheme::Dark)`.

use egui::{
    style::HandleShape, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, Style, TextStyle,
    Visuals, vec2,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatinaTheme {
    Dark,
    Light,
}

/// One theme's colour tokens (names follow design-system.md).
#[derive(Clone, Copy, Debug)]
pub struct PatinaPalette {
    pub bg_app: Color32,
    pub bg_canvas: Color32,
    pub bg_panel: Color32,
    pub bg_raised: Color32,
    pub bg_sunken: Color32,
    pub bg_overlay: Color32,
    pub bg_hover: Color32,
    pub bg_pressed: Color32,
    pub bg_selected: Color32,
    pub border_subtle: Color32,
    pub border_default: Color32,
    pub border_control: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_tertiary: Color32,
    pub text_disabled: Color32,
    pub text_on_accent: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub copper: Color32,
    pub copper_text: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub info: Color32,
    pub focus: Color32,
    pub selection: Color32,
    pub shadow: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const PATINA_DARK: PatinaPalette = PatinaPalette {
    bg_app: rgb(0x131617),
    bg_canvas: rgb(0x0E1011),
    bg_panel: rgb(0x1A1E20),
    bg_raised: rgb(0x22272A),
    bg_sunken: rgb(0x121517),
    bg_overlay: rgb(0x2A3033),
    bg_hover: rgb(0x2B3236),
    bg_pressed: rgb(0x343C40),
    bg_selected: rgb(0x183D37),
    border_subtle: rgb(0x252B2E),
    border_default: rgb(0x343B3F),
    border_control: rgb(0x65727A),
    text_primary: rgb(0xECEFEF),
    text_secondary: rgb(0xB4BDC0),
    text_tertiary: rgb(0x919CA0),
    text_disabled: rgb(0x5C666A),
    text_on_accent: rgb(0x08201B),
    accent: rgb(0x3DBEA3),
    accent_text: rgb(0x62D5BC),
    copper: rgb(0xDA8A52),
    copper_text: rgb(0xEBA477),
    success: rgb(0x5CC777),
    warning: rgb(0xEDB548),
    error: rgb(0xF2705F),
    info: rgb(0x68B2F2),
    focus: rgb(0x9BEBD8),
    selection: rgb(0x235A50),
    shadow: Color32::from_black_alpha(115),
};

pub const PATINA_LIGHT: PatinaPalette = PatinaPalette {
    bg_app: rgb(0xE4E8E8),
    bg_canvas: rgb(0xCDD4D5),
    bg_panel: rgb(0xF6F7F7),
    bg_raised: rgb(0xFFFFFF),
    bg_sunken: rgb(0xFFFFFF),
    bg_overlay: rgb(0xFFFFFF),
    bg_hover: rgb(0xE9EDED),
    bg_pressed: rgb(0xDCE2E3),
    bg_selected: rgb(0xD3EEE7),
    border_subtle: rgb(0xE3E7E8),
    border_default: rgb(0xD0D6D8),
    border_control: rgb(0x7E8A91),
    text_primary: rgb(0x192022),
    text_secondary: rgb(0x465258),
    text_tertiary: rgb(0x5B686E),
    text_disabled: rgb(0x9EA8AC),
    text_on_accent: rgb(0xFFFFFF),
    accent: rgb(0x157C6A),
    accent_text: rgb(0x11705F),
    copper: rgb(0xB0561F),
    copper_text: rgb(0x9E4C1A),
    success: rgb(0x26803E),
    warning: rgb(0x9A6200),
    error: rgb(0xC2362B),
    info: rgb(0x2466B5),
    focus: rgb(0x0B6E5E),
    selection: rgb(0xBFE6DC),
    shadow: Color32::from_black_alpha(46),
};

impl PatinaTheme {
    pub fn palette(self) -> &'static PatinaPalette {
        match self {
            PatinaTheme::Dark => &PATINA_DARK,
            PatinaTheme::Light => &PATINA_LIGHT,
        }
    }
}

/// Builds the egui `Visuals` for Patina Studio's dark or light theme.
pub fn patina_theme(theme: PatinaTheme) -> Visuals {
    let p = theme.palette();
    let mut v = match theme {
        PatinaTheme::Dark => Visuals::dark(),
        PatinaTheme::Light => Visuals::light(),
    };
    let r_sm = CornerRadius::same(5); // radius.sm: inputs, rows
    let r_md = CornerRadius::same(7); // radius.md: buttons, tool buttons
    let r_lg = CornerRadius::same(10); // radius.lg: windows, popovers, cards

    // Surfaces
    v.panel_fill = p.bg_panel;
    v.window_fill = p.bg_overlay;
    v.extreme_bg_color = p.bg_sunken;
    v.text_edit_bg_color = Some(p.bg_sunken);
    v.code_bg_color = p.bg_sunken;
    v.faint_bg_color = p.bg_raised;
    v.window_stroke = Stroke::new(1.0, p.border_default);
    v.window_corner_radius = r_lg;
    v.menu_corner_radius = r_md;
    v.window_shadow = Shadow { offset: [0, 12], blur: 32, spread: 0, color: p.shadow };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: p.shadow };

    // Text
    v.override_text_color = None;
    v.weak_text_color = Some(p.text_tertiary);
    v.hyperlink_color = p.accent_text;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.error;
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0, p.text_primary);
    v.text_cursor.stroke = Stroke::new(2.0, p.accent_text);

    // Widgets. egui uses `active` for both pressed and keyboard-focused widgets,
    // so `active.bg_stroke` carries the 2 px focus colour.
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.bg_panel;
    w.noninteractive.weak_bg_fill = p.bg_panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle); // separators
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text_secondary); // labels
    w.noninteractive.corner_radius = r_sm;

    w.inactive.bg_fill = p.bg_raised;
    w.inactive.weak_bg_fill = p.bg_raised;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border_default);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.inactive.corner_radius = r_md;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = p.bg_hover;
    w.hovered.weak_bg_fill = p.bg_hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border_control);
    w.hovered.fg_stroke = Stroke::new(1.5, p.text_primary);
    w.hovered.corner_radius = r_md;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.bg_pressed;
    w.active.weak_bg_fill = p.bg_pressed;
    w.active.bg_stroke = Stroke::new(2.0, p.focus);
    w.active.fg_stroke = Stroke::new(1.5, p.text_primary);
    w.active.corner_radius = r_md;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.bg_raised;
    w.open.weak_bg_fill = p.bg_raised;
    w.open.bg_stroke = Stroke::new(1.0, p.border_control);
    w.open.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.open.corner_radius = r_md;

    // Behaviour
    v.button_frame = true;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = true;
    v.striped = false;
    v.slider_trailing_fill = true;
    v.handle_shape = HandleShape::Circle;
    v.disabled_alpha = 0.5;
    v
}

/// Full style: visuals plus Patina type scale and 4/8 px spacing.
pub fn patina_style(theme: PatinaTheme) -> Style {
    let mut s = Style { visuals: patina_theme(theme), ..Style::default() };
    s.text_styles = [
        (TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)), // title
        (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),    // body
        (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),  // label
        (TextStyle::Small, FontId::new(13.0, FontFamily::Proportional)),   // small
        (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),  // code
    ]
    .into();
    let sp = &mut s.spacing;
    sp.item_spacing = vec2(8.0, 8.0);
    sp.button_padding = vec2(12.0, 6.0);
    sp.window_margin = Margin::same(16);
    sp.menu_margin = Margin::same(4);
    sp.indent = 16.0;
    sp.interact_size = vec2(32.0, 32.0); // control.sm (28) + hit slop; rows are 32-36
    sp.slider_width = 180.0;
    sp.slider_rail_height = 4.0;
    sp.combo_height = 280.0;
    sp.icon_width = 18.0;
    sp.icon_width_inner = 10.0;
    sp.icon_spacing = 8.0;
    sp.tooltip_width = 320.0;
    sp.menu_spacing = 4.0;
    s.interaction.tooltip_delay = 0.4;
    s
}

/// Registers both Patina styles and switches to `theme`. egui keeps one style per theme,
/// so a later light/dark switch (or following the OS) needs only `ctx.set_theme`.
pub fn apply_patina(ctx: &egui::Context, theme: PatinaTheme) {
    ctx.set_style_of(egui::Theme::Dark, patina_style(PatinaTheme::Dark));
    ctx.set_style_of(egui::Theme::Light, patina_style(PatinaTheme::Light));
    ctx.set_theme(match theme {
        PatinaTheme::Dark => egui::Theme::Dark,
        PatinaTheme::Light => egui::Theme::Light,
    });
}

/// Draws the offset focus ring (2 px focus colour, 2 px gap) around a custom widget.
pub fn paint_focus_ring(ui: &egui::Ui, response: &egui::Response, theme: PatinaTheme) {
    if response.has_focus() {
        let rect = response.rect.expand(3.0);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(9),
            Stroke::new(2.0, theme.palette().focus),
            egui::StrokeKind::Outside,
        );
    }
}
```

### Notes for the implementation

- **Fonts.** Bundle `Inter-Regular/Medium/SemiBold.ttf` and `JetBrainsMono-Regular/Medium.ttf`, insert them into `FontDefinitions::font_data`, and put Inter first in `FontFamily::Proportional` and JetBrains Mono first in `FontFamily::Monospace` (keep egui's default fonts after them as fallbacks for symbols). egui has no per-text weight, so register the Medium and SemiBold files as named families (`FontFamily::Name("ui-semibold".into())`) for titles, tabs and buttons.
- **Text size setting.** Apply the user's size through `ctx.set_zoom_factor()` for the whole UI or by scaling `text_styles`. Keep the viewport's game zoom separate.
- **Pixel art.** Upload sprites and the viewport render target with `TextureOptions::NEAREST`. Choose the zoom in *physical* pixels: `scale = max(1, floor(available_px / native_px))`, where `available_px = rect.width() * ctx.pixels_per_point()`. Then size the image as `native * scale / pixels_per_point` points, so the art stays on whole pixels at 125%, 150% and 200% display scaling.
- **Overlays.** Draw them with the viewport's `Painter` after the image. Selection: `rect_stroke` 4 px `rgba(8,18,14,.8)`, then 2 px white on top. Gizmo arrows: a 6 px dark under-stroke, then a 3 px colour stroke, plus a lettered tip. Show handles and the gizmo only while Select or Move is active.
- **Focus.** egui already paints focused widgets with `widgets.active`; the theme gives that a 2 px `focus` stroke. For custom widgets (tile cards, layer rows, the viewport) call `paint_focus_ring()`, or draw an inset ring for rows and the viewport. Request focus programmatically for the start screen's **Open sample** and when Problems or Help closes (spec: return focus to the invoking control).
- **Icons.** The SVGs use `currentColor`. For egui, either enable `egui_extras` with the `svg` feature and load each icon with its colour replaced by white, so `Image::tint()` can recolour it, or rasterise them at build time with `resvg` to 16/20/24 px at 1× and 2× (white on transparent) and tint at draw time. Do not ship black SVGs and tint them, because tinting multiplies and black stays black.
- **Layout.** Title bar: `TopBottomPanel::top` 40. Document header: `TopBottomPanel::top` 84. Status bar: `TopBottomPanel::bottom` 28. Side panel: `SidePanel::left`, default width 328, minimum 248, resizable. In the central area, a 56 px toolbar row, the viewport, then the 44 px hint bar. Below 1280 logical px wide, switch to the compact metrics in design-system.md §4, move Simple/Advanced into the View menu, and hide toolbar key caps.
- **egui_dock (Advanced mode).** Start from `egui_dock::Style::from_egui(&ctx.global_style())` and override it by role: tab bar background `bg.app`, the active tab `bg.panel` with `text.primary`, a 3 px `accent` underline on the focused leaf's active tab, inactive tabs `text.secondary` on `bg.app`, the hovered tab `bg.hover`, separators `border.default`, and the drop overlay `accent` at 20% with a 2 px `accent` stroke. Field names differ between egui_dock releases, so match these roles to the version you pin.
- **The Play button** is a custom widget: a `copper` fill, `text.on-copper` label, filled play icon and an `F5` key cap. While playing, the same slot becomes **Stop** with a copper outline, and the viewport gets a 2 px `copper` border (design-system.md §6).
- **Code editor colours** come from the `syntax.*` tokens, through a `LayoutJob` per line from the language service's token stream. Squiggles: a sine polyline under the span (amplitude 1.5, period 6) in the severity colour.

## Still rough or open

- The Inspector cannot appear beside the Tiles palette in the baseline layout (one contextual panel), so the NPC fields are a separate screen (`map-workspace-inspector-*`). Codex should confirm that this matches the intended flow.
- The help button is labelled **Run example**, following Codex's naming in studio-script-editor.md, rather than "Try it".
- The brush footprint shows the plain path tile. A real auto-tiled preview would also show the edge tiles changing in the neighbouring cells.
- Rowan's sprite comes from the 4K "A" style test and the rest of the scene from the B2W2 "S" set, so the outline and shading differ slightly. Replace it when a villager in the final style exists.
- The terrain thumbnails are crops of the composed scene, not generated from the tileset.
- No light versions of the compact and start screens, and no 1440 × 900 render yet. The pages are responsive enough to add them as extra `PAGES` rows.
- The icons have no hand-tuned 16 px variants; they are the 24 px drawings scaled down. `cards`, `ground` and `decor` would benefit from another pass.
