//! Material files remain independent undoable documents when switching between effects.
use crate::StudioState;
use engine_scene::material::{
    COMPONENT,
    project::{MaterialEdit, ProjectMaterial, discover},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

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
impl Draft {
    fn reset(&mut self) {
        self.text=self.doc.definition().and_then(|d|serde_json::to_string_pretty(d).ok()).unwrap_or_else(||{
            "{\n  \"id\": \"effect\",\n  \"shader\": \"effect.wgsl\",\n  \"stage\": \"post_fog\"\n}".into()
        });
        self.source = self.doc.source();
        self.edited = false;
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
            .default_width(620.)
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
                        if let Some(id) = studio.selected_entity
                            && ui
                                .add_enabled(
                                    !draft.doc.dirty()
                                        && draft.doc.definition().is_some()
                                        && studio.pie.is_none(),
                                    egui::Button::new("Assign to selected entity"),
                                )
                                .clicked()
                        {
                            self.status = studio
                                .set_entity_property(
                                    id,
                                    COMPONENT,
                                    "material",
                                    serde_json::json!(self.selected),
                                    None,
                                )
                                .map(|()| format!("Assigned to entity {}.", id.0))
                                .unwrap_or_else(|e| e.to_string());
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
}
