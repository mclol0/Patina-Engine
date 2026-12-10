//! Read the same privacy-filtered crash receipt as a headless project session.
use std::path::{Path, PathBuf};
#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    id: String,
    choices: Vec<String>,
    root: Option<PathBuf>,
    result: Option<Result<serde_json::Value, String>>,
}
impl Panel {
    pub fn show(&mut self, ctx: &egui::Context, root: Option<&Path>) {
        if !self.open {
            return;
        }
        if self.root.as_deref() != root {
            self.root = root.map(Path::to_owned);
            self.result = None;
            self.choices.clear();
            self.id.clear();
        }
        egui::Window::new("Local crash replay")
            .open(&mut self.open)
            .vscroll(true)
            .show(ctx, |ui| {
                let Some(root) = root else {
                    ui.label("Open a project containing a crash capture.");
                    return;
                };
                if ui.button("List local captures").clicked() {
                    match engine_debug::crash::list_project(root) {
                        Ok(ids) => {
                            self.choices = ids;
                            if self.choices.is_empty() {
                                self.result =
                                    Some(Err("This project has no completed captures.".into()));
                            }
                        }
                        Err(e) => self.result = Some(Err(e)),
                    }
                }
                for id in &self.choices {
                    if ui.selectable_label(self.id == *id, id).clicked() {
                        self.id.clone_from(id);
                        self.result = Some(engine_debug::crash::inspect_project(root, id));
                    }
                }
                ui.label("Debugger ID in the project’s crashes folder");
                if ui.text_edit_singleline(&mut self.id).changed() {
                    self.result = None;
                }
                if ui.button("Inspect replay").clicked() {
                    self.result = Some(engine_debug::crash::inspect_project(root, self.id.trim()));
                }
                if let Some(result) = &self.result {
                    match result {
                        Ok(v) => {
                            ui.label(format!(
                                "Fixed ticks {}–{}",
                                v["from_tick"].as_str().unwrap_or_default(),
                                v["through_tick"].as_str().unwrap_or_default()
                            ));
                            ui.monospace(serde_json::to_string_pretty(v).unwrap_or_default());
                        }
                        Err(e) => {
                            ui.label(e);
                        }
                    }
                }
            });
    }
}
