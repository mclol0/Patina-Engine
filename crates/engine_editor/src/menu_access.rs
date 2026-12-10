//! Studio preview of the authored game menu. All commands use the retained UI interpreter.
use engine_ui::accessibility::{
    Input,
    menu::{Item, MenuAction, MenuDef, preview},
};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Panel {
    actions: Vec<MenuAction>,
    source: Option<Value>,
    report: Option<Result<Value, String>>,
    reduced_motion: bool,
    large: bool,
    high_contrast: bool,
}

impl Panel {
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, source: &Value) {
        ui.collapsing("Game menu accessibility", |ui| {
            if self.source.as_ref() != Some(source) {
                self.source = Some(source.clone());
                self.actions.clear();
                self.report = None;
            }
            let changed = ui
                .checkbox(&mut self.reduced_motion, "Reduced motion")
                .changed();
            let colors_changed = ui
                .checkbox(&mut self.high_contrast, "High contrast")
                .changed();
            if ui.checkbox(&mut self.large, "200% text").changed() || changed || colors_changed {
                self.report = None;
            }
            let def: MenuDef = match serde_json::from_value(source.clone()) {
                Ok(def) => def,
                Err(err) => {
                    ui.label(err.to_string());
                    return;
                }
            };
            let result = self.report.get_or_insert_with(|| {
                preview(
                    def.clone(),
                    &self.actions,
                    &engine_ui::UiSettings {
                        text_scale: if self.large { 2 } else { 1 },
                        reduced_motion: self.reduced_motion,
                        high_contrast: self.high_contrast,
                        ..Default::default()
                    },
                )
            });
            let report = match result {
                Ok(v) => v,
                Err(err) => {
                    ui.label(err.as_str());
                    return;
                }
            };
            let page = report["page"].as_str().unwrap_or_default();
            ui.label(format!(
                "{} · text contrast {:.2}:1",
                page,
                report["contrast_ratio"].as_f64().unwrap_or_default()
            ));
            if report["normal_text_contrast_pass"] == false {
                ui.label("Below 4.5:1 for normal text");
            }
            let Some(p) = def.pages.get(page) else { return };
            let mut next = None;
            for item in &p.items {
                if let Item::Button { id, label, .. } = item
                    && ui.button(label).clicked()
                {
                    next = Some(MenuAction {
                        target: id.clone(),
                        input: Input::Activate,
                    });
                }
            }
            if let Some(nodes) = report["tree"]["nodes"].as_array() {
                for node in nodes {
                    if let (Some(role), Some(label)) =
                        (node["role"].as_str(), node["label"].as_str())
                    {
                        ui.label(format!("{role} · {label}"));
                    }
                }
            }
            if ui.button("Restart menu preview").clicked() {
                self.actions.clear();
                self.report = None;
            } else if let Some(action) = next
                && self.actions.len() < 256
            {
                self.actions.push(action);
                self.report = None;
            }
        });
    }
}
