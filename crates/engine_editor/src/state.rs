//! Headless-testable state machine for **Patina Studio** (`StudioState`), including:
//! - E1 authoring commands (`PaintTileCommand`, `PlaceEntityCommand`, `SetPropertyCommand`, `DeleteEntityCommand`)
//! - Bounded flood-fill, grid snapping, integer zoom & pan camera
//! - `EditorPlugin` (`S8`) & `StudioSceneValidator` (`S9` Problems panel)
//! - Cancel-safe modal workflows (`StartScreen`, `Open`, `Save As`, `New`, `ControlsHelp`)
//! - Isolated `PreviewSession` Play-In-Editor simulation (`F5` / `Esc`) with player walk & NPC patrol.

use std::collections::{BTreeMap, HashMap, VecDeque};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

use engine_core::{Entity, Transform};
use engine_ecs::Name;
use engine_scene::{
    ComponentRegistry, DeleteEntityCommand, PaintTileCommand, PlaceEntityCommand, PrefabRegistry,
    PreviewSession, ProblemSeverity, SceneDocument, SceneEntityId, SceneSdkError, SceneValidator,
    SetPropertyCommand, UndoStack, ValidationProblem, validate_scene,
};
use glam::{IVec2, Vec2};
use serde_json::{Value, json};

use crate::sample::{
    PlayerSpawn, SampleNpc, SampleProp, build_meadowbrook_sample_scene, register_studio_sample_pack,
};

/// Active viewport authoring tool (`EDITOR_DESIGN.md` Sec 2.2–2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioTool {
    /// Select entities (`V`).
    Select,
    /// Move selected entity with optional grid snap (`W`).
    Move,
    /// Paint selected tile onto active layer (`B`).
    Brush,
    /// Erase tiles to `0` on active layer (`E`).
    Eraser,
    /// Flood-fill contiguous matching tiles within a bounded region (`G`).
    Fill,
}

impl StudioTool {
    /// Short display title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Move => "Move",
            Self::Brush => "Brush",
            Self::Eraser => "Eraser",
            Self::Fill => "Fill",
        }
    }

    /// Single-key shortcut badge.
    pub const fn shortcut(self) -> &'static str {
        match self {
            Self::Select => "V",
            Self::Move => "W",
            Self::Brush => "B",
            Self::Eraser => "E",
            Self::Fill => "G",
        }
    }
}

/// Top-level Studio layout mode (`EDITOR_DESIGN.md` Sec 3 & `docs/studio-design/`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiMode {
    /// Streamlined 3-tab contextual workflow (`Tiles | Place | Inspector`) with one primary `Play` header action.
    Simple,
    /// Full docked desktop layout (`Asset Browser`, `Hierarchy`, `Viewport`, `Inspector`, `Bottom Dock`).
    Advanced,
}

/// Contextual side-panel tab in `UiMode::Simple` (`#185` / `T-25`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimpleTab {
    /// Paint terrain & decor tiles and manage layers.
    Tiles,
    /// Place & move prefabs and browse scene instances.
    Place,
    /// Inspect & tweak component properties.
    Inspector,
}

/// Active tab in the bottom dock (`UiMode::Advanced`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomTab {
    /// Tile Palette swatches.
    TilePalette,
    /// Scene validation diagnostics (`S9`).
    Problems,
    /// Undo/Redo command stack (`S7`).
    UndoHistory,
    /// Timestamped Studio & Play-In-Editor log.
    Console,
}

/// Visual colour scheme for Patina Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioTheme {
    /// Oxidized bronze, verdigris teal & deep slate dark theme.
    PatinaDark,
    /// Warm parchment & verdigris studio light theme.
    PatinaLight,
}

/// Destructive document replacement or exit gated behind Save / Discard / Cancel when `undo.is_dirty()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingDestructiveAction {
    /// Replace current scene with `"Meadowbrook Sample"`.
    OpenSample,
    /// Replace current scene with a blank template.
    NewScene {
        /// New scene name.
        name: String,
        /// Logical grid size (`32` or `64`).
        tile_size: u32,
    },
    /// Replace current scene by loading `path` from disk.
    OpenScene {
        /// Path to `*.scene.json`.
        path: String,
    },
    /// Replace current scene with crash-recovery `.autosave.json`.
    RecoverAutosave,
    /// Close the Patina Studio desktop window.
    CloseWindow,
}

/// Modal dialogs that preserve the in-memory authoring document when cancelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioModal {
    /// Welcome / Start Screen (`Open Sample`, `New Blank`, `Open File`, `Cancel`).
    StartScreen,
    /// Open an existing `*.scene.json` from disk.
    OpenScene {
        /// Editable file path text.
        input_path: String,
    },
    /// Save current scene to a chosen `*.scene.json` path.
    SaveSceneAs {
        /// Editable file path text.
        input_path: String,
    },
    /// Create a fresh blank template scene.
    NewScene {
        /// New scene display name.
        name: String,
        /// Logical grid size in pixels (`32` or `64`).
        tile_size: u32,
    },
    /// Unsaved changes guard (`Save`, `Discard`, `Cancel`) protecting dirty documents (`#166`).
    UnsavedChangesPrompt {
        /// Action executed only after `Save` succeeds or `Discard` is chosen.
        pending: PendingDestructiveAction,
    },
    /// Discoverable keyboard & mouse controls cheat-sheet (`F1`).
    ControlsHelp,
}

/// Tilemap & world projection mode (`Orthogonal` top-down 2D/2.5D vs `Isometric2to1` 2:1 diamond).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridProjection {
    /// Classic orthogonal top-down / 2.5D grid.
    Orthogonal,
    /// Classic 2:1 pixel-art diamond isometric projection (`iso_x = (gx - gy) * ts/2`, `iso_y = (gx + gy) * ts/4`).
    Isometric2to1,
}

/// Viewport 2D camera with integer zoom steps, HiDPI whole-pixel scaling, projection mode, and overlay toggles.
#[derive(Debug, Clone)]
pub struct ViewportCamera {
    /// Camera center in projected view-world pixels.
    pub center_world: Vec2,
    /// Active grid projection (`Orthogonal` or `Isometric2to1`).
    pub projection: GridProjection,
    /// Zoom step index into `ZOOM_SCALES` (`0 -> 50%`, `1 -> 100%`, `2 -> 200%`, `3 -> 300%`, `4 -> 400%`).
    pub zoom_index: usize,
    /// Display scale factor (`ctx.pixels_per_point()`, `1.0` in headless tests) for whole-pixel art scaling.
    pub pixels_per_point: f32,
    /// Draw logical tile grid lines.
    pub show_grid: bool,
    /// Draw translucent collision overlay tiles.
    pub show_collision: bool,
    /// Draw entity selection & bounding boxes.
    pub show_bounds: bool,
    /// Draw `640×360` HD-2D game camera frame (`art-2p5d-4k` v2).
    pub show_camera_frame: bool,
}

/// Supported pixel-clean logical zoom multipliers (`0.5x` overview + `1x..4x` integer pixel steps).
pub const ZOOM_SCALES: [f32; 5] = [0.5, 1.0, 2.0, 3.0, 4.0];

impl Default for ViewportCamera {
    fn default() -> Self {
        Self {
            center_world: Vec2::ZERO,
            projection: GridProjection::Orthogonal,
            zoom_index: 2, // 200% crisp pixel-art default on desktop (`map-workspace-dark`)
            pixels_per_point: 1.0,
            show_grid: true,
            show_collision: false,
            show_bounds: true,
            show_camera_frame: true,
        }
    }
}

impl ViewportCamera {
    /// Active logical zoom factor (`0.5`..=`4.0`).
    pub fn scale(&self) -> f32 {
        ZOOM_SCALES[self.zoom_index.min(ZOOM_SCALES.len() - 1)]
    }

    /// Physical pixels per art pixel on the offscreen render target (whole integer `>= 1.0` for `>= 100%` zoom).
    pub fn effective_px_scale(&self) -> f32 {
        let ppp = self.pixels_per_point.max(0.5);
        let logical = self.scale();
        if logical >= 1.0 {
            (logical * ppp).round().max(1.0)
        } else {
            (logical * ppp).max(0.5)
        }
    }

    /// Steps zoom in (`delta > 0`) or out (`delta < 0`) in discrete integer steps.
    pub fn step_zoom(&mut self, delta: i32) {
        if delta > 0 {
            self.zoom_index = (self.zoom_index + 1).min(ZOOM_SCALES.len() - 1);
        } else if delta < 0 {
            self.zoom_index = self.zoom_index.saturating_sub(1);
        }
    }

    /// Projects a logical world position `(gx * ts, gy * ts)` into 2D camera view-world coordinates.
    pub fn logical_to_view(&self, logical_pos: Vec2, tile_size: f32) -> Vec2 {
        match self.projection {
            GridProjection::Orthogonal => logical_pos,
            GridProjection::Isometric2to1 => {
                let ts = tile_size.max(1.0);
                let gx = logical_pos.x / ts;
                let gy = logical_pos.y / ts;
                Vec2::new((gx - gy) * (ts * 0.5), (gx + gy) * (ts * 0.25))
            }
        }
    }

    /// Unprojects a 2D camera view-world coordinate back into logical world space `(gx * ts, gy * ts)`.
    pub fn view_to_logical(&self, view_pos: Vec2, tile_size: f32) -> Vec2 {
        match self.projection {
            GridProjection::Orthogonal => view_pos,
            GridProjection::Isometric2to1 => {
                let ts = tile_size.max(1.0);
                let hw = ts * 0.5;
                let hh = ts * 0.25;
                let gx = 0.5 * (view_pos.x / hw + view_pos.y / hh);
                let gy = 0.5 * (view_pos.y / hh - view_pos.x / hw);
                Vec2::new(gx * ts, gy * ts)
            }
        }
    }

    /// Converts a viewport-local physical pixel coordinate `(px, py)` inside `(vp_w, vp_h)` to logical world space.
    pub fn screen_to_world(&self, local_px: Vec2, viewport_size: Vec2, tile_size: f32) -> Vec2 {
        let view_pos =
            self.center_world + (local_px - viewport_size * 0.5) / self.effective_px_scale();
        self.view_to_logical(view_pos, tile_size)
    }

    /// Converts a logical world-space coordinate to viewport-local physical pixel coordinates.
    pub fn world_to_screen(&self, logical_pos: Vec2, viewport_size: Vec2, tile_size: f32) -> Vec2 {
        let view_pos = self.logical_to_view(logical_pos, tile_size);
        (view_pos - self.center_world) * self.effective_px_scale() + viewport_size * 0.5
    }
}

/// Extension trait allowing games to register custom components, prefabs, and validators (`S8`).
pub trait EditorPlugin {
    /// Human-readable plugin name.
    fn name(&self) -> &str;
    /// Registers custom components, prefabs, or `SceneValidator`s into Patina Studio.
    fn build(&self, studio: &mut StudioState);
}

/// Built-in Studio validator checking spawn presence, map bounds, and NPC patrol sanity (`S9`).
#[derive(Debug, Default)]
pub struct StudioSceneValidator;

impl SceneValidator for StudioSceneValidator {
    fn validate(
        &self,
        doc: &SceneDocument,
        registry: &ComponentRegistry,
        prefabs: &PrefabRegistry,
        out: &mut Vec<ValidationProblem>,
    ) {
        let total_tiles: usize = doc
            .tile_layers
            .iter()
            .filter(|l| l.name != "Collision")
            .map(|l| l.painted_tile_count())
            .sum();
        if total_tiles == 0 {
            out.push(ValidationProblem {
                severity: ProblemSeverity::Warning,
                message: "No terrain tiles painted yet — select Brush (B) and paint on Ground."
                    .to_owned(),
                entity: None,
                asset_ref: None,
            });
        }

        let mut has_player_spawn = false;
        let max_bound = (doc.tile_size.max(1) as f32) * 32.0;

        for (&id, rec) in &doc.entities {
            let Ok(resolved) = rec.resolve_components(registry, prefabs) else {
                continue;
            };
            if resolved.contains_key("sample.player_spawn") {
                has_player_spawn = true;
            }

            let entity_label = resolved
                .get("engine.name")
                .and_then(|v| v.get("value"))
                .and_then(Value::as_str)
                .unwrap_or("Entity");

            if let Some(xy) = resolved
                .get("engine.transform")
                .and_then(|v| v.get("xy"))
                .and_then(Value::as_array)
            {
                let x = xy.first().and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let y = xy.get(1).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                if x.abs() > max_bound || y.abs() > max_bound {
                    out.push(ValidationProblem {
                        severity: ProblemSeverity::Warning,
                        message: format!(
                            "{entity_label} (#{}) is at ({x:.0}, {y:.0}), outside map bounds (±{max_bound:.0} px).",
                            id.0
                        ),
                        entity: Some(id),
                        asset_ref: None,
                    });
                }
            }

            if let Some(npc) = resolved.get("sample.npc") {
                let speed = npc.get("walk_speed").and_then(Value::as_f64).unwrap_or(2.0);
                let mode = npc
                    .get("patrol_mode")
                    .and_then(Value::as_str)
                    .unwrap_or("idle");
                let npc_name = npc
                    .get("display_name")
                    .and_then(Value::as_str)
                    .unwrap_or(entity_label);
                if mode != "idle" && speed <= 0.0001 {
                    out.push(ValidationProblem {
                        severity: ProblemSeverity::Warning,
                        message: format!(
                            "NPC '{npc_name}' (#{}) has Patrol Pattern '{mode}' but Walk Speed is 0.0.",
                            id.0
                        ),
                        entity: Some(id),
                        asset_ref: None,
                    });
                }
            }
        }

        if !has_player_spawn {
            out.push(ValidationProblem {
                severity: ProblemSeverity::Warning,
                message: "No 'Player Spawn' placed in scene — Play mode will spawn a temporary actor at (0, 0).".to_owned(),
                entity: None,
                asset_ref: Some("player.spawn".to_owned()),
            });
        }
    }
}

/// Interactive onboarding checklist tracking the E1 5-minute creator flow.
#[derive(Debug, Clone, Default)]
pub struct E1OnboardingProgress {
    /// Opened the sample scene.
    pub opened_sample: bool,
    /// Cumulative tiles painted in this session (`>= 5` completes step).
    pub tiles_painted: usize,
    /// Placed or moved an NPC/prefab.
    pub placed_or_moved_entity: bool,
    /// Edited a component field in the Inspector.
    pub edited_inspector: bool,
    /// Triggered Undo or Redo (`Ctrl+Z` / `Ctrl+Y`).
    pub used_undo_redo: bool,
    /// Saved the scene (`Ctrl+S`).
    pub saved_scene: bool,
    /// Ran Play-In-Editor (`F5`) and returned with Stop (`Esc`).
    pub played_and_stopped: bool,
}

impl E1OnboardingProgress {
    /// Count of completed E1 milestones out of `7`.
    pub fn completed_steps(&self) -> usize {
        usize::from(self.opened_sample)
            + usize::from(self.tiles_painted >= 5)
            + usize::from(self.placed_or_moved_entity)
            + usize::from(self.edited_inspector)
            + usize::from(self.used_undo_redo)
            + usize::from(self.saved_scene)
            + usize::from(self.played_and_stopped)
    }
}

/// Console log severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    /// Informational event.
    Info,
    /// Authoring or validation warning.
    Warn,
    /// Rejected edit or I/O error.
    Error,
}

/// Single entry in Patina Studio's Console panel.
#[derive(Debug, Clone)]
pub struct ConsoleEntry {
    /// Severity level.
    pub level: LogLevel,
    /// Human-readable message.
    pub text: String,
}

#[derive(Debug, Clone, Copy)]
struct NpcPatrolState {
    origin: Vec2,
    direction: f32,
}

/// Live Play-In-Editor runtime wrapping an isolated `PreviewSession` (`S4`).
pub struct LivePieRuntime {
    /// Isolated ECS `App` + `World` forked from `SceneDocument`.
    pub session: PreviewSession,
    /// Controlled player entity inside `session.world()`.
    pub player_entity: Entity,
    /// Per-NPC patrol origin & current direction (`+1.0` or `-1.0`).
    npc_patrols: HashMap<Entity, NpcPatrolState>,
    /// Authoring camera center saved at Play start and restored on Stop.
    pub saved_camera_center: Vec2,
    /// Authoring selection saved at Play start and restored on Stop.
    pub saved_selection: Option<SceneEntityId>,
    /// Authoring tool saved at Play start and restored on Stop (`T-28`).
    pub saved_tool: StudioTool,
    /// Authoring Simple-mode tab saved at Play start and restored on Stop (`T-28`).
    pub saved_simple_tab: SimpleTab,
    /// Elapsed preview simulation time in seconds.
    pub elapsed_secs: f32,
    /// Active proximity dialogue or sign caption `(speaker, text)`.
    pub active_interaction: Option<(String, String)>,
    /// Notice set if user clicks authoring tools while Play mode is running.
    pub discarded_edit_notice: Option<String>,
}

/// Searchable Command Palette action identifier (`Ctrl+P`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAction {
    OpenStartScreen,
    LoadSampleScene,
    NewBlankScene,
    OpenSceneModal,
    SaveScene,
    SaveSceneAsModal,
    Undo,
    Redo,
    SelectTool(StudioTool),
    SelectLayerGround,
    SelectLayerDecor,
    SelectLayerCollision,
    TogglePlayStop,
    ToggleUiMode,
    ToggleFocusView,
    ToggleProjection,
    ToggleTheme,
    ToggleGrid,
    ToggleCollisionOverlay,
    ToggleBounds,
    ToggleCameraFrame,
    ToggleSnapToGrid,
    ResetCameraView,
    ShowControlsHelp,
    DeleteSelectedEntity,
}

/// Metadata row displayed in the `Ctrl+P` Command Palette.
#[derive(Debug, Clone, Copy)]
pub struct CommandPaletteEntry {
    /// Action triggered on Enter/Click.
    pub action: CommandAction,
    /// Display title.
    pub label: &'static str,
    /// Grouping badge.
    pub category: &'static str,
    /// Visible keyboard shortcut hint.
    pub shortcut: &'static str,
}

/// Full list of discoverable studio commands in `Ctrl+P`.
pub static STUDIO_COMMANDS: &[CommandPaletteEntry] = &[
    CommandPaletteEntry {
        action: CommandAction::TogglePlayStop,
        label: "Play / Stop Scene in Viewport",
        category: "Preview",
        shortcut: "F5 / Esc",
    },
    CommandPaletteEntry {
        action: CommandAction::SaveScene,
        label: "Save Scene",
        category: "File",
        shortcut: "Ctrl+S",
    },
    CommandPaletteEntry {
        action: CommandAction::SaveSceneAsModal,
        label: "Save Scene As...",
        category: "File",
        shortcut: "Ctrl+Shift+S",
    },
    CommandPaletteEntry {
        action: CommandAction::OpenSceneModal,
        label: "Open Scene File...",
        category: "File",
        shortcut: "Ctrl+O",
    },
    CommandPaletteEntry {
        action: CommandAction::LoadSampleScene,
        label: "Open Meadowbrook Sample Scene",
        category: "File",
        shortcut: "",
    },
    CommandPaletteEntry {
        action: CommandAction::NewBlankScene,
        label: "New Scene from Template...",
        category: "File",
        shortcut: "Ctrl+N",
    },
    CommandPaletteEntry {
        action: CommandAction::OpenStartScreen,
        label: "Show Welcome / Start Screen",
        category: "Help",
        shortcut: "",
    },
    CommandPaletteEntry {
        action: CommandAction::ShowControlsHelp,
        label: "Controls & Shortcuts Guide",
        category: "Help",
        shortcut: "F1",
    },
    CommandPaletteEntry {
        action: CommandAction::Undo,
        label: "Undo Last Edit",
        category: "Edit",
        shortcut: "Ctrl+Z",
    },
    CommandPaletteEntry {
        action: CommandAction::Redo,
        label: "Redo Edit",
        category: "Edit",
        shortcut: "Ctrl+Y",
    },
    CommandPaletteEntry {
        action: CommandAction::DeleteSelectedEntity,
        label: "Delete Selected Entity",
        category: "Edit",
        shortcut: "Delete",
    },
    CommandPaletteEntry {
        action: CommandAction::SelectTool(StudioTool::Select),
        label: "Tool: Select Entity",
        category: "Tools",
        shortcut: "V",
    },
    CommandPaletteEntry {
        action: CommandAction::SelectTool(StudioTool::Move),
        label: "Tool: Move Entity",
        category: "Tools",
        shortcut: "W",
    },
    CommandPaletteEntry {
        action: CommandAction::SelectTool(StudioTool::Brush),
        label: "Tool: Tile Brush",
        category: "Tools",
        shortcut: "B",
    },
    CommandPaletteEntry {
        action: CommandAction::SelectTool(StudioTool::Eraser),
        label: "Tool: Tile Eraser",
        category: "Tools",
        shortcut: "E",
    },
    CommandPaletteEntry {
        action: CommandAction::SelectTool(StudioTool::Fill),
        label: "Tool: Tile Flood Fill",
        category: "Tools",
        shortcut: "G",
    },
    CommandPaletteEntry {
        action: CommandAction::SelectLayerGround,
        label: "Active Layer: Ground",
        category: "Layers",
        shortcut: "Alt+1",
    },
    CommandPaletteEntry {
        action: CommandAction::SelectLayerDecor,
        label: "Active Layer: Decor",
        category: "Layers",
        shortcut: "Alt+2",
    },
    CommandPaletteEntry {
        action: CommandAction::SelectLayerCollision,
        label: "Active Layer: Collision",
        category: "Layers",
        shortcut: "Alt+3",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleUiMode,
        label: "Switch Simple / Advanced Layout Mode",
        category: "View",
        shortcut: "F4",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleFocusView,
        label: "Focus Map View (Hide Side Docks)",
        category: "View",
        shortcut: "F11",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleProjection,
        label: "Switch Projection: Top down ↔ Diamond isometric",
        category: "View",
        shortcut: "I",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleTheme,
        label: "Switch Patina Dark / Light Theme",
        category: "View",
        shortcut: "",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleGrid,
        label: "Toggle Tile Grid Overlay",
        category: "View",
        shortcut: "H",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleCollisionOverlay,
        label: "Toggle Collision Layer Overlay",
        category: "View",
        shortcut: "C",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleBounds,
        label: "Toggle Entity Bounds",
        category: "View",
        shortcut: "",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleCameraFrame,
        label: "Toggle 640×360 Camera Frame",
        category: "View",
        shortcut: "",
    },
    CommandPaletteEntry {
        action: CommandAction::ToggleSnapToGrid,
        label: "Toggle Grid Snap on Place/Move",
        category: "Tools",
        shortcut: "Alt+S",
    },
    CommandPaletteEntry {
        action: CommandAction::ResetCameraView,
        label: "Reset Viewport Camera to Origin",
        category: "View",
        shortcut: "Home",
    },
];

/// Complete authoring, validation, and preview state for **Patina Studio**.
pub struct StudioState {
    /// Active authoring `SceneDocument` (`*.scene.json`).
    pub doc: SceneDocument,
    /// Stable string-slugged `ComponentRegistry`.
    pub registry: ComponentRegistry,
    /// Loaded `PrefabDocument` templates.
    pub prefabs: PrefabRegistry,
    /// Reversible command stack (`Ctrl+Z` / `Ctrl+Y`).
    pub undo: UndoStack,
    /// Registered custom `SceneValidator`s (`StudioSceneValidator` + plugin validators).
    validators: Vec<Box<dyn SceneValidator>>,
    /// Cached `ValidationProblem` diagnostics for the Problems badge & panel.
    pub problems: Vec<ValidationProblem>,
    /// Currently selected `SceneEntityId` in the Viewport / Hierarchy / Inspector.
    pub selected_entity: Option<SceneEntityId>,
    /// Active viewport pointer tool.
    pub active_tool: StudioTool,
    /// Active tile layer name (`"Ground"`, `"Decor"`, `"Collision"`).
    pub active_layer: String,
    /// Per-layer visibility toggles in the Viewport.
    pub layer_visibility: BTreeMap<String, bool>,
    /// Per-layer write-lock toggles preventing accidental edits (`studio-map-editor.md`).
    pub layer_locked: BTreeMap<String, bool>,
    /// Brush square cell footprint (`1`, `2`, or `3` for `1×1`, `2×2`, `3×3`).
    pub brush_footprint: u8,
    /// Selected tile ID (`1..=8`) in the Tile Palette.
    pub selected_tile_id: i32,
    /// Selected prefab ID (`"npc.villager"`, etc.) in the Asset/Prefab Browser.
    pub selected_prefab_id: String,
    /// Snap entity placement and dragging to `doc.tile_size`.
    pub snap_to_grid: bool,
    /// Simple (3-tab) or Advanced (docked panels) UI layout.
    pub ui_mode: UiMode,
    /// Active tab in `UiMode::Simple`.
    pub simple_tab: SimpleTab,
    /// Active tab in the bottom dock (`UiMode::Advanced`).
    pub bottom_tab: BottomTab,
    /// Active Studio colour theme.
    pub theme: StudioTheme,
    /// 2D viewport camera state.
    pub camera: ViewportCamera,
    /// Fit map bounds into the viewport automatically once the first desktop frame measures panel size.
    pub pending_fit_to_map: bool,
    /// Request restoring keyboard focus to the pre-Play widget on the frame after `Stop`.
    pub restore_focus_after_stop: bool,
    /// Target file path on desktop (`scenes/meadowbrook_sample.scene.json`).
    #[cfg(not(target_arch = "wasm32"))]
    pub scene_path: PathBuf,
    /// Accumulated dirty seconds toward the 60s crash-recovery autosave.
    pub autosave_timer_secs: f32,
    /// Optional modal dialog (closing via `cancel_modal` preserves `doc` & `undo`).
    pub modal: Option<StudioModal>,
    /// Whether the `Ctrl+P` searchable Command Palette is open.
    pub command_palette_open: bool,
    /// One-shot focus flag set ONLY on the frame Command Palette opens (`#195`).
    pub command_palette_just_opened: bool,
    /// Highlighted row index inside `Ctrl+P` Command Palette (`ArrowUp` / `ArrowDown`).
    pub command_palette_selected: usize,
    /// Search filter inside `Ctrl+P`.
    pub command_palette_query: String,
    /// Active Play-In-Editor session (`Some` while playing, `None` while editing).
    pub pie: Option<LivePieRuntime>,
    /// Monotonic counter generating unique drag/stroke coalescing IDs (`merge_with`).
    next_interaction_group: u64,
    /// Rolling Console entries.
    pub console: Vec<ConsoleEntry>,
    /// Latest validation/command error surfaced visibly in the Inspector & status bar.
    pub last_error_banner: Option<String>,
    /// Live E1 onboarding progress tracker.
    pub e1_progress: E1OnboardingProgress,
    /// Keyboard-navigable map cell cursor (`Arrow` keys + `Enter` to paint/place).
    pub cursor_tile: IVec2,
    /// Full-viewport Focus View toggle (`F11`) hiding side/bottom docks temporarily.
    pub focus_map_view: bool,
    /// Set to `true` when window close is confirmed (clean or after Save/Discard).
    pub should_exit_app: bool,
}

impl Default for StudioState {
    fn default() -> Self {
        Self::new_with_sample()
    }
}

impl StudioState {
    /// Creates a new `StudioState` initialized with engine defaults, the Studio sample pack,
    /// and the `"Meadowbrook Sample"` starter scene.
    pub fn new_with_sample() -> Self {
        let mut registry = ComponentRegistry::with_engine_defaults();
        let mut prefabs = PrefabRegistry::new();
        register_studio_sample_pack(&mut registry, &mut prefabs);

        let doc = build_meadowbrook_sample_scene(&registry, &prefabs);
        let first_npc = doc
            .entities
            .iter()
            .find(|(_, r)| r.prefab.as_deref() == Some("npc.ranger"))
            .map(|(&id, _)| id)
            .or_else(|| doc.entities.keys().next().copied());

        let mut layer_visibility = BTreeMap::new();
        let mut layer_locked = BTreeMap::new();
        for l in &doc.tile_layers {
            layer_visibility.insert(l.name.clone(), l.name != "Collision");
            layer_locked.insert(l.name.clone(), false);
        }

        let mut studio = Self {
            doc,
            registry,
            prefabs,
            undo: UndoStack::new(),
            validators: vec![Box::new(StudioSceneValidator)],
            problems: Vec::new(),
            selected_entity: first_npc,
            active_tool: StudioTool::Brush,
            active_layer: "Ground".to_owned(),
            layer_visibility,
            layer_locked,
            brush_footprint: 1,
            selected_tile_id: 3, // Dirt Path ready to paint out of the box
            selected_prefab_id: "npc.villager".to_owned(),
            snap_to_grid: true,
            ui_mode: UiMode::Simple, // Simple Mode by default; Advanced Dock opt-in (`#190`/`#195`)
            simple_tab: SimpleTab::Tiles,
            bottom_tab: BottomTab::TilePalette,
            theme: StudioTheme::PatinaDark,
            camera: ViewportCamera::default(),
            pending_fit_to_map: true,
            restore_focus_after_stop: false,
            #[cfg(not(target_arch = "wasm32"))]
            scene_path: PathBuf::from("scenes/meadowbrook_sample.scene.json"),
            autosave_timer_secs: 0.0,
            modal: None,
            command_palette_open: false,
            command_palette_just_opened: false,
            command_palette_selected: 0,
            command_palette_query: String::new(),
            pie: None,
            next_interaction_group: 1,
            console: Vec::new(),
            last_error_banner: None,
            e1_progress: E1OnboardingProgress {
                opened_sample: true,
                ..E1OnboardingProgress::default()
            },
            cursor_tile: IVec2::ZERO,
            focus_map_view: false,
            should_exit_app: false,
        };
        studio.refresh_validation();
        studio.log(
            LogLevel::Info,
            "Welcome to Patina Studio! Press F1 for Controls, Ctrl+P for Command Palette, or F5 to Play.",
        );
        studio
    }

    /// Registers a game-specific `EditorPlugin` (`S8`).
    pub fn register_plugin(&mut self, plugin: &dyn EditorPlugin) {
        plugin.build(self);
        self.refresh_validation();
        self.log(
            LogLevel::Info,
            format!("Registered editor plugin `{}`.", plugin.name()),
        );
    }

    /// Registers an additional `SceneValidator` (`S9`).
    pub fn add_validator(&mut self, validator: Box<dyn SceneValidator>) {
        self.validators.push(validator);
        self.refresh_validation();
    }

    /// Allocates a fresh interaction group ID for coalescing brush strokes or slider/move drags.
    pub fn allocate_interaction_group(&mut self) -> u64 {
        let id = self.next_interaction_group;
        self.next_interaction_group += 1;
        id
    }

    /// Appends a message to the Studio Console.
    pub fn log(&mut self, level: LogLevel, msg: impl Into<String>) {
        let text = msg.into();
        if self.console.len() >= 250 {
            self.console.remove(0);
        }
        self.console.push(ConsoleEntry { level, text });
    }

    /// Re-evaluates `BuiltInSceneValidator` + all registered `SceneValidator`s against `self.doc`.
    pub fn refresh_validation(&mut self) {
        let refs: Vec<&dyn SceneValidator> = self.validators.iter().map(AsRef::as_ref).collect();
        self.problems = validate_scene(&self.doc, &self.registry, &self.prefabs, &refs);
    }

    /// Window title reflecting Patina Studio branding, scene name, dirty marker, and Play state.
    pub fn window_title(&self) -> String {
        let dirty = if self.undo.is_dirty() { " •" } else { "" };
        let mode = if self.pie.is_some() { " [PLAYING]" } else { "" };
        format!("Patina Studio — {}{}{}", self.doc.name, dirty, mode)
    }

    /// Opens a modal dialog (can be cancelled safely via `cancel_modal`).
    pub fn open_modal(&mut self, modal: StudioModal) {
        self.modal = Some(modal);
    }

    /// Cancels any open modal dialog without modifying `doc`, `undo`, `selected_entity`, or `scene_path`.
    pub fn cancel_modal(&mut self) {
        if self.modal.take().is_some() {
            self.log(
                LogLevel::Info,
                "Dialog cancelled — authoring scene preserved.",
            );
        }
    }

    /// Requests opening the `"Meadowbrook Sample"` scene, prompting `Save / Discard / Cancel` if dirty (`#166`).
    pub fn request_open_sample(&mut self) {
        if self.undo.is_dirty() {
            self.modal = Some(StudioModal::UnsavedChangesPrompt {
                pending: PendingDestructiveAction::OpenSample,
            });
        } else {
            self.open_sample_scene();
        }
    }

    /// Requests creating a new template scene, prompting `Save / Discard / Cancel` if dirty (`#166`).
    pub fn request_new_scene(&mut self, name: impl Into<String>, tile_size: u32) {
        let name = name.into();
        if self.undo.is_dirty() {
            self.modal = Some(StudioModal::UnsavedChangesPrompt {
                pending: PendingDestructiveAction::NewScene { name, tile_size },
            });
        } else {
            self.new_blank_scene(name, tile_size);
        }
    }

    /// Requests opening an existing `*.scene.json`, prompting `Save / Discard / Cancel` if dirty (`#166`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn request_open_scene(&mut self, path: impl Into<String>) -> Result<(), SceneSdkError> {
        let path_str = path.into();
        if self.undo.is_dirty() {
            self.modal = Some(StudioModal::UnsavedChangesPrompt {
                pending: PendingDestructiveAction::OpenScene { path: path_str },
            });
            Ok(())
        } else {
            self.open_scene_from(Path::new(path_str.trim()))
        }
    }

    /// Requests recovering `.autosave.json`, prompting `Save / Discard / Cancel` if newer unsaved edits exist (`#195`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn request_recover_autosave(&mut self) -> Result<(), SceneSdkError> {
        if self.undo.is_dirty() {
            self.modal = Some(StudioModal::UnsavedChangesPrompt {
                pending: PendingDestructiveAction::RecoverAutosave,
            });
            Ok(())
        } else {
            self.recover_autosave()
        }
    }

    /// Guards window close (`WindowEvent::CloseRequested`): returns `true` immediately when clean,
    /// or opens `Save / Discard / Cancel` and returns `false` when unsaved edits exist.
    pub fn request_close_window(&mut self) -> bool {
        if self.undo.is_dirty() {
            self.modal = Some(StudioModal::UnsavedChangesPrompt {
                pending: PendingDestructiveAction::CloseWindow,
            });
            false
        } else {
            self.should_exit_app = true;
            true
        }
    }

    /// Executes `Save` inside `UnsavedChangesPrompt`.
    /// If saving fails, keeps the current document, selection, camera, and undo history intact (`#166`)!
    #[cfg(not(target_arch = "wasm32"))]
    pub fn confirm_save_and_continue(&mut self) -> Result<(), SceneSdkError> {
        let Some(StudioModal::UnsavedChangesPrompt { pending }) = self.modal.clone() else {
            return Ok(());
        };
        if pending == PendingDestructiveAction::RecoverAutosave {
            let recovered = self.read_recovery()?;
            // Both revisions must survive a crash between saving this work and adopting recovery.
            if let Err(err) = self.doc.write_snapshot_to(&self.scene_path) {
                let msg = format!("Failed to save `{}`: {err}", self.scene_path.display());
                self.last_error_banner = Some(msg.clone());
                self.log(LogLevel::Error, msg);
                return Err(err);
            }
            self.e1_progress.saved_scene = true;
            self.install_recovery(recovered);
            return Ok(());
        }
        if let Err(err) = self.save_scene() {
            let msg = format!(
                "Save failed (`{}`): {err} — current scene and undo history preserved.",
                self.scene_path.display()
            );
            self.last_error_banner = Some(msg.clone());
            self.log(LogLevel::Error, msg);
            // Keep UnsavedChangesPrompt or close modal? Keep document & undo intact so user can Save As or retry!
            self.modal = Some(StudioModal::UnsavedChangesPrompt { pending });
            return Err(err);
        }
        self.execute_pending_destructive_action(pending)
    }

    /// Executes `Discard` inside `UnsavedChangesPrompt`, replacing/closing without saving.
    pub fn confirm_discard_and_continue(&mut self) -> Result<(), SceneSdkError> {
        let Some(StudioModal::UnsavedChangesPrompt { pending }) = self.modal.clone() else {
            return Ok(());
        };
        self.execute_pending_destructive_action(pending)?;
        self.modal = None;
        Ok(())
    }

    fn execute_pending_destructive_action(
        &mut self,
        pending: PendingDestructiveAction,
    ) -> Result<(), SceneSdkError> {
        match pending {
            PendingDestructiveAction::OpenSample => {
                self.open_sample_scene();
                Ok(())
            }
            PendingDestructiveAction::NewScene { name, tile_size } => {
                self.new_blank_scene(name, tile_size);
                Ok(())
            }
            PendingDestructiveAction::OpenScene { path } => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.open_scene_from(Path::new(path.trim()))
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = path;
                    Ok(())
                }
            }
            PendingDestructiveAction::RecoverAutosave => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.recover_autosave()
                }
                #[cfg(target_arch = "wasm32")]
                {
                    Ok(())
                }
            }
            PendingDestructiveAction::CloseWindow => {
                self.modal = None;
                self.should_exit_app = true;
                Ok(())
            }
        }
    }

    /// Moves the keyboard map cell cursor by `delta` tiles, panning smoothly only when approaching view edges.
    pub fn move_cursor_tile(&mut self, delta: IVec2) {
        self.cursor_tile += delta;
        let ts = self.doc.tile_size.max(1) as f32;
        let logical = Vec2::new(
            self.cursor_tile.x as f32 * ts,
            self.cursor_tile.y as f32 * ts,
        );
        let view_pos = self.camera.logical_to_view(logical, ts);
        let diff = view_pos - self.camera.center_world;
        if diff.x.abs() > ts * 8.0 || diff.y.abs() > ts * 4.5 {
            self.camera.center_world = view_pos;
        }
    }

    /// Applies the active map tool (`Brush`, `Eraser`, `Fill`, or `Place` prefab) at `self.cursor_tile` via keyboard.
    pub fn apply_keyboard_map_action(&mut self) -> Result<(), SceneSdkError> {
        let ts = self.doc.tile_size.max(1) as f32;
        let world_pos = Vec2::new(
            self.cursor_tile.x as f32 * ts,
            self.cursor_tile.y as f32 * ts,
        );
        match self.active_tool {
            StudioTool::Brush => self.paint_tile_at(self.cursor_tile, None),
            StudioTool::Eraser => self.erase_tile_at(self.cursor_tile, None),
            StudioTool::Fill => self.flood_fill_at(self.cursor_tile).map(|_| ()),
            StudioTool::Select | StudioTool::Move => {
                if let Some(hit) = self.pick_entity_at(world_pos + Vec2::splat(ts * 0.5)) {
                    self.selected_entity = Some(hit);
                    Ok(())
                } else {
                    let pid = self.selected_prefab_id.clone();
                    self.place_prefab_at(&pid, world_pos).map(|_| ())
                }
            }
        }
    }

    /// Resets `doc` to the `"Meadowbrook Sample"` starter scene (use `request_open_sample` from UI to guard dirty edits).
    pub fn open_sample_scene(&mut self) {
        if self.pie.is_some() {
            self.stop_play();
        }
        self.doc = build_meadowbrook_sample_scene(&self.registry, &self.prefabs);
        self.sync_layer_visibility();
        self.undo = UndoStack::new();
        self.selected_entity = self.doc.entities.keys().nth(1).copied();
        self.camera.center_world = Vec2::ZERO;
        self.pending_fit_to_map = true;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.scene_path = PathBuf::from("scenes/meadowbrook_sample.scene.json");
        }
        self.modal = None;
        self.last_error_banner = None;
        self.e1_progress.opened_sample = true;
        self.refresh_validation();
        self.log(LogLevel::Info, "Loaded 'Meadowbrook Sample' starter scene.");
    }

    /// Replaces `doc` with a clean blank template scene.
    pub fn new_blank_scene(&mut self, name: impl Into<String>, tile_size: u32) {
        if self.pie.is_some() {
            self.stop_play();
        }
        let name = name.into();
        let clean_name = if name.trim().is_empty() {
            "Untitled Scene".to_owned()
        } else {
            name.trim().to_owned()
        };
        self.doc = SceneDocument::new_template(clean_name.clone(), tile_size.clamp(16, 256));
        // Spawn a default player spawn so a blank template is playable immediately.
        let mut spawn = PlaceEntityCommand::from_prefab("player.spawn", [0.0, 0.0]);
        let _ = engine_scene::EditorCommand::apply(
            &mut spawn,
            &mut self.doc,
            &self.registry,
            &self.prefabs,
        );
        self.sync_layer_visibility();
        self.undo = UndoStack::new();
        self.selected_entity = self.doc.entities.keys().next().copied();
        self.camera.center_world = Vec2::ZERO;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let slug: String = clean_name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '_'
                    }
                })
                .collect();
            self.scene_path = PathBuf::from(format!("scenes/{slug}.scene.json"));
        }
        self.modal = None;
        self.last_error_banner = None;
        self.refresh_validation();
        self.log(
            LogLevel::Info,
            format!("Created new template scene '{clean_name}' ({tile_size}px grid)."),
        );
    }

    fn sync_layer_visibility(&mut self) {
        self.layer_visibility.clear();
        self.layer_locked.clear();
        for l in &self.doc.tile_layers {
            self.layer_visibility
                .insert(l.name.clone(), l.name != "Collision");
            self.layer_locked.insert(l.name.clone(), false);
        }
    }

    /// Computes painted map bounds `(min_cell, max_cell_inclusive)` across all layers (falls back to `20×12` around origin).
    pub fn painted_map_tile_bounds(&self) -> (IVec2, IVec2) {
        let mut min_c = IVec2::new(i32::MAX, i32::MAX);
        let mut max_c = IVec2::new(i32::MIN, i32::MIN);
        let mut any = false;
        for layer in &self.doc.tile_layers {
            for (key, chunk) in &layer.chunks {
                let Some((cx_s, cy_s)) = key.split_once(',') else {
                    continue;
                };
                let (Ok(cx), Ok(cy)) = (cx_s.parse::<i32>(), cy_s.parse::<i32>()) else {
                    continue;
                };
                for (idx, &tid) in chunk.iter().enumerate() {
                    if tid != 0 {
                        let lx = (idx % 16) as i32;
                        let ly = (idx / 16) as i32;
                        let cell = IVec2::new(cx * 16 + lx, cy * 16 + ly);
                        min_c = min_c.min(cell);
                        max_c = max_c.max(cell);
                        any = true;
                    }
                }
            }
        }
        if any {
            (min_c, max_c)
        } else {
            (IVec2::new(-10, -6), IVec2::new(9, 5))
        }
    }

    /// Centers `camera` on the painted map and chooses the largest whole-pixel zoom that fits inside `viewport_logical_size`.
    pub fn fit_camera_to_map(&mut self, viewport_logical_size: Vec2) {
        let ts = self.doc.tile_size.max(1) as f32;
        let (min_c, max_c) = self.painted_map_tile_bounds();
        let min_w = Vec2::new(min_c.x as f32 * ts, min_c.y as f32 * ts);
        let max_w = Vec2::new((max_c.x + 1) as f32 * ts, (max_c.y + 1) as f32 * ts);
        let logical_center = (min_w + max_w) * 0.5;
        self.camera.center_world = self.camera.logical_to_view(logical_center, ts);

        let map_size = (max_w - min_w).max(Vec2::splat(ts * 4.0));
        let projected_size = match self.camera.projection {
            GridProjection::Orthogonal => map_size,
            GridProjection::Isometric2to1 => Vec2::new(
                (map_size.x + map_size.y) * 0.5,
                (map_size.x + map_size.y) * 0.28,
            ),
        };
        let usable = viewport_logical_size * 0.94;
        let mut best_idx = 0usize;
        for (idx, &scale) in ZOOM_SCALES.iter().enumerate() {
            if projected_size.x * scale <= usable.x && projected_size.y * scale <= usable.y {
                best_idx = idx;
            }
        }
        self.camera.zoom_index = best_idx;
        self.pending_fit_to_map = false;
    }

    fn guard_layer_writable(&mut self, layer_name: &str) -> Result<(), SceneSdkError> {
        if self.layer_locked.get(layer_name).copied().unwrap_or(false) {
            let msg = format!(
                "Layer '{layer_name}' is locked — unlock it in the Layers panel before painting."
            );
            self.last_error_banner = Some(msg.clone());
            self.log(LogLevel::Warn, msg.clone());
            return Err(SceneSdkError::Io(msg));
        }
        Ok(())
    }

    fn guard_not_playing(&mut self, action_desc: &str) -> Result<(), SceneSdkError> {
        if let Some(pie) = &mut self.pie {
            let msg = format!(
                "Play Mode Active — '{action_desc}' ignored so authoring scene stays untouched (press Esc or Stop to edit)."
            );
            pie.discarded_edit_notice = Some(msg.clone());
            self.log(LogLevel::Warn, msg.clone());
            return Err(SceneSdkError::Io(msg));
        }
        Ok(())
    }

    /// Converts world-space coordinates to tile grid coordinates `(tx, ty)`.
    pub fn world_to_tile(&self, world_pos: Vec2) -> IVec2 {
        let ts = self.doc.tile_size.max(1) as f32;
        IVec2::new(
            (world_pos.x / ts).floor() as i32,
            (world_pos.y / ts).floor() as i32,
        )
    }

    /// Snaps `world_pos` to the center/top-left grid alignment when `self.snap_to_grid` is enabled.
    pub fn snap_world_pos(&self, world_pos: Vec2) -> Vec2 {
        if !self.snap_to_grid {
            return Vec2::new(world_pos.x.round(), world_pos.y.round());
        }
        let ts = self.doc.tile_size.max(1) as f32;
        Vec2::new(
            (world_pos.x / ts).floor() * ts,
            (world_pos.y / ts).floor() * ts,
        )
    }

    /// Paints `self.selected_tile_id` at `coord` (using `self.brush_footprint`) on `self.active_layer` through `UndoStack`.
    pub fn paint_tile_at(
        &mut self,
        coord: IVec2,
        stroke_group: Option<u64>,
    ) -> Result<(), SceneSdkError> {
        let layer_name = self.active_layer.clone();
        let fp = i32::from(self.brush_footprint.clamp(1, 3));
        if fp == 1 {
            return self.paint_specific_tile_at(
                &layer_name,
                coord,
                self.selected_tile_id,
                stroke_group,
            );
        }
        self.guard_not_playing("Paint Tile")?;
        self.guard_layer_writable(&layer_name)?;
        let Some(layer) = self.doc.layer(&layer_name) else {
            return Err(SceneSdkError::UnknownLayer(layer_name));
        };
        let half = fp / 2;
        let mut edits = Vec::new();
        for dy in 0..fp {
            for dx in 0..fp {
                let c = IVec2::new(coord.x + dx - half, coord.y + dy - half);
                if layer.get_tile(c) != self.selected_tile_id {
                    edits.push((c, self.selected_tile_id));
                }
            }
        }
        if edits.is_empty() {
            return Ok(());
        }
        let n = edits.len();
        let cmd = PaintTileCommand::batch(layer_name, edits, stroke_group);
        self.undo
            .execute(&mut self.doc, &self.registry, &self.prefabs, cmd)?;
        if self.selected_tile_id != 0 {
            self.e1_progress.tiles_painted += n;
        }
        self.last_error_banner = None;
        self.refresh_validation();
        Ok(())
    }

    /// Paints `tile_id` on `layer_name` at `coord` through `UndoStack`.
    pub fn paint_specific_tile_at(
        &mut self,
        layer_name: &str,
        coord: IVec2,
        tile_id: i32,
        stroke_group: Option<u64>,
    ) -> Result<(), SceneSdkError> {
        self.guard_not_playing("Paint Tile")?;
        self.guard_layer_writable(layer_name)?;
        let existing = self
            .doc
            .layer(layer_name)
            .map(|l| l.get_tile(coord))
            .unwrap_or(0);
        if existing == tile_id {
            return Ok(());
        }
        let cmd = PaintTileCommand::single(layer_name.to_owned(), coord, tile_id, stroke_group);
        self.undo
            .execute(&mut self.doc, &self.registry, &self.prefabs, cmd)?;
        if tile_id != 0 {
            self.e1_progress.tiles_painted += 1;
        }
        self.last_error_banner = None;
        self.refresh_validation();
        Ok(())
    }

    /// Erases the tile (`0`) at `coord` on `self.active_layer` through `UndoStack`.
    pub fn erase_tile_at(
        &mut self,
        coord: IVec2,
        stroke_group: Option<u64>,
    ) -> Result<(), SceneSdkError> {
        self.paint_specific_tile_at(&self.active_layer.clone(), coord, 0, stroke_group)
    }

    /// Bounded 4-neighbour flood fill (`±16` tile radius cap around `start_coord`) via `PaintTileCommand::batch`.
    pub fn flood_fill_at(&mut self, start_coord: IVec2) -> Result<usize, SceneSdkError> {
        self.guard_not_playing("Flood Fill")?;
        let layer_name = self.active_layer.clone();
        self.guard_layer_writable(&layer_name)?;
        let fill_id = self.selected_tile_id;
        let Some(layer) = self.doc.layer(&layer_name) else {
            return Err(SceneSdkError::UnknownLayer(layer_name));
        };
        let target_id = layer.get_tile(start_coord);
        if target_id == fill_id {
            return Ok(0);
        }

        let min_c = start_coord - IVec2::splat(15);
        let max_c = start_coord + IVec2::splat(16);
        let mut visited = std::collections::HashSet::new();
        let mut queue = VecDeque::new();
        let mut edits = Vec::new();

        visited.insert(start_coord);
        queue.push_back(start_coord);

        while let Some(c) = queue.pop_front() {
            if layer.get_tile(c) != target_id {
                continue;
            }
            edits.push((c, fill_id));
            for delta in [
                IVec2::new(1, 0),
                IVec2::new(-1, 0),
                IVec2::new(0, 1),
                IVec2::new(0, -1),
            ] {
                let n = c + delta;
                if n.x >= min_c.x
                    && n.x <= max_c.x
                    && n.y >= min_c.y
                    && n.y <= max_c.y
                    && visited.insert(n)
                {
                    queue.push_back(n);
                }
            }
        }

        if edits.is_empty() {
            return Ok(0);
        }
        let count = edits.len();
        let cmd = PaintTileCommand::batch(layer_name.clone(), edits, None);
        self.undo
            .execute(&mut self.doc, &self.registry, &self.prefabs, cmd)?;
        self.e1_progress.tiles_painted += count;
        self.last_error_banner = None;
        self.refresh_validation();
        self.log(
            LogLevel::Info,
            format!("Flood-filled {count} tiles on '{layer_name}'."),
        );
        Ok(count)
    }

    /// Places an instance of `prefab_id` at `world_pos` (grid-snapped if `snap_to_grid`), selects it,
    /// and records the reversible `PlaceEntityCommand` on `UndoStack`.
    pub fn place_prefab_at(
        &mut self,
        prefab_id: &str,
        world_pos: Vec2,
    ) -> Result<SceneEntityId, SceneSdkError> {
        self.guard_not_playing("Place Prefab")?;
        let snapped = self.snap_world_pos(world_pos);
        let mut cmd = PlaceEntityCommand::from_prefab(prefab_id, [snapped.x, snapped.y]);
        // Probe apply + undo once to obtain the deterministic SceneEntityId before handing ownership to UndoStack.
        engine_scene::EditorCommand::apply(&mut cmd, &mut self.doc, &self.registry, &self.prefabs)?;
        let id = cmd
            .entity_id()
            .expect("PlaceEntityCommand assigns entity_id");
        engine_scene::EditorCommand::undo(&mut cmd, &mut self.doc, &self.registry, &self.prefabs)?;
        self.undo
            .execute(&mut self.doc, &self.registry, &self.prefabs, cmd)?;

        self.selected_entity = Some(id);
        self.e1_progress.placed_or_moved_entity = true;
        self.last_error_banner = None;
        self.refresh_validation();
        self.log(
            LogLevel::Info,
            format!(
                "Placed prefab `{prefab_id}` as entity #{} at ({:.0}, {:.0}).",
                id.0, snapped.x, snapped.y
            ),
        );
        Ok(id)
    }

    /// Moves `entity_id` to `world_pos` (grid-snapped if `snap_to_grid`), coalescing drag frames via `drag_group`.
    pub fn move_entity_to(
        &mut self,
        entity_id: SceneEntityId,
        world_pos: Vec2,
        drag_group: Option<u64>,
    ) -> Result<(), SceneSdkError> {
        self.guard_not_playing("Move Entity")?;
        let snapped = self.snap_world_pos(world_pos);
        let cmd = SetPropertyCommand::new(
            entity_id,
            "engine.transform",
            "xy",
            json!([snapped.x, snapped.y]),
            drag_group,
        );
        self.undo
            .execute(&mut self.doc, &self.registry, &self.prefabs, cmd)?;
        self.e1_progress.placed_or_moved_entity = true;
        self.last_error_banner = None;
        self.refresh_validation();
        Ok(())
    }

    /// Edits `(component_id, field_name)` on `entity_id` via `SetPropertyCommand` (`UndoStack` + validation).
    pub fn set_entity_property(
        &mut self,
        entity_id: SceneEntityId,
        component_id: &str,
        field_name: &str,
        new_value: Value,
        drag_group: Option<u64>,
    ) -> Result<(), SceneSdkError> {
        self.guard_not_playing("Edit Property")?;
        let cmd =
            SetPropertyCommand::new(entity_id, component_id, field_name, new_value, drag_group);
        match self
            .undo
            .execute(&mut self.doc, &self.registry, &self.prefabs, cmd)
        {
            Ok(()) => {
                self.e1_progress.edited_inspector = true;
                self.last_error_banner = None;
                self.refresh_validation();
                Ok(())
            }
            Err(err) => {
                let msg = err.to_string();
                self.last_error_banner = Some(msg.clone());
                self.log(LogLevel::Error, format!("Rejected invalid edit: {msg}"));
                Err(err)
            }
        }
    }

    /// Resets `(component_id, field_name)` on `entity_id` to its prefab default (or `FieldSpec::default_value`).
    pub fn reset_property_to_default(
        &mut self,
        entity_id: SceneEntityId,
        component_id: &str,
        field_name: &str,
    ) -> Result<(), SceneSdkError> {
        let prefab_default = self
            .doc
            .entity(entity_id)
            .and_then(|r| r.prefab.as_deref())
            .and_then(|pid| self.prefabs.get(pid))
            .and_then(|p| p.components.get(component_id))
            .and_then(|c| c.get(field_name))
            .cloned();

        let fallback = self
            .registry
            .get(component_id)
            .and_then(|d| d.field(field_name))
            .map(|f| (f.default_value)())
            .ok_or_else(|| SceneSdkError::UnknownField {
                component: component_id.to_owned(),
                field: field_name.to_owned(),
            })?;

        let target_val = prefab_default.unwrap_or(fallback);
        self.set_entity_property(entity_id, component_id, field_name, target_val, None)
    }

    /// Deletes the currently selected entity through `DeleteEntityCommand`.
    pub fn delete_selected_entity(&mut self) -> Result<Option<SceneEntityId>, SceneSdkError> {
        self.guard_not_playing("Delete Entity")?;
        let Some(id) = self.selected_entity else {
            return Ok(None);
        };
        let cmd = DeleteEntityCommand::new(id);
        self.undo
            .execute(&mut self.doc, &self.registry, &self.prefabs, cmd)?;
        self.selected_entity = None;
        self.refresh_validation();
        self.log(LogLevel::Info, format!("Deleted entity #{}.", id.0));
        Ok(Some(id))
    }

    /// Hit-tests entities in `self.doc` near `world_pos` (within `0.75 * tile_size` around entity tile box).
    pub fn pick_entity_at(&self, world_pos: Vec2) -> Option<SceneEntityId> {
        let ts = self.doc.tile_size.max(1) as f32;
        let mut best: Option<(SceneEntityId, f32)> = None;
        for (&id, rec) in &self.doc.entities {
            let Ok(resolved) = rec.resolve_components(&self.registry, &self.prefabs) else {
                continue;
            };
            let pos = extract_xy(&resolved);
            let center = pos + Vec2::splat(ts * 0.5);
            let dist = center.distance(world_pos);
            if dist <= ts * 0.72 && best.is_none_or(|(_, b)| dist < b) {
                best = Some((id, dist));
            }
        }
        best.map(|(id, _)| id)
    }

    /// Undoes the latest command (`Ctrl+Z`).
    pub fn undo(&mut self) -> Result<Option<String>, SceneSdkError> {
        self.guard_not_playing("Undo")?;
        let res = self
            .undo
            .undo(&mut self.doc, &self.registry, &self.prefabs)?;
        if let Some(ref label) = res {
            if let Some(sel) = self.selected_entity
                && !self.doc.entities.contains_key(&sel)
            {
                self.selected_entity = None;
            }
            self.e1_progress.used_undo_redo = true;
            self.last_error_banner = None;
            self.refresh_validation();
            self.log(LogLevel::Info, format!("Undo: {label}"));
        }
        Ok(res)
    }

    /// Redoes the latest undone command (`Ctrl+Y`).
    pub fn redo(&mut self) -> Result<Option<String>, SceneSdkError> {
        self.guard_not_playing("Redo")?;
        let res = self
            .undo
            .redo(&mut self.doc, &self.registry, &self.prefabs)?;
        if let Some(ref label) = res {
            self.e1_progress.used_undo_redo = true;
            self.last_error_banner = None;
            self.refresh_validation();
            self.log(LogLevel::Info, format!("Redo: {label}"));
        }
        Ok(res)
    }

    /// Saves `self.doc` to `self.scene_path` (`Ctrl+S`), marking `UndoStack` clean.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_scene(&mut self) -> Result<PathBuf, SceneSdkError> {
        let path = self.scene_path.clone();
        self.save_scene_to(&path)?;
        Ok(path)
    }

    /// Saves `self.doc` to `path` (`*.scene.json`), clearing `.autosave.json` and marking `UndoStack` clean.
    /// On failure, surfaces `last_error_banner` and keeps any open `SaveSceneAs` modal open (`#195`)!
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_scene_to(&mut self, path: &Path) -> Result<(), SceneSdkError> {
        if let Err(err) = self.doc.save_to_path(path) {
            let msg = format!("Failed to save `{}`: {err}", path.display());
            self.last_error_banner = Some(msg.clone());
            self.log(LogLevel::Error, msg);
            return Err(err);
        }
        self.scene_path = path.to_path_buf();
        self.undo.mark_saved();
        self.autosave_timer_secs = 0.0;
        self.modal = None;
        self.last_error_banner = None;
        self.e1_progress.saved_scene = true;
        self.log(
            LogLevel::Info,
            format!("Saved scene to `{}`.", path.display()),
        );
        Ok(())
    }

    /// Loads a `SceneDocument` from `path`, replacing the active scene only if parsing succeeds!
    /// On failure, preserves the existing authoring `SceneDocument` untouched.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_scene_from(&mut self, path: &Path) -> Result<(), SceneSdkError> {
        let loaded = match SceneDocument::load_from_path(path) {
            Ok(d) => d,
            Err(err) => {
                let msg = format!("Failed to open `{}`: {err}", path.display());
                self.last_error_banner = Some(msg.clone());
                self.log(LogLevel::Error, msg);
                return Err(err);
            }
        };
        if self.pie.is_some() {
            self.stop_play();
        }
        self.doc = loaded;
        self.sync_layer_visibility();
        self.scene_path = path.to_path_buf();
        self.undo = UndoStack::new();
        self.selected_entity = self.doc.entities.keys().next().copied();
        self.modal = None;
        self.last_error_banner = None;
        self.refresh_validation();
        self.log(
            LogLevel::Info,
            format!("Opened scene `{}`.", path.display()),
        );
        Ok(())
    }

    /// Checks whether a crash-recovery `.autosave.json` exists for `self.scene_path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn has_autosave_recovery(&self) -> bool {
        engine_scene::document::autosave_path_for(&self.scene_path).exists()
    }

    /// Recovers the `<scene>.autosave.json` sidecar into `self.doc` as dirty unsaved state.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn recover_autosave(&mut self) -> Result<(), SceneSdkError> {
        let recovered = self.read_recovery()?;
        self.install_recovery(recovered);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read_recovery(&mut self) -> Result<SceneDocument, SceneSdkError> {
        let autosave = engine_scene::document::autosave_path_for(&self.scene_path);
        SceneDocument::load_from_path(&autosave).inspect_err(|err| {
            let message = format!("Failed to recover `{}`: {err}", autosave.display());
            self.last_error_banner = Some(message.clone());
            self.log(LogLevel::Error, message);
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn install_recovery(&mut self, recovered: SceneDocument) {
        if self.pie.is_some() {
            self.stop_play();
        }
        self.doc = recovered;
        self.sync_layer_visibility();
        self.undo = UndoStack::default(); // default has saved_depth = None -> marked dirty!
        self.selected_entity = self
            .selected_entity
            .filter(|id| self.doc.entities.contains_key(id))
            .or_else(|| self.doc.entities.keys().next().copied());
        self.autosave_timer_secs = 0.0;
        self.last_error_banner = None;
        self.modal = None;
        self.refresh_validation();
        self.log(
            LogLevel::Info,
            format!(
                "Recovered unsaved changes for `{}`.",
                self.scene_path.display()
            ),
        );
    }

    /// Advances the 60-second background autosave timer while unsaved edits exist.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn tick_autosave(&mut self, dt_secs: f32) {
        if !self.undo.is_dirty()
            || self.pie.is_some()
            || matches!(
                self.modal,
                Some(StudioModal::UnsavedChangesPrompt {
                    pending: PendingDestructiveAction::RecoverAutosave
                })
            )
        {
            self.autosave_timer_secs = 0.0;
            return;
        }
        self.autosave_timer_secs += dt_secs.max(0.0);
        if self.autosave_timer_secs >= 60.0 {
            self.autosave_timer_secs = 0.0;
            match self.doc.write_autosave(&self.scene_path) {
                Ok(p) => self.log(
                    LogLevel::Info,
                    format!("Autosaved recovery snapshot to `{}`.", p.display()),
                ),
                Err(e) => self.log(LogLevel::Warn, format!("Autosave skipped: {e}")),
            }
        }
    }

    /// Selects and centers the viewport camera on the entity referenced by `problems[index]`.
    pub fn focus_problem(&mut self, index: usize) {
        let Some(problem) = self.problems.get(index).cloned() else {
            return;
        };
        if let Some(id) = problem.entity
            && let Some(rec) = self.doc.entity(id)
        {
            self.selected_entity = Some(id);
            if let Ok(resolved) = rec.resolve_components(&self.registry, &self.prefabs) {
                let ts = self.doc.tile_size.max(1) as f32;
                self.camera.center_world = self.camera.logical_to_view(extract_xy(&resolved), ts);
            }
            self.simple_tab = SimpleTab::Inspector;
        }
    }

    // ---------------- Play-In-Editor (F5 / Stop Esc) ----------------

    /// Forks an isolated `PreviewSession` from the current unsaved `self.doc` (`F5` / `▶ Play`).
    pub fn start_play(&mut self) -> Result<u64, SceneSdkError> {
        if let Some(existing) = &self.pie {
            return Ok(existing.session.fork_duration_us);
        }
        let mut session = PreviewSession::start(&self.doc, &self.registry, &self.prefabs)?;
        let fork_us = session.fork_duration_us;

        let saved_camera_center = self.camera.center_world;
        let saved_selection = self.selected_entity;
        let saved_tool = self.active_tool;
        let saved_simple_tab = self.simple_tab;

        // Locate PlayerSpawn entity in preview World, or spawn a temporary preview actor at (0, 0).
        let found_player = session
            .world()
            .query::<(Entity, &Transform, &PlayerSpawn)>()
            .iter()
            .next()
            .map(|(e, tf, _sp)| (e, tf.position.truncate()));

        let ts = self.doc.tile_size.max(1) as f32;
        let player_entity = match found_player {
            Some((e, pos)) => {
                self.camera.center_world = self.camera.logical_to_view(pos, ts);
                e
            }
            None => {
                let e = session.world_mut().spawn((
                    Name("Preview Explorer".to_owned()),
                    Transform::from_xy(0.0, 0.0),
                    PlayerSpawn::default(),
                ));
                self.camera.center_world = Vec2::ZERO;
                e
            }
        };

        let mut npc_patrols = HashMap::new();
        for (e, tf, _npc) in session
            .world()
            .query::<(Entity, &Transform, &SampleNpc)>()
            .iter()
        {
            npc_patrols.insert(
                e,
                NpcPatrolState {
                    origin: tf.position.truncate(),
                    direction: 1.0,
                },
            );
        }

        self.pie = Some(LivePieRuntime {
            session,
            player_entity,
            npc_patrols,
            saved_camera_center,
            saved_selection,
            saved_tool,
            saved_simple_tab,
            elapsed_secs: 0.0,
            active_interaction: None,
            discarded_edit_notice: None,
        });
        self.log(
            LogLevel::Info,
            format!("Play-In-Editor started in {fork_us} µs (WASD / Arrows to walk, Esc to Stop)."),
        );
        Ok(fork_us)
    }

    /// Steps the isolated Play-In-Editor world by `dt_secs` with normalized/raw `move_input` (`WASD`/Arrows).
    /// Never mutates `self.doc`!
    pub fn step_play(&mut self, dt_secs: f32, move_input: Vec2) {
        let ts = self.doc.tile_size.max(1) as f32;
        // Pre-borrow collision layer immutably from authoring doc (tiles are static in E1).
        let collision_layer = self.doc.layer("Collision");

        let Some(pie) = &mut self.pie else {
            return;
        };
        let dt = dt_secs.clamp(0.0, 0.1);
        pie.elapsed_secs += dt;

        // Gather solid prop positions inside the preview world.
        let mut solid_props = Vec::new();
        let mut sign_captions: Vec<(Vec2, String, String)> = Vec::new();
        for (e, tf, prop) in pie
            .session
            .world()
            .query::<(Entity, &Transform, &SampleProp)>()
            .iter()
        {
            let pos = tf.position.truncate();
            if prop.solid {
                solid_props.push(pos);
            }
            if !prop.caption.is_empty() {
                let label = pie
                    .session
                    .world()
                    .get::<&Name>(e)
                    .map(|n| n.0.clone())
                    .unwrap_or_else(|_| "Sign".to_owned());
                sign_captions.push((pos, label, prop.caption.clone()));
            }
        }

        // 1. Step NPC patrols in preview World.
        let mut npc_updates: Vec<(Entity, Vec2, String, String)> = Vec::new();
        for (e, tf, npc) in pie
            .session
            .world()
            .query::<(Entity, &Transform, &SampleNpc)>()
            .iter()
        {
            let mut pos = tf.position.truncate();
            if let Some(st) = pie.npc_patrols.get_mut(&e) {
                let span_px = (npc.patrol_span_tiles.max(1) as f32) * ts;
                let speed_px = npc.walk_speed.max(0.0) * ts;
                match npc.patrol_mode.as_str() {
                    "ping_pong" if speed_px > 0.0 => {
                        pos.x += st.direction * speed_px * dt;
                        if pos.x > st.origin.x + span_px {
                            pos.x = st.origin.x + span_px;
                            st.direction = -1.0;
                        } else if pos.x < st.origin.x - span_px {
                            pos.x = st.origin.x - span_px;
                            st.direction = 1.0;
                        }
                    }
                    "loop" if speed_px > 0.0 => {
                        pos.x += speed_px * dt;
                        if pos.x > st.origin.x + span_px {
                            pos.x = st.origin.x - span_px;
                        }
                    }
                    _ => {}
                }
            }
            npc_updates.push((e, pos, npc.display_name.clone(), npc.greeting.clone()));
        }
        for (e, new_pos, _, _) in &npc_updates {
            if let Ok(mut tf) = pie.session.world().get::<&mut Transform>(*e) {
                tf.position.x = new_pos.x;
                tf.position.y = new_pos.y;
            }
        }

        // 2. Step Player movement with tile & prop collision resolution.
        let player_speed_tiles = pie
            .session
            .world()
            .get::<&PlayerSpawn>(pie.player_entity)
            .map(|p| p.move_speed)
            .unwrap_or(4.5);
        let dir = if move_input.length_squared() > 1.0 {
            move_input.normalize()
        } else {
            move_input
        };

        let mut player_pos = pie
            .session
            .world()
            .get::<&Transform>(pie.player_entity)
            .map(|t| t.position.truncate())
            .unwrap_or(Vec2::ZERO);

        let is_blocked = |candidate: Vec2| -> bool {
            let center = candidate + Vec2::splat(ts * 0.5);
            if let Some(col) = collision_layer {
                let tc = IVec2::new(
                    (center.x / ts).floor() as i32,
                    (center.y / ts).floor() as i32,
                );
                if col.get_tile(tc) != 0 {
                    return true;
                }
            }
            solid_props
                .iter()
                .any(|&p| (p + Vec2::splat(ts * 0.5)).distance(center) < ts * 0.62)
        };

        if dir.length_squared() > 0.0001 {
            let step = dir * (player_speed_tiles * ts * dt);
            let try_x = Vec2::new(player_pos.x + step.x, player_pos.y);
            if !is_blocked(try_x) {
                player_pos.x = try_x.x;
            }
            let try_y = Vec2::new(player_pos.x, player_pos.y + step.y);
            if !is_blocked(try_y) {
                player_pos.y = try_y.y;
            }
            if let Ok(mut tf) = pie.session.world().get::<&mut Transform>(pie.player_entity) {
                tf.position.x = player_pos.x;
                tf.position.y = player_pos.y;
            }
        }

        // Smooth camera follow during Play mode (projected into Ortho or Isometric view space)!
        let follow_alpha = (dt * 8.0).clamp(0.0, 1.0);
        let target_view = self.camera.logical_to_view(player_pos, ts);
        self.camera.center_world = self.camera.center_world.lerp(target_view, follow_alpha);

        // 3. Check proximity to NPCs and Signposts for live speech bubble!
        let mut nearest_msg: Option<(f32, String, String)> = None;
        for (_, npc_pos, name, greeting) in &npc_updates {
            let d = npc_pos.distance(player_pos);
            if d <= ts * 1.65 && nearest_msg.as_ref().is_none_or(|(best, _, _)| d < *best) {
                nearest_msg = Some((d, name.clone(), greeting.clone()));
            }
        }
        for (sign_pos, label, caption) in &sign_captions {
            let d = sign_pos.distance(player_pos);
            if d <= ts * 1.45 && nearest_msg.as_ref().is_none_or(|(best, _, _)| d < *best) {
                nearest_msg = Some((d, label.clone(), caption.clone()));
            }
        }
        pie.active_interaction = nearest_msg.map(|(_, who, text)| (who, text));
    }

    /// Stops Play-In-Editor (`Esc` / `Stop`), discarding all temporary runtime state and
    /// restoring `self.doc`, `self.camera.center_world`, `self.selected_entity`, `self.active_tool`,
    /// `self.simple_tab`, and keyboard focus intact (`T-28`).
    pub fn stop_play(&mut self) {
        if let Some(pie) = self.pie.take() {
            self.camera.center_world = pie.saved_camera_center;
            self.selected_entity = pie.saved_selection;
            self.active_tool = pie.saved_tool;
            self.simple_tab = pie.saved_simple_tab;
            self.restore_focus_after_stop = true;
            pie.session.stop();
            self.e1_progress.played_and_stopped = true;
            self.log(
                LogLevel::Info,
                "Stopped Play-In-Editor — authoring scene, tool, camera, selection, and focus restored.",
            );
        }
    }

    /// Executes a `CommandAction` selected from the `Ctrl+P` Command Palette or menu bar.
    pub fn execute_command_action(&mut self, action: CommandAction) {
        match action {
            CommandAction::OpenStartScreen => self.open_modal(StudioModal::StartScreen),
            CommandAction::LoadSampleScene => self.request_open_sample(),
            CommandAction::NewBlankScene => self.open_modal(StudioModal::NewScene {
                name: "New Meadow".to_owned(),
                tile_size: 32,
            }),
            CommandAction::OpenSceneModal => {
                #[cfg(not(target_arch = "wasm32"))]
                let default_path = self.scene_path.display().to_string();
                #[cfg(target_arch = "wasm32")]
                let default_path = "scenes/meadowbrook_sample.scene.json".to_owned();
                self.open_modal(StudioModal::OpenScene {
                    input_path: default_path,
                });
            }
            CommandAction::SaveScene =>
            {
                #[cfg(not(target_arch = "wasm32"))]
                if let Err(e) = self.save_scene() {
                    self.last_error_banner = Some(e.to_string());
                }
            }
            CommandAction::SaveSceneAsModal => {
                #[cfg(not(target_arch = "wasm32"))]
                let default_path = self.scene_path.display().to_string();
                #[cfg(target_arch = "wasm32")]
                let default_path = "scenes/meadowbrook_sample.scene.json".to_owned();
                self.open_modal(StudioModal::SaveSceneAs {
                    input_path: default_path,
                });
            }
            CommandAction::Undo => {
                let _ = self.undo();
            }
            CommandAction::Redo => {
                let _ = self.redo();
            }
            CommandAction::SelectTool(t) => {
                self.active_tool = t;
            }
            CommandAction::SelectLayerGround => self.active_layer = "Ground".to_owned(),
            CommandAction::SelectLayerDecor => self.active_layer = "Decor".to_owned(),
            CommandAction::SelectLayerCollision => self.active_layer = "Collision".to_owned(),
            CommandAction::TogglePlayStop => {
                if self.pie.is_some() {
                    self.stop_play();
                } else if let Err(e) = self.start_play() {
                    self.last_error_banner = Some(e.to_string());
                }
            }
            CommandAction::ToggleUiMode => {
                self.ui_mode = match self.ui_mode {
                    UiMode::Simple => UiMode::Advanced,
                    UiMode::Advanced => UiMode::Simple,
                };
            }
            CommandAction::ToggleFocusView => {
                self.focus_map_view = !self.focus_map_view;
            }
            CommandAction::ToggleProjection => {
                let ts = self.doc.tile_size.max(1) as f32;
                let logical_center = self.camera.view_to_logical(self.camera.center_world, ts);
                self.camera.projection = match self.camera.projection {
                    GridProjection::Orthogonal => GridProjection::Isometric2to1,
                    GridProjection::Isometric2to1 => GridProjection::Orthogonal,
                };
                self.camera.center_world = self.camera.logical_to_view(logical_center, ts);
            }
            CommandAction::ToggleTheme => {
                self.theme = match self.theme {
                    StudioTheme::PatinaDark => StudioTheme::PatinaLight,
                    StudioTheme::PatinaLight => StudioTheme::PatinaDark,
                };
            }
            CommandAction::ToggleGrid => self.camera.show_grid = !self.camera.show_grid,
            CommandAction::ToggleCollisionOverlay => {
                self.camera.show_collision = !self.camera.show_collision;
            }
            CommandAction::ToggleBounds => self.camera.show_bounds = !self.camera.show_bounds,
            CommandAction::ToggleCameraFrame => {
                self.camera.show_camera_frame = !self.camera.show_camera_frame;
            }
            CommandAction::ToggleSnapToGrid => self.snap_to_grid = !self.snap_to_grid,
            CommandAction::ResetCameraView => {
                self.camera.center_world = Vec2::ZERO;
                self.pending_fit_to_map = true;
            }
            CommandAction::ShowControlsHelp => self.open_modal(StudioModal::ControlsHelp),
            CommandAction::DeleteSelectedEntity => {
                let _ = self.delete_selected_entity();
            }
        }
    }

    /// Populates an E1 showcase state on top of the sample scene (paints a 5-tile dirt spur,
    /// places a Town Villager NPC, customizes name `"Bram"` and `walk_speed = 3.5` in the Inspector,
    /// exercises Undo + Redo, and selects `"Rowan"` / `"Bram"`).
    pub fn apply_e1_demo_showcase(&mut self) {
        let stroke = self.allocate_interaction_group();
        for y in 0..=2 {
            let _ = self.paint_specific_tile_at("Ground", IVec2::new(-1, y), 3, Some(stroke));
        }
        for x in -1..=0 {
            let _ = self.paint_specific_tile_at("Ground", IVec2::new(x, 0), 3, Some(stroke));
        }
        if let Ok(npc_id) = self.place_prefab_at("npc.villager", Vec2::new(0.0, 32.0)) {
            let _ = self.set_entity_property(
                npc_id,
                "engine.name",
                "value",
                json!("Villager Bram"),
                None,
            );
            let _ =
                self.set_entity_property(npc_id, "sample.npc", "display_name", json!("Bram"), None);
            let _ = self.set_entity_property(npc_id, "sample.npc", "walk_speed", json!(3.5), None);
            let _ = self.undo();
            let _ = self.redo();
            self.selected_entity = Some(npc_id);
        }
    }
}

/// Extracts `[x, y]` world position from a resolved component map.
pub fn extract_xy(resolved: &BTreeMap<String, Value>) -> Vec2 {
    resolved
        .get("engine.transform")
        .and_then(|v| v.get("xy"))
        .and_then(Value::as_array)
        .map(|a| {
            Vec2::new(
                a.first().and_then(Value::as_f64).unwrap_or(0.0) as f32,
                a.get(1).and_then(Value::as_f64).unwrap_or(0.0) as f32,
            )
        })
        .unwrap_or(Vec2::ZERO)
}
