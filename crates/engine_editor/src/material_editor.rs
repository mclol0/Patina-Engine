//! Material files remain independent undoable documents when switching between effects.
use crate::StudioState;
use engine_scene::{
    SceneEntityId,
    command_bus::{SceneEdit, SceneTransaction},
    material::{
        COMPONENT, MaterialDef, Parameter, Stage, TILE_FILTER,
        project::{MaterialEdit, ProjectMaterial, discover},
    },
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const POST_TEMPLATE: &str = "{\n  \"id\": \"effect\",\n  \"shader\": \"effect.wgsl\",\n  \"stage\": \"post_fog\",\n  \"blend\": \"replace\",\n  \"vertex_hook\": false,\n  \"uniforms\": []\n}";
const SURFACE_TEMPLATE: &str = "{\n  \"id\": \"surface_effect\",\n  \"shader\": \"surface.wgsl\",\n  \"stage\": \"surface\",\n  \"blend\": \"replace\",\n  \"vertex_hook\": false,\n  \"uniforms\": []\n}";

#[derive(Default)]
pub(super) struct MaterialEditor {
    pub open: bool,
    root: Option<PathBuf>,
    paths: Vec<String>,
    target: String,
    selected: String,
    documents: BTreeMap<(PathBuf, String), Draft>,
    status: String,
}
struct Draft {
    doc: ProjectMaterial,
    text: String,
    edited: bool,
    source: Result<Option<String>, String>,
}
impl MaterialEditor {
    /// Material files with edits not yet saved: unapplied text or applied revisions.
    pub(super) fn unsaved(&self) -> Vec<String> {
        self.documents
            .iter()
            .filter(|(_, d)| d.edited || d.doc.dirty())
            .map(|((_, rel), _)| rel.clone())
            .collect()
    }
    /// Save every material with unsaved edits; stops at the first that fails.
    pub(super) fn save_unsaved(&mut self) -> Result<(), String> {
        for ((_, rel), draft) in &mut self.documents {
            if draft.edited || draft.doc.dirty() {
                draft.save().map_err(|e| format!("{rel}: {e}"))?;
            }
        }
        Ok(())
    }
    /// Drop unsaved edits; the files on disk are unchanged and reopen as saved.
    pub(super) fn discard_unsaved(&mut self) {
        self.documents.retain(|_, d| !(d.edited || d.doc.dirty()));
    }
}
impl Draft {
    fn reset(&mut self) {
        self.text = self
            .doc
            .definition()
            .and_then(|d| serde_json::to_string_pretty(d).ok())
            .unwrap_or_else(|| POST_TEMPLATE.into());
        self.source = self.doc.source();
        self.edited = false;
    }
    fn load_template(&mut self, template: &str) {
        self.text = template.to_owned();
        self.edited = true;
    }
    fn save(&mut self) -> Result<(), String> {
        if self.edited || (self.doc.definition().is_none() && self.doc.revision() == 0) {
            self.apply(false)?;
        }
        self.doc.save(self.doc.revision())
    }
    fn apply(&mut self, preview: bool) -> Result<(), String> {
        let definition = serde_json::from_str(&self.text).map_err(|e| e.to_string())?;
        self.doc.edit(
            self.doc.revision(),
            MaterialEdit::Replace { definition },
            preview,
        )?;
        if !preview {
            self.reset();
        }
        Ok(())
    }
}

fn default_overrides_json(def: &MaterialDef) -> Value {
    let mut map = Map::new();
    for u in &def.uniforms {
        let val = match u.default {
            Parameter::Float(v) => json!(v),
            Parameter::Vec2(v) => json!(v),
            Parameter::Vec4(v) => json!(v),
        };
        map.insert(u.name.clone(), val);
    }
    Value::Object(map)
}

fn format_parameter(param: Parameter) -> String {
    match param {
        Parameter::Float(v) => format!("f32({v})"),
        Parameter::Vec2([x, y]) => format!("vec2({x}, {y})"),
        Parameter::Vec4([x, y, z, w]) => format!("vec4({x}, {y}, {z}, {w})"),
    }
}

fn assign_material_to_entity(
    studio: &mut StudioState,
    id: SceneEntityId,
    material_path: &str,
    def: &MaterialDef,
    populate_defaults: bool,
    attach_tile_filter: bool,
) -> Result<String, String> {
    let mut edits = vec![SceneEdit::Set {
        entity: id,
        component: COMPONENT.to_owned(),
        field: "material".to_owned(),
        value: json!(material_path),
    }];
    if populate_defaults && !def.uniforms.is_empty() {
        edits.push(SceneEdit::Set {
            entity: id,
            component: COMPONENT.to_owned(),
            field: "overrides".to_owned(),
            value: default_overrides_json(def),
        });
    }
    if attach_tile_filter && def.stage == Stage::Surface {
        edits.push(SceneEdit::Set {
            entity: id,
            component: TILE_FILTER.to_owned(),
            field: "tile_id".to_owned(),
            value: json!(-1),
        });
    }
    let tx = SceneTransaction {
        expected_revision: studio.undo.revision(),
        label: "Assign 2D material",
        edits: &edits,
    };
    tx.run(
        &mut studio.doc,
        &mut studio.undo,
        &studio.registry,
        &studio.prefabs,
        false,
    )
    .map_err(|e| e.to_string())?;
    studio.e1_progress.edited_inspector = true;
    studio.last_error_banner = None;
    studio.refresh_validation();
    Ok(format!("Assigned {material_path} to entity {}.", id.0))
}

impl MaterialEditor {
    pub fn show(&mut self, ctx: &egui::Context, studio: &mut StudioState) {
        if !self.open {
            return;
        }
        let root = studio.files.project_root.clone().unwrap_or_else(|| {
            crate::script_workspace::ScriptWorkspaceState::project_root_for_scene(
                &studio.scene_path,
            )
        });
        if self.root.as_ref() != Some(&root) {
            self.root = Some(root.clone());
            self.selected.clear();
            self.target.clear();
            self.refresh(&root);
        }
        let mut visible = true;
        egui::Window::new("2D materials")
            .open(&mut visible)
            .default_width(640.)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("material_files")
                        .selected_text("Project assets")
                        .show_ui(ui, |ui| {
                            for path in &self.paths {
                                if ui.selectable_label(self.selected == *path, path).clicked() {
                                    self.target = path.clone();
                                }
                            }
                        });
                    if ui.button("Refresh list").clicked() {
                        self.refresh(&root);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Asset path");
                    ui.text_edit_singleline(&mut self.target);
                    if ui.button("Open / create").clicked() {
                        let key = (root.clone(), self.target.clone());
                        let result = match self.documents.entry(key) {
                            std::collections::btree_map::Entry::Occupied(_) => Ok(()),
                            std::collections::btree_map::Entry::Vacant(slot) => {
                                ProjectMaterial::open(&root, &self.target).map(|doc| {
                                    let mut draft = Draft {
                                        doc,
                                        text: String::new(),
                                        edited: false,
                                        source: Ok(None),
                                    };
                                    draft.reset();
                                    slot.insert(draft);
                                })
                            }
                        };
                        match result {
                            Ok(()) => {
                                self.selected.clone_from(&self.target);
                                self.status.clear();
                            }
                            Err(e) => self.status = e,
                        }
                    }
                });
                if let Some(draft) = self
                    .documents
                    .get_mut(&(root.clone(), self.selected.clone()))
                {
                    ui.heading(&self.selected);
                    ui.label(format!(
                        "Revision {} · {}",
                        draft.doc.revision(),
                        if draft.doc.dirty() {
                            "Unsaved"
                        } else {
                            "Saved"
                        }
                    ));
                    if let Some(def) = draft.doc.definition() {
                        let stage_label = match def.stage {
                            Stage::Surface => "Sprite / tile surface",
                            Stage::PostLights => "Post (lights)",
                            Stage::PostContactShadows => "Post (contact shadows)",
                            Stage::PostBloom => "Post (bloom)",
                            Stage::PostDepthOfField => "Post (depth of field)",
                            Stage::PostFog => "Post (fog)",
                        };
                        ui.small(format!(
                            "Stage: {stage_label} · Blend: {:?} · Vertex hook: {} · Uniforms: {} · Textures: {}",
                            def.blend,
                            if def.vertex_hook { "yes" } else { "no" },
                            def.uniforms.len(),
                            def.textures.len()
                        ));
                        if !def.uniforms.is_empty() {
                            let summary: Vec<String> = def
                                .uniforms
                                .iter()
                                .map(|u| format!("{} = {}", u.name, format_parameter(u.default)))
                                .collect();
                            ui.small(format!("Defaults: {}", summary.join(", ")));
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("Surface template").clicked() {
                            draft.load_template(SURFACE_TEMPLATE);
                            self.status =
                                "Loaded sprite/tile surface material template.".to_owned();
                        }
                        if ui.small_button("Post template").clicked() {
                            draft.load_template(POST_TEMPLATE);
                            self.status = "Loaded post-process material template.".to_owned();
                        }
                    });
                    draft.edited |= ui
                        .add(
                            egui::TextEdit::multiline(&mut draft.text)
                                .code_editor()
                                .desired_rows(12)
                                .desired_width(f32::INFINITY),
                        )
                        .changed();
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Validate").clicked() {
                            self.status = draft
                                .apply(true)
                                .map(|()| "WGSL validated for WebGPU and WebGL2.".into())
                                .unwrap_or_else(|e| e);
                        }
                        if ui.button("Apply").clicked() {
                            self.status = draft.apply(false).err().unwrap_or_default();
                        }
                        for (label, redo) in [("Undo", false), ("Redo", true)] {
                            if ui.button(label).clicked() {
                                match draft.doc.history(draft.doc.revision(), redo) {
                                    Ok(()) => {
                                        draft.reset();
                                        self.status.clear()
                                    }
                                    Err(e) => self.status = e,
                                }
                            }
                        }
                        if ui.button("Save material").clicked() {
                            self.status = draft
                                .save()
                                .map(|()| "Material saved.".into())
                                .unwrap_or_else(|e| e);
                        }
                        let can_assign = !draft.doc.dirty()
                            && draft.doc.definition().is_some()
                            && studio.pie.is_none();
                        if let Some(id) = studio.selected_entity {
                            if ui
                                .add_enabled(can_assign, egui::Button::new("Assign to selected entity"))
                                .clicked()
                                && let Some(def) = draft.doc.definition().cloned()
                            {
                                self.status = assign_material_to_entity(
                                    studio,
                                    id,
                                    &self.selected,
                                    &def,
                                    false,
                                    false,
                                )
                                .unwrap_or_else(|e| e);
                            }
                            if let Some(def) = draft.doc.definition().cloned() {
                                if !def.uniforms.is_empty()
                                    && ui
                                        .add_enabled(
                                            can_assign,
                                            egui::Button::new("Assign + default overrides"),
                                        )
                                        .clicked()
                                {
                                    self.status = assign_material_to_entity(
                                        studio,
                                        id,
                                        &self.selected,
                                        &def,
                                        true,
                                        false,
                                    )
                                    .unwrap_or_else(|e| e);
                                }
                                if def.stage == Stage::Surface
                                    && ui
                                        .add_enabled(
                                            can_assign,
                                            egui::Button::new("Assign + tile surface filter"),
                                        )
                                        .clicked()
                                {
                                    self.status = assign_material_to_entity(
                                        studio,
                                        id,
                                        &self.selected,
                                        &def,
                                        !def.uniforms.is_empty(),
                                        true,
                                    )
                                    .unwrap_or_else(|e| e);
                                }
                            }
                        }
                    });
                    ui.collapsing("WGSL source", |ui| match &draft.source {
                        Ok(Some(source)) => {
                            ui.monospace(source);
                        }
                        Ok(None) => {
                            ui.label("Apply a definition to view its shader.");
                        }
                        Err(e) => {
                            ui.colored_label(ui.visuals().error_fg_color, e);
                        }
                    });
                }
                if !self.status.is_empty() {
                    ui.label(&self.status);
                }
            });
        self.open = visible;
    }
    fn refresh(&mut self, root: &Path) {
        match discover(root) {
            Ok(paths) => {
                self.paths = paths;
                self.status.clear();
            }
            Err(e) => {
                self.paths.clear();
                self.status = e;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsaved_material_blocks_closing_until_the_prompt_saves_it() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("water.wgsl"),
            include_str!("../../../testdata/materials/water.wgsl"),
        )
        .unwrap();
        let root = temp.path().to_path_buf();
        let mut ui = crate::ui::StudioUiInteraction::new();
        ui.materials.documents.insert(
            (root.clone(), "river.material.json".to_owned()),
            Draft {
                doc: ProjectMaterial::open(&root, "river.material.json").unwrap(),
                text: include_str!("../../../testdata/materials/water.material.json").into(),
                edited: true,
                source: Ok(None),
            },
        );
        let mut studio = crate::StudioState::new_with_sample();
        studio.ui_unsaved_drafts = ui.unsaved_drafts();
        assert_eq!(studio.ui_unsaved_drafts, ["river.material.json"]);
        assert!(!studio.request_close_window(), "closing asks first");
        ui.save_unsaved_drafts(&mut studio).unwrap();
        assert!(root.join("river.material.json").is_file());
        assert!(studio.ui_unsaved_drafts.is_empty());
        studio.modal = None;
        assert!(studio.request_close_window());

        // Applied but unsaved revisions count too, and Discard drops them without writing.
        let draft = ui
            .materials
            .documents
            .get_mut(&(root.clone(), "river.material.json".to_owned()))
            .unwrap();
        std::fs::copy(root.join("water.wgsl"), root.join("lake.wgsl")).unwrap();
        draft.text = draft.text.replace("water", "lake");
        draft.apply(false).unwrap();
        draft.edited = false;
        assert_eq!(ui.unsaved_drafts(), ["river.material.json"]);
        let saved = std::fs::read_to_string(root.join("river.material.json")).unwrap();
        ui.discard_unsaved_drafts(&mut studio);
        assert!(studio.ui_unsaved_drafts.is_empty());
        assert_eq!(
            std::fs::read_to_string(root.join("river.material.json")).unwrap(),
            saved
        );
    }
    #[test]
    fn studio_draft_validates_without_writing_then_can_save_an_undone_creation() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("water.wgsl"),
            include_str!("../../../testdata/materials/water.wgsl"),
        )
        .unwrap();
        let mut draft = Draft {
            doc: ProjectMaterial::open(temp.path(), "river.material.json").unwrap(),
            text: include_str!("../../../testdata/materials/water.material.json").into(),
            edited: true,
            source: Ok(None),
        };
        draft.apply(true).unwrap();
        assert!(!temp.path().join("river.material.json").exists());
        assert_eq!(draft.doc.revision(), 0);
        draft.save().unwrap();
        assert!(temp.path().join("river.material.json").is_file());
        draft.doc.history(1, false).unwrap();
        draft.reset();
        draft.save().unwrap();
        assert!(!temp.path().join("river.material.json").exists());
    }

    #[test]
    fn dye_house_surface_material_assigns_defaults_and_tile_filter_undoably() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("Materials")).unwrap();
        std::fs::write(
            temp.path().join("ink.wgsl"),
            include_str!("../../../testdata/materials/ink.wgsl"),
        )
        .unwrap();
        let mut draft = Draft {
            doc: ProjectMaterial::open(temp.path(), "Materials/ink.material.json").unwrap(),
            text: include_str!("../../../testdata/materials/ink.material.json").into(),
            edited: true,
            source: Ok(None),
        };
        draft.save().unwrap();
        let def = draft.doc.definition().unwrap().clone();
        assert_eq!(def.stage, Stage::Surface);
        assert_eq!(def.uniforms.len(), 2);

        let mut studio = StudioState::new_with_sample();
        studio.prefabs.load_project_prefabs(temp.path());
        let entity = studio.selected_entity.expect("selected sample entity");
        assign_material_to_entity(
            &mut studio,
            entity,
            "Materials/ink.material.json",
            &def,
            true,
            true,
        )
        .unwrap();
        let resolved = studio.resolve_effective_components(entity).unwrap();
        assert_eq!(
            resolved[COMPONENT]["material"],
            json!("Materials/ink.material.json")
        );
        assert_eq!(resolved[COMPONENT]["overrides"]["mirror"], json!(0.0));
        assert_eq!(resolved[TILE_FILTER]["tile_id"], json!(-1));

        // Atomic transaction reverts material, uniform overrides, and tile filter in ONE Undo!
        studio.undo().unwrap();
        let reverted = studio.resolve_effective_components(entity).unwrap();
        assert!(!reverted.contains_key(COMPONENT));
        assert!(!reverted.contains_key(TILE_FILTER));
    }
}
