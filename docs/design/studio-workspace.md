# Patina Studio workspace

A first-time map maker should be able to open a playable map, paint a path, place a character and walk through the result. The viewport, active tool, current selection and Play control should be identifiable on sight. Use the same vocabulary and command behavior in the native and browser interfaces. This document defines interactions for implementation and review. The [E1 design](../../EDITOR_DESIGN.md) defines the first release scope.

## Open a project

**Open sample** opens a working scene with a player, a traversable path, a guide and something worth editing. Show a thumbnail of the actual scene and its title. **New from template** shows the templates with the content bundled in each. **Open project** accepts an existing project. A returning creator can reopen from **Recent projects** using its name and location. A moved project offers **Locate** or **Remove from recent**.

When storage is writable, editing a bundled sample creates a writable project copy and shows its location. A browser running with temporary storage identifies the session as temporary and offers a download when saving. If opening or copying fails, keep the previous document open and identify the file or permission involved.

## Edit the map

The project owner approved this Simple map layout as the visual reference on November 30, 2026. The contextual palette sits beside the viewport. The brush, active ground layer and Play command remain visible together. Existing Keepkin artwork provides scene context in this design mockup.

![Patina Studio Simple map workspace, dark theme, with Ground selected](references/simple-map.png)

The document header holds its name, an unsaved indicator, Play/Stop, and Problems with its count. In **Simple**, the always-available actions are **Tiles**, **Place**, **Inspector** and **Play**. Tiles, Place and Inspector select a workspace tool. Play starts a preview and becomes Stop. Standard menus list every action and its actual shortcut. **Advanced** reveals the asset tree, hierarchy, undo history and console. Switching modes preserves the camera, document, selection and active draft.

| When the creator… | Studio responds by… |
| --- | --- |
| Chooses Tiles and picks a brush | Showing a thumbnail, tool name and selected floor/layer together. The viewport shows a cursor-sized footprint. A completed drag is one undoable stroke. Escape cancels a pending stroke. |
| Chooses Place and selects a guide | Showing the guide’s real sprite and foot pivot. A click or keyboard placement creates and selects one instance. Inspector opens on request, and **Place another** retains the prefab. |
| Changes a property | Showing the field name, units or allowed values, and any inherited default. Enter commits a scalar edit, Escape restores its draft. Unsupported fields remain visible with an explanation. |
| Changes projection | Retaining the same selected map cell, floor and entity. Label the view **Top down** or **Diamond isometric**. A selection summary gives coordinates and floor. |
| Presses Play | Launching the unsaved scene in its isolated preview with a clear **Playing** state and a persistent Stop action. Return focus to the invoking editor control on Stop and restore the authoring camera and selection. |
| Opens Problems | Showing grouped errors and warnings with the affected file or entity. Enter focuses its location. After repair the list updates without moving the editor to another problem. |

The map tools and the camera operate independently. A creator using keys can reach the map, move a cell cursor, read its coordinates, select a prefab or tile, place it, undo and return to Inspector. Display bindings in the active tool help and command palette. Reserve Tab and Shift+Tab for moving focus. Scope writing shortcuts to the map only when the map has focus. Text inputs own editing keystrokes while typing. [Map authoring](studio-map-editor.md)

## Read and write behavior

**Add behavior → Talking character** attaches the starter behavior to the selected guide. The script workspace shows a document tab with **Cards** and **Text**, an accessible return to the map, and the same Play control. Selecting a diagnostic opens its source and card. The context help button and F1 show an offline reference beside the document. Closing Help or Problems returns focus to the invoking control. While a preview is running the interface identifies the revision it uses if a newer draft has errors. [Script editor](studio-script-editor.md) · [Patina Script](../../SCRIPTING_DESIGN.md)

## Make room for the work

Use logical pixels for layout. A wide desktop opens Simple with the viewport as the largest region and one contextual tool panel. Advanced can display two side panels and a bottom drawer. At compact widths show one active side panel or a dismissible drawer, and move secondary actions into named menus. Keep Play/Stop, the document title, the active tool and a reachable Problems action. Give both the map and code a **Focus view** command and restore the previous layout when it exits.

Use a readable UI face for menus and properties and a separate monospace face for code and coordinates. Default body text should read comfortably at about 15–16 logical pixels. Allow adjustable size. Use shape and text alongside color for focus, selection, error severity, read-only state and Play. Target 4.5:1 for body text and 3:1 for large text, control boundaries that convey state, and focus indicators against adjacent colors. Keep outlines identifiable on both the light and dark themes. An icon-only control needs an accessible name and discoverable description. The map artwork should remain visible at the configured game scale inside the independently scaled desktop UI.

Desktop and compact review cases are 1440×900 and 1024×640 logical pixels. Also inspect a 3840×2160 physical display or capture at 200% scaling. Check a long project name, a long translated property label, a lengthy error and the largest supported text size. Wrapping, scrolling or a labeled overflow menu must keep each action reachable. Avoid baking window dimensions or a single fixed HUD width into the layout.

## Preserve a creator’s work

Every operation that would replace a dirty document (Open sample, New, Open, Close) offers **Save**, **Discard** and **Cancel**. Save must succeed before replacement. A failed save keeps the old document and its undo history available for retry. Cancel returns to the same document, camera, selection and history. Recovery is a separate choice at next launch. Identify both the original and recovered revision with dates so the creator can inspect the recovery before adopting it.

Commands have one registry for id, label, shortcut, scope, enabled state and handler. Menus, toolbar and command palette should invoke the same command. A disabled control should explain what would enable it. Unavailable features can stay out of the beginner flow until implemented. When Play fails, keep the source open and focus a specific remedy in Problems. Long operations show progress, preserve input responsiveness and offer cancellation when supported.

## Review the running build

Codex owns the interaction design and reviews each flow with the running application. Claude supplies the populated Map, script editor and start-screen visual references, theme tokens and visual review. Antigravity implements the controls and supplies a launch command and sample. Capture the actual app window at a known build revision. Label design mockups separately when sharing them.

1. From a fresh launch, open the sample, paint five cells in one stroke, place a guide and rename it. Undo the rename, redo, save and reopen. Verify the same cells, guide and name. Record where the creator needed instructions beyond the UI.
2. Play the unsaved scene, walk to the guide, Stop and check selection and undo history. Start a second time and inspect the same state. In a browser capture, record the browser and active graphics backend.
3. Repeat placement and repair a diagnostic with only the keyboard at compact size. Verify visible focus, predictable return from Help/Problems, and accessible control names. At high DPI inspect actual text and map pixels, along with any clipping.
4. Open another project from an unsaved map. Cancel once, simulate a save failure once, and complete one successful save. Check document identity, contents and history at every branch.
5. For the scripting milestone, edit the guide’s greeting in Cards, compare Text, introduce a typo and use the diagnostic to fix it. Run the greeting, open F1 help offline, and return to the same source location.

Assess only features included in the running build. Attach screenshots for visual findings and traces or short reproduction steps for behavior. Record build, platform, logical window size, display scale and whether the evidence comes from a person, automated UI input or a code inspection. Verify a fix using its original reproduction case before closing it.
