//! Desktop `egui 0.37` interface for **Patina Studio** (`EDITOR_DESIGN.md` & `docs/design/studio-workspace.md`):
//! - Simple Mode (`Tiles | Place | Inspector | ▶ Play`), Advanced Docked Mode, and `F11` Focus Map View
//! - Responsive compact layout (`1024×640` safe) and `15 px` readable body typography
//! - Auto-generated `ComponentRegistry` + `FieldSpec` Inspector with tooltips, override badges & Reset
//! - Dirty-scene data-loss protection (`Save / Discard / Cancel`), `Ctrl+P` Command Palette, and `F1` Controls
//! - Interactive `wgpu` Render-to-Texture Viewport (`Top down` & `Diamond isometric`, keyboard cell cursor, drag-drop prefabs, and live `WASD` Play-In-Editor).

use egui::{
    Align, Color32, Frame, Id, Key, Layout, Margin, MenuBar, Panel, Pos2, Rect, RichText, Sense,
    Stroke, Ui,
};
use engine_scene::{FieldKind, FieldSpec, ProblemSeverity, SceneEntityId};
use glam::{IVec2, Vec2};
use serde_json::{Value, json};

use crate::sample::STUDIO_TILE_PALETTE;
use crate::state::{
    BottomTab, CommandAction, GridProjection, LogLevel, PendingDestructiveAction, STUDIO_COMMANDS,
    SimpleTab, StudioModal, StudioState, StudioTheme, StudioTool, UiMode, ZOOM_SCALES, extract_xy,
};
use crate::theme::{
    ALERT_CORAL, PATINA_BRONZE, PATINA_TEAL, PLAY_EMERALD, WARN_AMBER, apply_studio_theme,
};

/// Transient per-gesture interaction tracking for `egui` pointer drags and viewport layout.
#[derive(Default)]
pub struct StudioUiInteraction {
    /// Active stroke/drag group ID while primary mouse button is held in Viewport or Inspector sliders.
    pub active_pointer_group: Option<u64>,
    /// Last tile painted during the current brush/eraser drag to avoid redundant commands per frame.
    pub last_painted_tile: Option<(i32, i32)>,
    /// Entity currently being dragged in Viewport (`Move` tool).
    pub dragging_entity: Option<SceneEntityId>,
    /// Prefab ID currently being dragged from the Prefab Browser into the Viewport.
    pub dragging_prefab: Option<String>,
    /// World coordinate under the mouse cursor inside the Viewport (used for GPU hover ghost).
    pub hovered_world_pos: Option<Vec2>,
    /// Pixel size `(width, height)` of the central Viewport image widget on the latest frame.
    pub viewport_pixel_size: [u32; 2],
    /// Category filter in the Prefab Browser (`"All"`, `"Characters"`, etc.).
    pub prefab_category_filter: String,
    /// Last applied theme so we only re-style `egui::Context` when changed.
    applied_theme: Option<StudioTheme>,
}

impl StudioUiInteraction {
    /// Creates fresh UI interaction state.
    pub fn new() -> Self {
        Self {
            viewport_pixel_size: [960, 560],
            prefab_category_filter: "All".to_owned(),
            ..Self::default()
        }
    }
}

/// Draws the entire Patina Studio desktop frame inside `root_ui` (`egui 0.37` root `Ui`).
pub fn draw_studio_ui(
    root_ui: &mut Ui,
    studio: &mut StudioState,
    ui_state: &mut StudioUiInteraction,
    viewport_tex_id: egui::TextureId,
    dt_secs: f32,
) {
    let ctx = root_ui.ctx().clone();
    if ui_state.applied_theme != Some(studio.theme) {
        apply_studio_theme(&ctx, studio.theme);
        ui_state.applied_theme = Some(studio.theme);
    }

    handle_global_shortcuts(&ctx, studio);

    // Step Play-In-Editor live world when active!
    if studio.pie.is_some() {
        let move_vec = gather_play_movement_input(&ctx);
        studio.step_play(dt_secs, move_vec);
        ctx.request_repaint();
    } else {
        studio.tick_autosave(dt_secs);
    }

    let window_logical_width = root_ui.available_width();
    let compact_width = window_logical_width < 1120.0;

    draw_top_bar(root_ui, studio, compact_width);
    draw_status_footer(root_ui, studio, ui_state);

    if !studio.focus_map_view {
        if compact_width || studio.ui_mode == UiMode::Simple {
            draw_simple_mode_panels(root_ui, studio, ui_state);
        } else {
            draw_advanced_mode_panels(root_ui, studio, ui_state);
        }
    }

    draw_central_viewport(root_ui, &ctx, studio, ui_state, viewport_tex_id);
    draw_command_palette(&ctx, studio);
    draw_active_modal(&ctx, studio);

    if ctx.input(|i| !i.pointer.any_down()) {
        ui_state.active_pointer_group = None;
        ui_state.last_painted_tile = None;
        ui_state.dragging_entity = None;
        if ui_state.dragging_prefab.is_some()
            && let (Some(pid), Some(world_pos)) =
                (ui_state.dragging_prefab.take(), ui_state.hovered_world_pos)
        {
            let _ = studio.place_prefab_at(&pid, world_pos);
        }
    }
}

fn gather_play_movement_input(ctx: &egui::Context) -> Vec2 {
    if ctx.egui_wants_keyboard_input() {
        return Vec2::ZERO;
    }
    ctx.input(|i| {
        let mut v = Vec2::ZERO;
        if i.key_down(Key::A) || i.key_down(Key::ArrowLeft) {
            v.x -= 1.0;
        }
        if i.key_down(Key::D) || i.key_down(Key::ArrowRight) {
            v.x += 1.0;
        }
        if i.key_down(Key::W) || i.key_down(Key::ArrowUp) {
            v.y -= 1.0;
        }
        if i.key_down(Key::S) || i.key_down(Key::ArrowDown) {
            v.y += 1.0;
        }
        v
    })
}

fn handle_global_shortcuts(ctx: &egui::Context, studio: &mut StudioState) {
    // Note: Tab and Shift+Tab are NEVER intercepted here so egui focus navigation works everywhere!
    let (ctrl_p, esc, f5, f1, f4, f11) = ctx.input(|i| {
        (
            i.modifiers.command && i.key_pressed(Key::P),
            i.key_pressed(Key::Escape),
            i.key_pressed(Key::F5),
            i.key_pressed(Key::F1),
            i.key_pressed(Key::F4),
            i.key_pressed(Key::F11),
        )
    });

    if esc {
        if studio.command_palette_open {
            studio.command_palette_open = false;
        } else if studio.modal.is_some() {
            studio.cancel_modal();
        } else if studio.pie.is_some() {
            studio.stop_play();
        } else if studio.focus_map_view {
            studio.focus_map_view = false;
        }
        return;
    }

    // While any modal is open, only allow F1 to close ControlsHelp itself — never let F1/F5/Ctrl+P bypass UnsavedChangesPrompt (`#195`)!
    if studio.modal.is_some() {
        if f1 && matches!(studio.modal, Some(StudioModal::ControlsHelp)) {
            studio.cancel_modal();
        }
        return;
    }

    if ctrl_p {
        studio.command_palette_open = !studio.command_palette_open;
        if studio.command_palette_open {
            studio.command_palette_query.clear();
            studio.command_palette_selected = 0;
            studio.command_palette_just_opened = true;
        }
        return;
    }

    if studio.command_palette_open {
        return;
    }

    if f5 {
        studio.execute_command_action(CommandAction::TogglePlayStop);
        return;
    }
    if f4 {
        studio.execute_command_action(CommandAction::ToggleUiMode);
        return;
    }
    if f11 {
        studio.execute_command_action(CommandAction::ToggleFocusView);
        return;
    }
    if f1 {
        studio.open_modal(StudioModal::ControlsHelp);
        return;
    }

    if ctx.egui_wants_keyboard_input() {
        return;
    }

    ctx.input(|i| {
        if i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::S) {
            studio.execute_command_action(CommandAction::SaveSceneAsModal);
        } else if i.modifiers.command && i.key_pressed(Key::S) {
            studio.execute_command_action(CommandAction::SaveScene);
        } else if i.modifiers.command && i.key_pressed(Key::O) {
            studio.execute_command_action(CommandAction::OpenSceneModal);
        } else if i.modifiers.command && i.key_pressed(Key::N) {
            studio.execute_command_action(CommandAction::NewBlankScene);
        } else if i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::Z) {
            let _ = studio.redo();
        } else if i.modifiers.command && i.key_pressed(Key::Z) {
            let _ = studio.undo();
        } else if i.modifiers.command && i.key_pressed(Key::Y) {
            let _ = studio.redo();
        } else if i.modifiers.alt && !i.modifiers.command {
            if i.key_pressed(Key::Num1) {
                studio.execute_command_action(CommandAction::SelectLayerGround);
            } else if i.key_pressed(Key::Num2) {
                studio.execute_command_action(CommandAction::SelectLayerDecor);
            } else if i.key_pressed(Key::Num3) {
                studio.execute_command_action(CommandAction::SelectLayerCollision);
            } else if i.key_pressed(Key::S) {
                studio.execute_command_action(CommandAction::ToggleSnapToGrid);
            }
        } else if studio.pie.is_none() && !i.modifiers.command && !i.modifiers.alt {
            if i.key_pressed(Key::V) {
                studio.active_tool = StudioTool::Select;
            } else if i.key_pressed(Key::W) {
                studio.active_tool = StudioTool::Move;
            } else if i.key_pressed(Key::B) {
                studio.active_tool = StudioTool::Brush;
            } else if i.key_pressed(Key::E) {
                studio.active_tool = StudioTool::Eraser;
            } else if i.key_pressed(Key::G) {
                studio.active_tool = StudioTool::Fill;
            } else if i.key_pressed(Key::I) {
                studio.execute_command_action(CommandAction::ToggleProjection);
            } else if i.key_pressed(Key::H) {
                studio.execute_command_action(CommandAction::ToggleGrid);
            } else if i.key_pressed(Key::C) {
                studio.execute_command_action(CommandAction::ToggleCollisionOverlay);
            } else if i.key_pressed(Key::Home) {
                studio.execute_command_action(CommandAction::ResetCameraView);
            } else if i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace) {
                let _ = studio.delete_selected_entity();
            } else if i.key_pressed(Key::ArrowLeft) {
                studio.move_cursor_tile(IVec2::new(-1, 0));
            } else if i.key_pressed(Key::ArrowRight) {
                studio.move_cursor_tile(IVec2::new(1, 0));
            } else if i.key_pressed(Key::ArrowUp) {
                studio.move_cursor_tile(IVec2::new(0, -1));
            } else if i.key_pressed(Key::ArrowDown) {
                studio.move_cursor_tile(IVec2::new(0, 1));
            } else if i.key_pressed(Key::Enter) {
                let _ = studio.apply_keyboard_map_action();
            } else {
                for (k, tid) in [
                    (Key::Num1, 1),
                    (Key::Num2, 2),
                    (Key::Num3, 3),
                    (Key::Num4, 4),
                    (Key::Num5, 5),
                    (Key::Num6, 6),
                    (Key::Num7, 7),
                    (Key::Num8, 8),
                ] {
                    if i.key_pressed(k) {
                        studio.selected_tile_id = tid;
                        studio.active_tool = StudioTool::Brush;
                    }
                }
            }
        }
    });
}

// ---------------- Top Menu & Tool Bar ----------------

fn draw_top_bar(root_ui: &mut Ui, studio: &mut StudioState, compact_width: bool) {
    let panel_frame = Frame::side_top_panel(root_ui.style()).inner_margin(Margin::symmetric(10, 6));
    Panel::top("patina_top_bar")
        .frame(panel_frame)
        .show(root_ui, |ui| {
            // Row 1: Brand + Menus + Document Header + Mode Switcher + Problems
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("PATINA STUDIO")
                        .strong()
                        .size(15.5)
                        .color(PATINA_TEAL),
                );
                ui.separator();

                MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        if ui.button("Welcome / Start Screen...").clicked() {
                            studio.open_modal(StudioModal::StartScreen);
                            ui.close();
                        }
                        if ui.button("Open Sample Scene").clicked() {
                            studio.request_open_sample();
                            ui.close();
                        }
                        if ui.button("New from Template...  (Ctrl+N)").clicked() {
                            studio.execute_command_action(CommandAction::NewBlankScene);
                            ui.close();
                        }
                        if ui.button("Open Scene File...  (Ctrl+O)").clicked() {
                            studio.execute_command_action(CommandAction::OpenSceneModal);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Save Scene  (Ctrl+S)").clicked() {
                            studio.execute_command_action(CommandAction::SaveScene);
                            ui.close();
                        }
                        if ui.button("Save Scene As...  (Ctrl+Shift+S)").clicked() {
                            studio.execute_command_action(CommandAction::SaveSceneAsModal);
                            ui.close();
                        }
                        if studio.has_autosave_recovery() {
                            ui.separator();
                            if ui
                                .button(
                                    RichText::new("Recover Crash Autosave").color(WARN_AMBER),
                                )
                                .clicked()
                            {
                                let _ = studio.request_recover_autosave();
                                ui.close();
                            }
                        }
                    });

                    ui.menu_button("Edit", |ui| {
                        let undo_lbl = format!("Undo ({})  (Ctrl+Z)", studio.undo.undo_len());
                        if ui
                            .add_enabled(studio.undo.undo_len() > 0, egui::Button::new(undo_lbl))
                            .on_disabled_hover_text("No commands available to undo")
                            .clicked()
                        {
                            let _ = studio.undo();
                            ui.close();
                        }
                        let redo_lbl = format!("Redo ({})  (Ctrl+Y)", studio.undo.redo_len());
                        if ui
                            .add_enabled(studio.undo.redo_len() > 0, egui::Button::new(redo_lbl))
                            .on_disabled_hover_text("No undone commands available to redo")
                            .clicked()
                        {
                            let _ = studio.redo();
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(
                                studio.selected_entity.is_some(),
                                egui::Button::new("Delete Selected Entity  (Delete)"),
                            )
                            .on_disabled_hover_text("Select an entity in the Viewport or Hierarchy first")
                            .clicked()
                        {
                            let _ = studio.delete_selected_entity();
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Command Palette...  (Ctrl+P)").clicked() {
                            studio.command_palette_open = true;
                            studio.command_palette_query.clear();
                            studio.command_palette_selected = 0;
                            studio.command_palette_just_opened = true;
                            ui.close();
                        }
                    });

                    ui.menu_button("View", |ui| {
                        if ui
                            .checkbox(&mut studio.focus_map_view, "Focus Map View  (F11)")
                            .clicked()
                        {
                            ui.close();
                        }
                        ui.separator();
                        ui.checkbox(&mut studio.camera.show_grid, "Tile Grid  (H)");
                        ui.checkbox(
                            &mut studio.camera.show_collision,
                            "Collision Overlay  (C)",
                        );
                        ui.checkbox(&mut studio.camera.show_bounds, "Entity Bounds");
                        ui.checkbox(
                            &mut studio.camera.show_camera_frame,
                            "640×360 Game Camera Frame",
                        );
                        ui.separator();
                        if ui
                            .button("Switch Top down / Diamond isometric  (I)")
                            .clicked()
                        {
                            studio.execute_command_action(CommandAction::ToggleProjection);
                            ui.close();
                        }
                        if ui.button("Reset Camera to Origin  (Home)").clicked() {
                            studio.execute_command_action(CommandAction::ResetCameraView);
                            ui.close();
                        }
                        ui.separator();
                        let theme_label = match studio.theme {
                            StudioTheme::PatinaDark => "Switch to Patina Light Theme",
                            StudioTheme::PatinaLight => "Switch to Patina Dark Theme",
                        };
                        if ui.button(theme_label).clicked() {
                            studio.execute_command_action(CommandAction::ToggleTheme);
                            ui.close();
                        }
                    });

                    ui.menu_button("Help", |ui| {
                        if ui.button("Controls & Shortcuts  (F1)").clicked() {
                            studio.open_modal(StudioModal::ControlsHelp);
                            ui.close();
                        }
                        if ui.button("Welcome / Start Screen").clicked() {
                            studio.open_modal(StudioModal::StartScreen);
                            ui.close();
                        }
                    });
                });

                ui.separator();
                let dirty_badge = if studio.undo.is_dirty() {
                    RichText::new(format!("{} • Unsaved", studio.doc.name))
                        .strong()
                        .color(PATINA_BRONZE)
                } else {
                    RichText::new(format!("{} (Saved)", studio.doc.name))
                        .color(Color32::from_rgb(166, 180, 198))
                };
                ui.label(dirty_badge);

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Always-visible Problems badge (`studio-workspace.md` line 13)
                    let prob_count = studio.problems.len();
                    let err_count = studio
                        .problems
                        .iter()
                        .filter(|p| p.severity == ProblemSeverity::Error)
                        .count();
                    let (badge_text, badge_col) = if err_count > 0 {
                        (format!("Problems: {prob_count} ({err_count} Errors)"), ALERT_CORAL)
                    } else if prob_count > 0 {
                        (format!("Problems: {prob_count} Warnings"), WARN_AMBER)
                    } else {
                        ("Problems: 0".to_owned(), PLAY_EMERALD)
                    };
                    if ui
                        .button(RichText::new(badge_text).color(badge_col).strong())
                        .on_hover_text("Open Validation Problems panel")
                        .clicked()
                    {
                        studio.focus_map_view = false;
                        studio.ui_mode = UiMode::Advanced;
                        studio.bottom_tab = BottomTab::Problems;
                    }

                    if !compact_width {
                        if ui
                            .button("Controls (F1)")
                            .on_hover_text("Keyboard & mouse reference (F1)")
                            .clicked()
                        {
                            studio.open_modal(StudioModal::ControlsHelp);
                        }
                        if ui
                            .button("Commands (Ctrl+P)")
                            .on_hover_text("Search all commands & shortcuts (Ctrl+P)")
                            .clicked()
                        {
                            studio.command_palette_open = true;
                            studio.command_palette_query.clear();
                            studio.command_palette_selected = 0;
                            studio.command_palette_just_opened = true;
                        }
                        ui.separator();
                        ui.selectable_value(&mut studio.ui_mode, UiMode::Advanced, "Advanced")
                            .on_hover_text("Full docked desktop panels (F4)");
                        ui.selectable_value(&mut studio.ui_mode, UiMode::Simple, "Simple")
                            .on_hover_text("Guided 4-tab creator layout (F4)");
                    }
                });
            });

            ui.add_space(3.0);

            // Row 2: Tool Strip + Layer Selector + Undo/Redo + Save + Play/Stop
            ui.horizontal_wrapped(|ui| {
                for tool in [
                    StudioTool::Select,
                    StudioTool::Move,
                    StudioTool::Brush,
                    StudioTool::Eraser,
                    StudioTool::Fill,
                ] {
                    let text = format!("{} ({})", tool.label(), tool.shortcut());
                    let resp = ui
                        .selectable_label(studio.active_tool == tool, text)
                        .on_hover_text(format!(
                            "{} tool — shortcut [{}]",
                            tool.label(),
                            tool.shortcut()
                        ));
                    if resp.clicked() {
                        studio.active_tool = tool;
                    }
                }

                ui.separator();
                ui.checkbox(&mut studio.snap_to_grid, "Grid Snap")
                    .on_hover_text("Snap entity placement & movement to tile grid (Alt+S)");

                ui.separator();
                ui.label("Layer:");
                egui::ComboBox::from_id_salt("active_layer_combo")
                    .selected_text(&studio.active_layer)
                    .width(100.0)
                    .show_ui(ui, |ui| {
                        for layer in &studio.doc.tile_layers {
                            ui.selectable_value(
                                &mut studio.active_layer,
                                layer.name.clone(),
                                &layer.name,
                            );
                        }
                    });

                ui.separator();
                if ui
                    .add_enabled(
                        studio.undo.undo_len() > 0 && studio.pie.is_none(),
                        egui::Button::new(format!("Undo ({})", studio.undo.undo_len())),
                    )
                    .on_hover_text("Undo last command (Ctrl+Z)")
                    .on_disabled_hover_text("Nothing to undo (or Stop Play mode first)")
                    .clicked()
                {
                    let _ = studio.undo();
                }
                if ui
                    .add_enabled(
                        studio.undo.redo_len() > 0 && studio.pie.is_none(),
                        egui::Button::new(format!("Redo ({})", studio.undo.redo_len())),
                    )
                    .on_hover_text("Redo command (Ctrl+Y)")
                    .on_disabled_hover_text("Nothing to redo (or Stop Play mode first)")
                    .clicked()
                {
                    let _ = studio.redo();
                }
                if ui
                    .add_enabled(studio.pie.is_none(), egui::Button::new("Save (Ctrl+S)"))
                    .on_hover_text("Write *.scene.json to disk (Ctrl+S)")
                    .on_disabled_hover_text("Stop Play mode before saving")
                    .clicked()
                {
                    studio.execute_command_action(CommandAction::SaveScene);
                }

                ui.separator();
                if studio.pie.is_some() {
                    let stop_btn = egui::Button::new(
                        RichText::new("Stop (Esc)")
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(196, 62, 62));
                    if ui
                        .add(stop_btn)
                        .on_hover_text(
                            "Stop Play-In-Editor and restore authoring scene, camera & selection (Esc)",
                        )
                        .clicked()
                    {
                        studio.stop_play();
                    }
                } else {
                    let play_btn = egui::Button::new(
                        RichText::new("Play (F5)")
                            .strong()
                            .color(Color32::from_rgb(10, 26, 20)),
                    )
                    .fill(PLAY_EMERALD);
                    if ui
                        .add(play_btn)
                        .on_hover_text(
                            "Launch isolated Play-In-Editor preview from the unsaved scene (F5)",
                        )
                        .clicked()
                    {
                        let _ = studio.start_play();
                    }
                }
            });
        });
}

// ---------------- Bottom Status Footer ----------------

fn draw_status_footer(root_ui: &mut Ui, studio: &StudioState, ui_state: &StudioUiInteraction) {
    Panel::bottom("patina_status_footer")
        .exact_size(26.0)
        .show(root_ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.monospace(format!("{}", studio.scene_path.display()));
                ui.separator();
                let proj_name = match studio.camera.projection {
                    GridProjection::Orthogonal => "Top down",
                    GridProjection::Isometric2to1 => "Diamond isometric",
                };
                ui.label(
                    RichText::new(format!(
                        "{proj_name}  •  Zoom {:.1}×  •  Grid {}px  •  Entities {}",
                        studio.camera.scale(),
                        studio.doc.tile_size,
                        studio.doc.entities.len(),
                    ))
                    .small(),
                );
                let active_tile = ui_state
                    .hovered_world_pos
                    .map(|hw| studio.world_to_tile(hw))
                    .unwrap_or(studio.cursor_tile);
                ui.separator();
                ui.monospace(
                    RichText::new(format!(
                        "Cell ({}, {}) on {}",
                        active_tile.x, active_tile.y, studio.active_layer
                    ))
                    .color(PATINA_TEAL),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "E1 Flow: {}/7",
                            studio.e1_progress.completed_steps()
                        ))
                        .small()
                        .color(PATINA_BRONZE),
                    );
                });
            });
        });
}

// ---------------- Simple Mode (4 Guided Tabs) ----------------

fn draw_simple_mode_panels(
    root_ui: &mut Ui,
    studio: &mut StudioState,
    ui_state: &mut StudioUiInteraction,
) {
    Panel::left("patina_simple_drawer")
        .default_size(310.0)
        .min_size(250.0)
        .max_size(420.0)
        .resizable(true)
        .show(root_ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_value(&mut studio.simple_tab, SimpleTab::Tiles, "Tiles")
                    .clicked()
                {
                    studio.active_tool = StudioTool::Brush;
                }
                if ui
                    .selectable_value(&mut studio.simple_tab, SimpleTab::Place, "Place")
                    .clicked()
                {
                    studio.active_tool = StudioTool::Move;
                }
                if ui
                    .selectable_value(&mut studio.simple_tab, SimpleTab::Inspector, "Inspector")
                    .clicked()
                {
                    studio.active_tool = StudioTool::Select;
                }
                if ui
                    .selectable_value(&mut studio.simple_tab, SimpleTab::Play, "Play")
                    .clicked()
                    && studio.pie.is_none()
                {
                    let _ = studio.start_play();
                }
            });
            ui.separator();

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    match studio.simple_tab {
                        SimpleTab::Tiles => {
                            ui.heading("Paint Tiles");
                            ui.label(
                                RichText::new(
                                    "Pick a tile below, then drag in the Viewport (Brush [B], Eraser [E], Fill [G], or Arrow keys + Enter).",
                                )
                                .small(),
                            );
                            ui.add_space(4.0);
                            draw_tile_palette_grid(ui, studio);
                        }
                        SimpleTab::Place => {
                            ui.heading("Place & Move Prefabs");
                            ui.label(
                                RichText::new(
                                    "Drag a prefab onto the map, Shift+Click on a cell, or click '+ Place'.",
                                )
                                .small(),
                            );
                            ui.add_space(4.0);
                            draw_prefab_browser(ui, studio, ui_state);
                            ui.separator();
                            draw_entity_hierarchy(ui, studio);
                        }
                        SimpleTab::Inspector => {
                            draw_inspector_panel(ui, studio, ui_state);
                        }
                        SimpleTab::Play => {
                            ui.heading("Play-In-Editor");
                            if let Some(pie) = &studio.pie {
                                ui.colored_label(
                                    PLAY_EMERALD,
                                    format!(
                                        "Playing isolated preview ({} µs fork • {:.1}s)",
                                        pie.session.fork_duration_us, pie.elapsed_secs
                                    ),
                                );
                                ui.label("• Walk with WASD or Arrow keys.");
                                ui.label("• Approach characters or signs to read dialogue.");
                                ui.label("• Press Esc or Stop to restore your authoring scene.");
                                ui.add_space(6.0);
                                if ui.button("Stop Preview (Esc)").clicked() {
                                    studio.stop_play();
                                }
                            } else {
                                ui.label(
                                    "Launch the unsaved scene inside the Viewport. Runtime changes are discarded on Stop.",
                                );
                                ui.add_space(6.0);
                                if ui
                                    .button(
                                        RichText::new("Start Play Preview (F5)")
                                            .strong()
                                            .color(PLAY_EMERALD),
                                    )
                                    .clicked()
                                {
                                    let _ = studio.start_play();
                                }
                            }
                        }
                    }

                    ui.add_space(10.0);
                    ui.separator();
                    draw_e1_onboarding_card(ui, studio);
                });
        });
}

// ---------------- Advanced Mode (Docked Studio Layout) ----------------

fn draw_advanced_mode_panels(
    root_ui: &mut Ui,
    studio: &mut StudioState,
    ui_state: &mut StudioUiInteraction,
) {
    // Bottom Dock: Tile Palette | Problems | Undo History | Console
    Panel::bottom("patina_bottom_dock")
        .default_size(185.0)
        .min_size(125.0)
        .max_size(320.0)
        .resizable(true)
        .show(root_ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(
                    &mut studio.bottom_tab,
                    BottomTab::TilePalette,
                    "Tile Palette",
                );
                let prob_label = format!("Problems ({})", studio.problems.len());
                ui.selectable_value(&mut studio.bottom_tab, BottomTab::Problems, prob_label);
                let undo_label = format!("Undo History ({})", studio.undo.undo_len());
                ui.selectable_value(&mut studio.bottom_tab, BottomTab::UndoHistory, undo_label);
                let console_label = format!("Console ({})", studio.console.len());
                ui.selectable_value(&mut studio.bottom_tab, BottomTab::Console, console_label);

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for layer_name in ["Collision", "Decor", "Ground"] {
                        let vis = studio
                            .layer_visibility
                            .entry(layer_name.to_owned())
                            .or_insert(layer_name != "Collision");
                        ui.checkbox(vis, format!("Show {layer_name}"));
                    }
                });
            });
            ui.separator();

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match studio.bottom_tab {
                    BottomTab::TilePalette => draw_tile_palette_horizontal(ui, studio),
                    BottomTab::Problems => draw_problems_panel(ui, studio),
                    BottomTab::UndoHistory => draw_undo_history_panel(ui, studio),
                    BottomTab::Console => draw_console_panel(ui, studio),
                });
        });

    // Left Dock: Prefab Browser + Scene Hierarchy + E1 Guide
    Panel::left("patina_left_dock")
        .default_size(285.0)
        .min_size(230.0)
        .max_size(400.0)
        .resizable(true)
        .show(root_ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    draw_prefab_browser(ui, studio, ui_state);
                    ui.add_space(6.0);
                    ui.separator();
                    draw_entity_hierarchy(ui, studio);
                    ui.add_space(6.0);
                    ui.separator();
                    draw_e1_onboarding_card(ui, studio);
                });
        });

    // Right Dock: Dynamic ComponentRegistry + FieldSpec Inspector
    Panel::right("patina_right_inspector")
        .default_size(390.0)
        .min_size(310.0)
        .max_size(490.0)
        .resizable(true)
        .show(root_ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    draw_inspector_panel(ui, studio, ui_state);
                });
        });
}

// ---------------- Sub-Panels ----------------

fn draw_tile_palette_grid(ui: &mut Ui, studio: &mut StudioState) {
    egui::Grid::new("tile_palette_2col")
        .num_columns(2)
        .spacing([8.0, 8.0])
        .show(ui, |ui| {
            for (idx, entry) in STUDIO_TILE_PALETTE.iter().enumerate() {
                draw_tile_swatch_button(ui, studio, entry.id);
                if idx % 2 == 1 {
                    ui.end_row();
                }
            }
        });
}

fn draw_tile_palette_horizontal(ui: &mut Ui, studio: &mut StudioState) {
    ui.horizontal_wrapped(|ui| {
        for entry in STUDIO_TILE_PALETTE {
            draw_tile_swatch_button(ui, studio, entry.id);
        }
    });
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "Keys [1]–[8] select a tile • [B] Brush • [E] Eraser • [G] Flood Fill • Arrow keys + Enter paint by keyboard.",
        )
        .small()
        .color(Color32::from_rgb(156, 170, 190)),
    );
}

fn draw_tile_swatch_button(ui: &mut Ui, studio: &mut StudioState, tile_id: i32) {
    let Some(entry) = STUDIO_TILE_PALETTE.iter().find(|e| e.id == tile_id) else {
        return;
    };
    let selected = studio.selected_tile_id == entry.id;
    let border = if selected {
        Stroke::new(2.0, PATINA_TEAL)
    } else {
        Stroke::new(1.0, Color32::from_rgb(62, 74, 92))
    };

    Frame::group(ui.style())
        .stroke(border)
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (swatch_rect, _) =
                    ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::hover());
                let [r, g, b, _] = entry.primary_rgba;
                let [ar, ag, ab, _] = entry.accent_rgba;
                ui.painter()
                    .rect_filled(swatch_rect, 3.0, Color32::from_rgb(r, g, b));
                let inner = Rect::from_min_size(
                    swatch_rect.min + egui::vec2(5.0, 5.0),
                    egui::vec2(8.0, 8.0),
                );
                ui.painter()
                    .rect_filled(inner, 2.0, Color32::from_rgb(ar, ag, ab));

                let btn_text = format!("[{}] {}", entry.shortcut_digit, entry.name);
                if ui
                    .selectable_label(selected, btn_text)
                    .on_hover_text(format!(
                        "Tile #{} ({}) — suggested layer: {}",
                        entry.id, entry.name, entry.layer_hint
                    ))
                    .clicked()
                {
                    studio.selected_tile_id = entry.id;
                    studio.active_tool = StudioTool::Brush;
                    if studio.active_layer == "Collision" && entry.layer_hint != "Collision" {
                        studio.active_layer = entry.layer_hint.to_owned();
                    }
                }
            });
        });
}

fn draw_prefab_browser(ui: &mut Ui, studio: &mut StudioState, ui_state: &mut StudioUiInteraction) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Prefab Browser").strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            egui::ComboBox::from_id_salt("prefab_cat_filter")
                .selected_text(&ui_state.prefab_category_filter)
                .width(98.0)
                .show_ui(ui, |ui| {
                    for cat in [
                        "All",
                        "Characters",
                        "Gameplay",
                        "Scenery",
                        "Props",
                        "Triggers",
                    ] {
                        ui.selectable_value(
                            &mut ui_state.prefab_category_filter,
                            cat.to_owned(),
                            cat,
                        );
                    }
                });
        });
    });
    ui.label(RichText::new("Drag onto map, Shift+Click a cell, or click '+ Place':").small());

    let prefabs: Vec<(String, String, String)> = studio
        .prefabs
        .iter()
        .filter(|p| {
            ui_state.prefab_category_filter == "All"
                || p.category == ui_state.prefab_category_filter
        })
        .map(|p| {
            (
                p.prefab_id.clone(),
                p.display_name.clone(),
                p.category.clone(),
            )
        })
        .collect();

    for (pid, dname, cat) in prefabs {
        let is_sel = studio.selected_prefab_id == pid;
        Frame::group(ui.style())
            .stroke(if is_sel {
                Stroke::new(1.5, PATINA_TEAL)
            } else {
                Stroke::new(1.0, Color32::from_rgb(52, 62, 78))
            })
            .inner_margin(Margin::symmetric(7, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::Label::new(RichText::new(format!("{dname}  [{cat}]")).strong())
                            .sense(Sense::click_and_drag()),
                    );
                    if resp.clicked() {
                        studio.selected_prefab_id = pid.clone();
                    }
                    if resp.drag_started() {
                        studio.selected_prefab_id = pid.clone();
                        ui_state.dragging_prefab = Some(pid.clone());
                    }
                    resp.on_hover_text(format!(
                        "Prefab `{pid}` — drag onto Viewport or click '+ Place'"
                    ));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("+ Place")
                            .on_hover_text(
                                "Place an instance at the current cell cursor / view center",
                            )
                            .clicked()
                        {
                            studio.selected_prefab_id = pid.clone();
                            let ts = studio.doc.tile_size.max(1) as f32;
                            let target = studio
                                .camera
                                .view_to_logical(studio.camera.center_world, ts);
                            if let Ok(new_id) = studio.place_prefab_at(&pid, target) {
                                studio.selected_entity = Some(new_id);
                                studio.active_tool = StudioTool::Move;
                            }
                        }
                    });
                });
            });
    }
}

fn draw_entity_hierarchy(ui: &mut Ui, studio: &mut StudioState) {
    ui.label(RichText::new(format!("Scene Instances ({})", studio.doc.entities.len())).strong());

    let rows: Vec<(SceneEntityId, String, String, Vec2)> = studio
        .doc
        .entities
        .iter()
        .map(|(&id, rec)| {
            let resolved = rec
                .resolve_components(&studio.registry, &studio.prefabs)
                .unwrap_or_default();
            let label = resolved
                .get("sample.npc")
                .and_then(|v| v.get("display_name"))
                .and_then(Value::as_str)
                .or_else(|| {
                    resolved
                        .get("engine.name")
                        .and_then(|v| v.get("value"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("Entity")
                .to_owned();
            let kind = rec.prefab.clone().unwrap_or_else(|| "custom".to_owned());
            let xy = extract_xy(&resolved);
            (id, label, kind, xy)
        })
        .collect();

    for (id, label, kind, xy) in rows {
        let selected = studio.selected_entity == Some(id);
        let row_resp = ui.selectable_label(selected, format!("#{}  {}  ({})", id.0, label, kind));
        if row_resp.clicked() {
            studio.selected_entity = Some(id);
        }
        if row_resp.double_clicked() {
            studio.selected_entity = Some(id);
            let ts = studio.doc.tile_size.max(1) as f32;
            studio.camera.center_world = studio.camera.logical_to_view(xy, ts);
        }
        row_resp.on_hover_text("Click to inspect • Double-click to center camera");
    }
}

// ---------------- Dynamic ComponentRegistry + FieldSpec Inspector ----------------

fn draw_inspector_panel(ui: &mut Ui, studio: &mut StudioState, ui_state: &mut StudioUiInteraction) {
    ui.horizontal(|ui| {
        ui.heading("Inspector");
        if let Some(id) = studio.selected_entity {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .small_button(RichText::new("Delete").color(ALERT_CORAL))
                    .on_hover_text("Delete selected entity (Delete key)")
                    .clicked()
                {
                    let _ = studio.delete_selected_entity();
                }
                if ui
                    .small_button("Center View")
                    .on_hover_text("Center viewport camera on this entity")
                    .clicked()
                    && let Some(rec) = studio.doc.entity(id)
                    && let Ok(res) = rec.resolve_components(&studio.registry, &studio.prefabs)
                {
                    let ts = studio.doc.tile_size.max(1) as f32;
                    studio.camera.center_world =
                        studio.camera.logical_to_view(extract_xy(&res), ts);
                }
            });
        }
    });

    if let Some(err) = studio.last_error_banner.clone() {
        Frame::group(ui.style())
            .stroke(Stroke::new(1.5, ALERT_CORAL))
            .fill(Color32::from_rgba_unmultiplied(120, 28, 28, 95))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ALERT_CORAL, format!("Error: {err}"));
                    if ui.small_button("Dismiss").clicked() {
                        studio.last_error_banner = None;
                    }
                });
            });
    }

    let Some(entity_id) = studio.selected_entity else {
        ui.add_space(12.0);
        ui.label("No entity selected.");
        ui.label(
            RichText::new(
                "Click a character, tree, or signpost in the Viewport (Select [V] or Move [W]), or choose one from Scene Instances.",
            )
            .small(),
        );
        return;
    };

    let Some(rec_snapshot) = studio.doc.entity(entity_id).cloned() else {
        studio.selected_entity = None;
        return;
    };

    let resolved = match rec_snapshot.resolve_components(&studio.registry, &studio.prefabs) {
        Ok(r) => r,
        Err(e) => {
            ui.colored_label(ALERT_CORAL, format!("Component resolution error: {e}"));
            return;
        }
    };

    let xy = extract_xy(&resolved);
    let cell = studio.world_to_tile(xy);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("Entity #{}", entity_id.0))
                .strong()
                .color(PATINA_TEAL),
        );
        if let Some(pid) = &rec_snapshot.prefab {
            ui.label(
                RichText::new(format!("Prefab: {pid}"))
                    .small()
                    .color(PATINA_BRONZE),
            );
        }
        ui.monospace(format!("Cell ({}, {})", cell.x, cell.y));
    });
    ui.separator();

    let mut pending_edit: Option<(String, String, Value, Option<u64>)> = None;
    let mut pending_reset: Option<(String, String)> = None;

    for (comp_id, comp_val) in &resolved {
        let Some(desc) = studio.registry.get(comp_id).copied() else {
            ui.collapsing(format!("Unsupported Component ({comp_id})"), |ui| {
                ui.label("Preserved losslessly in *.scene.json:");
                ui.monospace(comp_val.to_string());
            });
            continue;
        };

        egui::CollapsingHeader::new(
            RichText::new(format!("{}  [{}]", desc.display_name, desc.category)).strong(),
        )
        .id_salt(("inspector_comp", entity_id.0, comp_id.as_str()))
        .default_open(true)
        .show(ui, |ui| {
            for field in desc.fields {
                if field.hidden && studio.ui_mode == UiMode::Simple {
                    continue;
                }
                let is_overridden = rec_snapshot
                    .components
                    .get(comp_id)
                    .and_then(|c| c.get(field.name))
                    .is_some();

                let current_val = comp_val
                    .get(field.name)
                    .cloned()
                    .unwrap_or_else(|| (field.default_value)());

                ui.horizontal(|ui| {
                    let prefix = if is_overridden { "* " } else { "" };
                    let lbl_col = if is_overridden {
                        PATINA_BRONZE
                    } else {
                        ui.visuals().text_color()
                    };
                    let def_val = (field.default_value)();
                    ui.label(RichText::new(format!("{prefix}{}", field.label)).color(lbl_col))
                        .on_hover_text(format!(
                            "{}\nDefault: {}\nField: `{}.{}`{}",
                            field.tooltip,
                            def_val,
                            comp_id,
                            field.name,
                            if is_overridden {
                                "\n(Overrides inherited prefab default)"
                            } else {
                                ""
                            }
                        ));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("Reset")
                            .on_hover_text("Reset property to inherited / default value")
                            .clicked()
                        {
                            pending_reset = Some((comp_id.clone(), field.name.to_owned()));
                        }

                        if let Some((new_val, drag_grp)) = render_field_widget(
                            ui,
                            entity_id,
                            comp_id,
                            field,
                            &current_val,
                            ui_state,
                            &mut || studio.allocate_interaction_group(),
                        ) {
                            pending_edit =
                                Some((comp_id.clone(), field.name.to_owned(), new_val, drag_grp));
                        }
                    });
                });
            }
        });
        ui.add_space(4.0);
    }

    if let Some((cid, fname)) = pending_reset {
        let _ = studio.reset_property_to_default(entity_id, &cid, &fname);
    } else if let Some((cid, fname, val, grp)) = pending_edit {
        let _ = studio.set_entity_property(entity_id, &cid, &fname, val, grp);
    }

    let attachable: Vec<(&'static str, &'static str)> = studio
        .registry
        .iter()
        .filter(|d| !resolved.contains_key(d.stable_id))
        .map(|d| (d.stable_id, d.display_name))
        .collect();
    if !attachable.is_empty() && studio.pie.is_none() {
        ui.separator();
        egui::ComboBox::from_id_salt(("add_comp_combo", entity_id.0))
            .selected_text("+ Add Component...")
            .show_ui(ui, |ui| {
                for (cid, dname) in attachable {
                    if ui
                        .selectable_label(false, format!("{dname} ({cid})"))
                        .clicked()
                        && let Some(desc) = studio.registry.get(cid)
                    {
                        let def_obj = (desc.default_json)();
                        if let Some(first_field) = desc.fields.first()
                            && let Some(v) = def_obj.get(first_field.name)
                        {
                            let _ = studio.set_entity_property(
                                entity_id,
                                cid,
                                first_field.name,
                                v.clone(),
                                None,
                            );
                        }
                    }
                }
            });
    }
}

fn render_field_widget(
    ui: &mut Ui,
    entity_id: SceneEntityId,
    comp_id: &str,
    field: &FieldSpec,
    current_val: &Value,
    ui_state: &mut StudioUiInteraction,
    alloc_group: &mut dyn FnMut() -> u64,
) -> Option<(Value, Option<u64>)> {
    ui.spacing_mut().slider_width = 88.0;
    match field.kind {
        FieldKind::Float { min, max } => {
            let mut v = current_val.as_f64().unwrap_or(0.0);
            let orig = v;
            let step = field.step.unwrap_or(0.1);
            let resp = if let (Some(lo), Some(hi)) = (min, max) {
                ui.add(
                    egui::Slider::new(&mut v, lo..=hi)
                        .step_by(step)
                        .max_decimals(2),
                )
            } else {
                ui.add(egui::DragValue::new(&mut v).speed(step))
            };
            if resp.changed() && (v - orig).abs() > 1e-6 {
                let grp = Some(
                    *ui_state
                        .active_pointer_group
                        .get_or_insert_with(alloc_group),
                );
                return Some((json!(v), grp));
            }
        }
        FieldKind::Int { min, max } => {
            let mut v = current_val.as_i64().unwrap_or(0);
            let orig = v;
            let resp = if let (Some(lo), Some(hi)) = (min, max) {
                ui.add(egui::Slider::new(&mut v, lo..=hi))
            } else {
                ui.add(egui::DragValue::new(&mut v))
            };
            if resp.changed() && v != orig {
                let grp = Some(
                    *ui_state
                        .active_pointer_group
                        .get_or_insert_with(alloc_group),
                );
                return Some((json!(v), grp));
            }
        }
        FieldKind::Bool => {
            let mut b = current_val.as_bool().unwrap_or(false);
            if ui.checkbox(&mut b, "").changed() {
                return Some((json!(b), None));
            }
        }
        FieldKind::Vec2 => {
            let arr = current_val.as_array();
            let mut x = arr
                .and_then(|a| a.first())
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let mut y = arr
                .and_then(|a| a.get(1))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let (ox, oy) = (x, y);
            let step = field.step.unwrap_or(1.0);
            let ry = ui.add(egui::DragValue::new(&mut y).prefix("Y: ").speed(step));
            let rx = ui.add(egui::DragValue::new(&mut x).prefix("X: ").speed(step));
            if (rx.changed() || ry.changed()) && ((x - ox).abs() > 1e-6 || (y - oy).abs() > 1e-6) {
                let grp = Some(
                    *ui_state
                        .active_pointer_group
                        .get_or_insert_with(alloc_group),
                );
                return Some((json!([x, y]), grp));
            }
        }
        FieldKind::IVec2 => {
            let arr = current_val.as_array();
            let mut x = arr
                .and_then(|a| a.first())
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let mut y = arr
                .and_then(|a| a.get(1))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let (ox, oy) = (x, y);
            let ry = ui.add(egui::DragValue::new(&mut y).prefix("Y: "));
            let rx = ui.add(egui::DragValue::new(&mut x).prefix("X: "));
            if (rx.changed() || ry.changed()) && (x != ox || y != oy) {
                let grp = Some(
                    *ui_state
                        .active_pointer_group
                        .get_or_insert_with(alloc_group),
                );
                return Some((json!([x, y]), grp));
            }
        }
        FieldKind::Color => {
            let arr = current_val.as_array();
            let mut rgba = [
                arr.and_then(|a| a.first())
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32,
                arr.and_then(|a| a.get(1))
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32,
                arr.and_then(|a| a.get(2))
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32,
                arr.and_then(|a| a.get(3))
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32,
            ];
            let orig = rgba;
            if ui.color_edit_button_rgba_unmultiplied(&mut rgba).changed() && rgba != orig {
                let grp = Some(
                    *ui_state
                        .active_pointer_group
                        .get_or_insert_with(alloc_group),
                );
                return Some((json!([rgba[0], rgba[1], rgba[2], rgba[3]]), grp));
            }
        }
        FieldKind::String | FieldKind::Asset { .. } => {
            let mut s = current_val.as_str().unwrap_or("").to_owned();
            let orig = s.clone();
            let resp = ui.add(
                egui::TextEdit::singleline(&mut s)
                    .desired_width(142.0)
                    .id_salt(("str_field", entity_id.0, comp_id, field.name)),
            );
            if resp.changed() && s != orig {
                let grp = Some(
                    *ui_state
                        .active_pointer_group
                        .get_or_insert_with(alloc_group),
                );
                return Some((json!(s), grp));
            }
        }
        FieldKind::Text => {
            let mut s = current_val.as_str().unwrap_or("").to_owned();
            let orig = s.clone();
            let resp = ui.add(
                egui::TextEdit::multiline(&mut s)
                    .desired_rows(2)
                    .desired_width(160.0)
                    .id_salt(("txt_field", entity_id.0, comp_id, field.name)),
            );
            if resp.changed() && s != orig {
                let grp = Some(
                    *ui_state
                        .active_pointer_group
                        .get_or_insert_with(alloc_group),
                );
                return Some((json!(s), grp));
            }
        }
        FieldKind::Enum(variants) => {
            let cur = current_val
                .as_str()
                .unwrap_or(variants.first().copied().unwrap_or(""));
            let mut chosen = cur;
            egui::ComboBox::from_id_salt(("enum_field", entity_id.0, comp_id, field.name))
                .selected_text(chosen)
                .width(126.0)
                .show_ui(ui, |ui| {
                    for &var in variants {
                        ui.selectable_value(&mut chosen, var, var);
                    }
                });
            if chosen != cur {
                return Some((json!(chosen), None));
            }
        }
    }
    None
}

// ---------------- Problems, Undo History, Console & E1 Checklist ----------------

fn draw_problems_panel(ui: &mut Ui, studio: &mut StudioState) {
    if studio.problems.is_empty() {
        ui.colored_label(
            PLAY_EMERALD,
            "No validation errors or warnings in the current scene.",
        );
        return;
    }

    let mut clicked_idx: Option<usize> = None;
    for (idx, prob) in studio.problems.iter().enumerate() {
        let (tag, col) = match prob.severity {
            ProblemSeverity::Error => ("[ERROR]", ALERT_CORAL),
            ProblemSeverity::Warning => ("[WARNING]", WARN_AMBER),
        };
        ui.horizontal(|ui| {
            ui.colored_label(col, tag);
            if ui
                .selectable_label(false, &prob.message)
                .on_hover_text("Click or press Enter to focus the affected entity")
                .clicked()
            {
                clicked_idx = Some(idx);
            }
        });
    }
    if let Some(i) = clicked_idx {
        studio.focus_problem(i);
    }
}

fn draw_undo_history_panel(ui: &mut Ui, studio: &mut StudioState) {
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                studio.undo.undo_len() > 0,
                egui::Button::new("Undo (Ctrl+Z)"),
            )
            .clicked()
        {
            let _ = studio.undo();
        }
        if ui
            .add_enabled(
                studio.undo.redo_len() > 0,
                egui::Button::new("Redo (Ctrl+Y)"),
            )
            .clicked()
        {
            let _ = studio.redo();
        }
        ui.label(
            RichText::new(if studio.undo.is_dirty() {
                "• Unsaved changes"
            } else {
                "Saved"
            })
            .small(),
        );
    });
    ui.separator();

    let labels: Vec<String> = studio
        .undo
        .history_labels()
        .into_iter()
        .map(str::to_owned)
        .collect();
    if labels.is_empty() {
        ui.label(RichText::new("No commands recorded yet.").small());
    } else {
        for (idx, lbl) in labels.iter().enumerate().rev() {
            ui.label(format!("#{}  {}", idx + 1, lbl));
        }
    }
}

fn draw_console_panel(ui: &mut Ui, studio: &StudioState) {
    for entry in studio.console.iter().rev() {
        let col = match entry.level {
            LogLevel::Info => Color32::from_rgb(190, 204, 222),
            LogLevel::Warn => WARN_AMBER,
            LogLevel::Error => ALERT_CORAL,
        };
        ui.colored_label(col, &entry.text);
    }
}

fn draw_e1_onboarding_card(ui: &mut Ui, studio: &StudioState) {
    let p = &studio.e1_progress;
    ui.label(
        RichText::new(format!(
            "First-Timer E1 Checklist ({}/7)",
            p.completed_steps()
        ))
        .strong()
        .color(PATINA_TEAL),
    );
    let item = |ui: &mut Ui, done: bool, text: &str| {
        let mark = if done { "[x]" } else { "[ ]" };
        let col = if done {
            PLAY_EMERALD
        } else {
            Color32::from_rgb(174, 186, 204)
        };
        ui.label(RichText::new(format!("{mark} {text}")).small().color(col));
    };
    item(ui, p.opened_sample, "Open Meadowbrook Sample");
    item(
        ui,
        p.tiles_painted >= 5,
        &format!(
            "Paint 5 tiles with Brush [B] ({}/5)",
            p.tiles_painted.min(5)
        ),
    );
    item(
        ui,
        p.placed_or_moved_entity,
        "Place or Move [W] an NPC prefab",
    );
    item(
        ui,
        p.edited_inspector,
        "Change NPC Name / Walk Speed in Inspector",
    );
    item(ui, p.used_undo_redo, "Undo [Ctrl+Z] and Redo [Ctrl+Y]");
    item(ui, p.saved_scene, "Save Scene [Ctrl+S]");
    item(
        ui,
        p.played_and_stopped,
        "Play [F5], walk with WASD, Stop [Esc]",
    );
}

// ---------------- Central wgpu Render-to-Texture Viewport ----------------

fn draw_central_viewport(
    root_ui: &mut Ui,
    ctx: &egui::Context,
    studio: &mut StudioState,
    ui_state: &mut StudioUiInteraction,
    viewport_tex_id: egui::TextureId,
) {
    let central_frame = Frame::central_panel(root_ui.style()).inner_margin(Margin::same(0));
    egui::CentralPanel::default()
        .frame(central_frame)
        .show(root_ui, |ui| {
            let avail = ui.available_size();
            let ppp = ctx.pixels_per_point();
            let px_w = ((avail.x * ppp).round() as u32).clamp(64, 4096);
            let px_h = ((avail.y * ppp).round() as u32).clamp(64, 4096);
            ui_state.viewport_pixel_size = [px_w, px_h];

            let (rect, response) = ui.allocate_exact_size(avail, Sense::click_and_drag());

            // Paint the offscreen wgpu render target directly into the Viewport rect!
            ui.painter().image(
                viewport_tex_id,
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );

            // Compute logical world coordinate under pointer (or fall back to keyboard cursor_tile)
            let vp_px_vec = Vec2::new(px_w as f32, px_h as f32);
            let ts = studio.doc.tile_size.max(1) as f32;
            ui_state.hovered_world_pos = response
                .hover_pos()
                .map(|hp| {
                    let local_px = Vec2::new((hp.x - rect.min.x) * ppp, (hp.y - rect.min.y) * ppp);
                    let w = studio.camera.screen_to_world(local_px, vp_px_vec, ts);
                    studio.cursor_tile = studio.world_to_tile(w);
                    w
                })
                .or_else(|| {
                    Some(Vec2::new(
                        studio.cursor_tile.x as f32 * ts + ts * 0.5,
                        studio.cursor_tile.y as f32 * ts + ts * 0.5,
                    ))
                });

            // Viewport Pan (Middle-drag or Space + Left-drag) & Integer Wheel Zoom
            let space_held = ctx.input(|i| i.key_down(Key::Space));
            if response.hovered() {
                let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
                if scroll_y.abs() > 0.5 && studio.modal.is_none() && !studio.command_palette_open {
                    studio.camera.step_zoom(if scroll_y > 0.0 { 1 } else { -1 });
                }
            }

            let is_panning = response.dragged_by(egui::PointerButton::Middle)
                || (space_held && response.dragged_by(egui::PointerButton::Primary));
            if is_panning {
                let delta_pts = response.drag_delta();
                let delta_world =
                    Vec2::new(delta_pts.x * ppp, delta_pts.y * ppp) / studio.camera.scale();
                studio.camera.center_world -= delta_world;
            } else if studio.modal.is_none()
                && !studio.command_palette_open
                && ui_state.dragging_prefab.is_none()
                && response.hovered()
                && let Some(world_pos) = ui_state.hovered_world_pos
            {
                handle_viewport_authoring_pointer(ctx, &response, studio, ui_state, world_pos);
            }

            draw_viewport_overlays(ui, rect, studio, ui_state);
        });
}

fn handle_viewport_authoring_pointer(
    ctx: &egui::Context,
    response: &egui::Response,
    studio: &mut StudioState,
    ui_state: &mut StudioUiInteraction,
    world_pos: Vec2,
) {
    let shift_held = ctx.input(|i| i.modifiers.shift);

    if shift_held && response.clicked_by(egui::PointerButton::Primary) {
        let pid = studio.selected_prefab_id.clone();
        let _ = studio.place_prefab_at(&pid, world_pos);
        return;
    }

    match studio.active_tool {
        StudioTool::Brush => {
            if response.clicked_by(egui::PointerButton::Primary)
                || response.dragged_by(egui::PointerButton::Primary)
            {
                let tc = studio.world_to_tile(world_pos);
                if ui_state.last_painted_tile != Some((tc.x, tc.y)) {
                    let grp = Some(
                        *ui_state
                            .active_pointer_group
                            .get_or_insert_with(|| studio.allocate_interaction_group()),
                    );
                    let _ = studio.paint_tile_at(tc, grp);
                    ui_state.last_painted_tile = Some((tc.x, tc.y));
                }
            } else if response.clicked_by(egui::PointerButton::Secondary) {
                let tc = studio.world_to_tile(world_pos);
                let grp = Some(studio.allocate_interaction_group());
                let _ = studio.erase_tile_at(tc, grp);
            }
        }
        StudioTool::Eraser => {
            if response.clicked_by(egui::PointerButton::Primary)
                || response.dragged_by(egui::PointerButton::Primary)
            {
                let tc = studio.world_to_tile(world_pos);
                if ui_state.last_painted_tile != Some((tc.x, tc.y)) {
                    let grp = Some(
                        *ui_state
                            .active_pointer_group
                            .get_or_insert_with(|| studio.allocate_interaction_group()),
                    );
                    let _ = studio.erase_tile_at(tc, grp);
                    ui_state.last_painted_tile = Some((tc.x, tc.y));
                }
            }
        }
        StudioTool::Fill => {
            if response.clicked_by(egui::PointerButton::Primary) {
                let tc = studio.world_to_tile(world_pos);
                let _ = studio.flood_fill_at(tc);
            }
        }
        StudioTool::Select => {
            if response.clicked_by(egui::PointerButton::Primary) {
                studio.selected_entity = studio.pick_entity_at(world_pos);
                if studio.selected_entity.is_some() && studio.ui_mode == UiMode::Simple {
                    studio.simple_tab = SimpleTab::Inspector;
                }
            }
        }
        StudioTool::Move => {
            if response.drag_started_by(egui::PointerButton::Primary) {
                if let Some(hit) = studio.pick_entity_at(world_pos) {
                    studio.selected_entity = Some(hit);
                    ui_state.dragging_entity = Some(hit);
                } else if let Some(sel) = studio.selected_entity {
                    ui_state.dragging_entity = Some(sel);
                }
            } else if response.clicked_by(egui::PointerButton::Primary)
                && let Some(hit) = studio.pick_entity_at(world_pos)
            {
                studio.selected_entity = Some(hit);
            }

            if response.dragged_by(egui::PointerButton::Primary)
                && let Some(ent_id) = ui_state.dragging_entity
            {
                let grp = Some(
                    *ui_state
                        .active_pointer_group
                        .get_or_insert_with(|| studio.allocate_interaction_group()),
                );
                let ts = studio.doc.tile_size.max(1) as f32;
                let centered_target = world_pos - Vec2::splat(ts * 0.5);
                let _ = studio.move_entity_to(ent_id, centered_target, grp);
            }
        }
    }
}

fn draw_viewport_overlays(
    ui: &mut Ui,
    rect: Rect,
    studio: &mut StudioState,
    ui_state: &StudioUiInteraction,
) {
    let hud_w = (rect.width() - 20.0).clamp(240.0, 620.0);
    let hud_rect = Rect::from_min_size(rect.min + egui::vec2(10.0, 10.0), egui::vec2(hud_w, 34.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(hud_rect), |ui| {
        Frame::popup(ui.style())
            .fill(Color32::from_rgba_unmultiplied(16, 20, 28, 226))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let is_ortho = studio.camera.projection == GridProjection::Orthogonal;
                    if ui
                        .selectable_label(is_ortho, "Top down")
                        .on_hover_text("Orthogonal top-down projection (shortcut: I)")
                        .clicked()
                        && !is_ortho
                    {
                        studio.execute_command_action(CommandAction::ToggleProjection);
                    }
                    if ui
                        .selectable_label(!is_ortho, "Diamond isometric")
                        .on_hover_text("2:1 Diamond isometric projection (shortcut: I)")
                        .clicked()
                        && is_ortho
                    {
                        studio.execute_command_action(CommandAction::ToggleProjection);
                    }
                    ui.separator();
                    if ui.small_button("−").on_hover_text("Zoom Out").clicked() {
                        studio.camera.step_zoom(-1);
                    }
                    ui.label(
                        RichText::new(format!("{:.1}×", ZOOM_SCALES[studio.camera.zoom_index]))
                            .small(),
                    );
                    if ui.small_button("+").on_hover_text("Zoom In").clicked() {
                        studio.camera.step_zoom(1);
                    }
                    ui.separator();
                    ui.checkbox(&mut studio.camera.show_grid, "Grid");
                    ui.checkbox(&mut studio.camera.show_collision, "Collision");
                    ui.checkbox(&mut studio.camera.show_camera_frame, "640×360");
                });
            });
    });

    if let Some(pid) = &ui_state.dragging_prefab {
        let banner_rect = Rect::from_min_size(
            Pos2::new(rect.center().x - 150.0, rect.min.y + 52.0),
            egui::vec2(300.0, 32.0),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(banner_rect), |ui| {
            Frame::popup(ui.style())
                .stroke(Stroke::new(1.5, PATINA_TEAL))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("Drop on map to place `{pid}`"))
                            .color(PATINA_TEAL)
                            .strong(),
                    );
                });
        });
    }

    if let Some(pie) = &studio.pie {
        let fork_us = pie.session.fork_duration_us;
        let discarded = pie.discarded_edit_notice.clone();
        let interaction = pie.active_interaction.clone();

        let top_banner = Rect::from_min_size(
            Pos2::new(rect.min.x + 12.0, rect.min.y + 52.0),
            egui::vec2((rect.width() - 24.0).clamp(240.0, 700.0), 58.0),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(top_banner), |ui| {
            Frame::popup(ui.style())
                .fill(Color32::from_rgba_unmultiplied(14, 46, 38, 236))
                .stroke(Stroke::new(1.5, PLAY_EMERALD))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "PLAYING ({fork_us} µs fork) — Walk with WASD / Arrows • Esc or Stop restores authoring scene"
                        ))
                        .strong()
                        .color(PLAY_EMERALD),
                    );
                    if let Some(warn) = discarded {
                        ui.colored_label(WARN_AMBER, warn);
                    }
                });
        });

        if let Some((speaker, text)) = interaction {
            let dlg_w = (rect.width() - 48.0).clamp(240.0, 520.0);
            let dlg_rect = Rect::from_min_size(
                Pos2::new(rect.center().x - dlg_w * 0.5, rect.max.y - 96.0),
                egui::vec2(dlg_w, 78.0),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(dlg_rect), |ui| {
                Frame::popup(ui.style())
                    .fill(Color32::from_rgba_unmultiplied(18, 24, 34, 244))
                    .stroke(Stroke::new(2.0, PATINA_BRONZE))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&speaker)
                                .strong()
                                .color(PATINA_BRONZE)
                                .size(15.5),
                        );
                        ui.label(RichText::new(&text).color(Color32::WHITE));
                    });
            });
        }
    }
}

// ---------------- Searchable Command Palette (Ctrl+P) ----------------

fn draw_command_palette(ctx: &egui::Context, studio: &mut StudioState) {
    if !studio.command_palette_open {
        return;
    }

    let mut chosen_action: Option<CommandAction> = None;
    let mut close_palette = false;

    egui::Window::new("Patina Studio Command Palette")
        .id(Id::unique("patina_cmd_palette"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 68.0])
        .fixed_size([500.0, 330.0])
        .show(ctx, |ui| {
            let edit_resp = ui.add(
                egui::TextEdit::singleline(&mut studio.command_palette_query)
                    .hint_text(
                        "Type a command, tool, or layer (e.g. 'play', 'isometric', 'save')...",
                    )
                    .desired_width(f32::INFINITY),
            );
            if studio.command_palette_just_opened {
                edit_resp.request_focus();
                studio.command_palette_just_opened = false;
            }
            if edit_resp.changed() {
                studio.command_palette_selected = 0;
            }

            let q = studio.command_palette_query.trim().to_ascii_lowercase();
            let matches: Vec<_> = STUDIO_COMMANDS
                .iter()
                .filter(|c| {
                    q.is_empty()
                        || c.label.to_ascii_lowercase().contains(&q)
                        || c.category.to_ascii_lowercase().contains(&q)
                        || c.shortcut.to_ascii_lowercase().contains(&q)
                })
                .collect();

            if !matches.is_empty() {
                studio.command_palette_selected =
                    studio.command_palette_selected.min(matches.len() - 1);
                if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
                    studio.command_palette_selected =
                        (studio.command_palette_selected + 1) % matches.len();
                } else if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
                    studio.command_palette_selected = studio
                        .command_palette_selected
                        .checked_sub(1)
                        .unwrap_or(matches.len() - 1);
                }
            }

            if edit_resp.has_focus()
                && ctx.input(|i| i.key_pressed(Key::Enter))
                && let Some(sel) = matches.get(studio.command_palette_selected)
            {
                chosen_action = Some(sel.action);
            }

            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for (idx, entry) in matches.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let label = format!("[{}]  {}", entry.category, entry.label);
                            if ui
                                .selectable_label(studio.command_palette_selected == idx, label)
                                .clicked()
                            {
                                chosen_action = Some(entry.action);
                            }
                            if !entry.shortcut.is_empty() {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.monospace(entry.shortcut);
                                });
                            }
                        });
                    }
                });

            ui.separator();
            if ui.button("Cancel (Esc)").clicked() {
                close_palette = true;
            }
        });

    if let Some(act) = chosen_action {
        studio.command_palette_open = false;
        studio.execute_command_action(act);
    } else if close_palette {
        studio.command_palette_open = false;
    }
}

// ---------------- Cancel-Safe & Dirty-Protected Modals ----------------

fn draw_active_modal(ctx: &egui::Context, studio: &mut StudioState) {
    let Some(modal_clone) = studio.modal.clone() else {
        return;
    };

    match modal_clone {
        StudioModal::UnsavedChangesPrompt { ref pending } => {
            let action_desc = match pending {
                PendingDestructiveAction::OpenSample => "opening Meadowbrook Sample",
                PendingDestructiveAction::NewScene { .. } => "creating a new scene",
                PendingDestructiveAction::OpenScene { .. } => "opening another scene file",
                PendingDestructiveAction::RecoverAutosave => "recovering the crash autosave",
                PendingDestructiveAction::CloseWindow => "closing Patina Studio",
            };
            egui::Window::new("Unsaved Changes")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .fixed_size([460.0, 190.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "`{}` has unsaved edits. Save before {action_desc}?",
                            studio.doc.name
                        ))
                        .strong(),
                    );
                    if let Some(ref err) = studio.last_error_banner {
                        ui.colored_label(ALERT_CORAL, err);
                    }
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        let save_btn = egui::Button::new(
                            RichText::new("Save & Continue")
                                .strong()
                                .color(Color32::from_rgb(10, 26, 20)),
                        )
                        .fill(PLAY_EMERALD);
                        if ui.add(save_btn).clicked() {
                            let _ = studio.confirm_save_and_continue();
                        }
                        if ui
                            .button(RichText::new("Discard Unsaved Changes").color(ALERT_CORAL))
                            .clicked()
                        {
                            let _ = studio.confirm_discard_and_continue();
                        }
                        if ui.button("Cancel (Keep Editing)").clicked() {
                            studio.cancel_modal();
                        }
                    });
                });
        }

        StudioModal::StartScreen => {
            egui::Window::new("Welcome to Patina Studio")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .fixed_size([460.0, 280.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new("Open a playable sample, paint tiles, place characters, and press Play.")
                            .color(PATINA_TEAL),
                    );
                    ui.add_space(8.0);
                    if ui
                        .button(
                            RichText::new("Open Meadowbrook Sample Scene (Recommended)").strong(),
                        )
                        .clicked()
                    {
                        studio.request_open_sample();
                    }
                    if ui.button("New Scene from Template...").clicked() {
                        studio.open_modal(StudioModal::NewScene {
                            name: "New Meadow".to_owned(),
                            tile_size: 64,
                        });
                    }
                    if ui.button("Open Existing *.scene.json...").clicked() {
                        studio.open_modal(StudioModal::OpenScene {
                            input_path: studio.scene_path.display().to_string(),
                        });
                    }
                    if studio.has_autosave_recovery()
                        && ui
                            .button(
                                RichText::new("Recover Unsaved Crash Autosave").color(WARN_AMBER),
                            )
                            .clicked()
                    {
                        let _ = studio.request_recover_autosave();
                    }
                    ui.add_space(12.0);
                    ui.separator();
                    if ui
                        .button("Cancel — Keep Current Authoring Scene (Esc)")
                        .clicked()
                    {
                        studio.cancel_modal();
                    }
                });
        }

        StudioModal::OpenScene { mut input_path } => {
            egui::Window::new("Open Scene (*.scene.json)")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .fixed_size([450.0, 195.0])
                .show(ctx, |ui| {
                    ui.label("Scene file path:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut input_path)
                                .desired_width(f32::INFINITY),
                        )
                        .changed()
                    {
                        studio.modal = Some(StudioModal::OpenScene {
                            input_path: input_path.clone(),
                        });
                    }

                    if let Ok(entries) = std::fs::read_dir("scenes") {
                        ui.add_space(4.0);
                        ui.label(RichText::new("Discovered scenes:").small());
                        for e in entries.flatten() {
                            let p = e.path();
                            if p.to_string_lossy().ends_with(".scene.json")
                                && ui.small_button(p.display().to_string()).clicked()
                            {
                                input_path = p.display().to_string();
                                studio.modal = Some(StudioModal::OpenScene {
                                    input_path: input_path.clone(),
                                });
                            }
                        }
                    }

                    if let Some(ref err) = studio.last_error_banner {
                        ui.colored_label(ALERT_CORAL, err);
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Open Scene").strong()).clicked() {
                            let _ = studio.request_open_scene(input_path.clone());
                        }
                        if ui.button("Cancel (Preserve Current Scene)").clicked() {
                            studio.cancel_modal();
                        }
                    });
                });
        }

        StudioModal::SaveSceneAs { mut input_path } => {
            egui::Window::new("Save Scene As (*.scene.json)")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .fixed_size([450.0, 175.0])
                .show(ctx, |ui| {
                    ui.label("Destination *.scene.json path:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut input_path)
                                .desired_width(f32::INFINITY),
                        )
                        .changed()
                    {
                        studio.modal = Some(StudioModal::SaveSceneAs {
                            input_path: input_path.clone(),
                        });
                    }
                    if let Some(ref err) = studio.last_error_banner {
                        ui.colored_label(ALERT_CORAL, err);
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Save Scene").strong()).clicked() {
                            let _ = studio.save_scene_to(std::path::Path::new(input_path.trim()));
                        }
                        if ui.button("Cancel").clicked() {
                            studio.cancel_modal();
                        }
                    });
                });
        }

        StudioModal::NewScene {
            mut name,
            mut tile_size,
        } => {
            egui::Window::new("New Scene from Template")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .fixed_size([410.0, 180.0])
                .show(ctx, |ui| {
                    ui.label("Scene title:");
                    let c1 = ui.text_edit_singleline(&mut name).changed();
                    ui.horizontal(|ui| {
                        ui.label("Logical Tile Size:");
                        let c2 = ui
                            .selectable_value(&mut tile_size, 32, "32 px (Set S)")
                            .changed();
                        let c3 = ui.selectable_value(&mut tile_size, 64, "64 px").changed();
                        if c1 || c2 || c3 {
                            studio.modal = Some(StudioModal::NewScene {
                                name: name.clone(),
                                tile_size,
                            });
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Create Scene").strong()).clicked() {
                            studio.request_new_scene(name, tile_size);
                        }
                        if ui.button("Cancel (Preserve Current Scene)").clicked() {
                            studio.cancel_modal();
                        }
                    });
                });
        }

        StudioModal::ControlsHelp => {
            egui::Window::new("Patina Studio Controls & Shortcuts")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .fixed_size([520.0, 360.0])
                .show(ctx, |ui| {
                    egui::Grid::new("controls_help_grid")
                        .num_columns(2)
                        .striped(true)
                        .spacing([18.0, 6.0])
                        .show(ui, |ui| {
                            for (keys, desc) in [
                                ("Middle-Drag / Space+Drag", "Pan Viewport camera"),
                                ("Mouse Wheel", "Zoom Viewport in crisp integer steps"),
                                (
                                    "Arrow Keys + Enter",
                                    "Move cell cursor & paint/place by keyboard",
                                ),
                                ("B / E / G", "Tile Brush / Eraser / Flood Fill"),
                                ("1 – 8", "Select Tile Palette swatch"),
                                (
                                    "Alt+1 / Alt+2 / Alt+3",
                                    "Switch Ground / Decor / Collision layer",
                                ),
                                ("V / W / Alt+S", "Select / Move entity / Toggle Grid Snap"),
                                (
                                    "I / F4 / F11",
                                    "Toggle Isometric / Simple-Advanced / Focus View",
                                ),
                                (
                                    "Ctrl+Z / Ctrl+Y / Ctrl+S",
                                    "Undo / Redo / Save *.scene.json",
                                ),
                                (
                                    "F5 / Esc / Ctrl+P",
                                    "Play-In-Editor / Stop / Command Palette",
                                ),
                            ] {
                                ui.monospace(RichText::new(keys).color(PATINA_TEAL));
                                ui.label(desc);
                                ui.end_row();
                            }
                        });
                    ui.add_space(10.0);
                    if ui.button("Close (Esc)").clicked() {
                        studio.cancel_modal();
                    }
                });
        }
    }
}
