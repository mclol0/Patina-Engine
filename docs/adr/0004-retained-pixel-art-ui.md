# ADR-0004: Retained Pixel-Art UI System

- **Status:** Accepted
- **Date:** 2026-11-30

## Context

A classic handheld-style pixel-art RPG needs crisp 9-slice dialogue boxes, battle HUDs, HP/XP bars, scrollable party/inventory lists, and menus that work seamlessly across **keyboard, gamepad, mouse, and mobile touch**, scaling strictly by whole numbers and reskinnable via data files without recompiling code.

Evaluating alternatives:
1. **`egui` for game UI:** Great for developer tools, but uses anti-aliased vector meshes and immediate-mode styling that clash visually with crisp integer-scaled pixel art. (`egui` is kept strictly inside `engine_debug` behind `--features debug`.)
2. **HTML/DOM overlay on web:** Breaks desktop parity (would require a WebView or second UI implementation on Windows/Steam Deck) and can drift from canvas fullscreen/scaling.
3. **Custom retained pixel-art UI (`engine_ui`):** Built directly over `engine_text` (BMFont + fixed-grid bitmap fonts) and `engine_render`'s dedicated integer-scaled `UiTarget`.

## Decision

We build `engine_ui` as a retained widget tree rendered into its own integer-scaled pixel buffer (`UiTarget`):
- **Core Widgets:** `Panel` (9-slice PNG or solid/bordered rect), `Label` (BMFont/grid text with colour spans, alignment, wrapping, and `Typewriter` reveal), `Button` (9-slice/image states: normal, hovered, focused, pressed, disabled), `ProgressBar` (animated fill + background/frame), `Icon` (atlas region), `ScrollList` & `Grid` (clipped viewport + scroll offset), and `ModalStack` (pushes focus-trapping layers for dialogue/confirmations/submenus).
- **Layout & Safe Areas:** Anchor + margin/padding + vertical/horizontal box & grid containers resolved on integer pixel boundaries, honouring configurable mobile notch/rounded-corner `SafeAreaInsets`.
- **Unified Multi-Modal Navigation:**
  - Explicit or spatial 2D focus navigation (`Up`, `Down`, `Left`, `Right`, `Confirm`, `Cancel` via `ActionMap`) for keyboard and gamepad.
  - Mouse hover highlights and click activation.
  - Touch hit-testing automatically expands small pixel buttons up to a configurable minimum physical/logical hit-target size (default `44` CSS/physical px equivalent) without enlarging their visual pixel art, plus drag-to-scroll on lists.
- **Data-Driven Reskinning:** `UiTheme` loads from JSON (`panel_9slice`, margins, font handles, palette colours for text/focus/bars, cursor offset) so the game reskins any UI without engine code changes.

## Consequences

- **Positive:** Identical pixel-crisp look and behaviour on Windows, Steam Deck (`1280×800`), desktop browsers, and phone browsers; tiny code footprint; complete keyboard/gamepad/mouse/touch parity.
- **Negative / Trade-off:** Does not attempt rich CSS flexbox/rich-text browser layout, keeping scope focused on handheld/console-style game UIs.
