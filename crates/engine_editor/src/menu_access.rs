//! Studio preview of the authored game menu. All commands use the retained UI interpreter.
use engine_ui::accessibility::{
    Input,
    menu::{Item, MenuAction, MenuDef, preview},
};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Panel {
    actions: Vec<MenuAction>,
    source: Option<Value>,
    report: Option<Result<Value, String>>,
    draft_inputs: BTreeMap<(String, String), String>,
    reduced_motion: bool,
    large: bool,
    high_contrast: bool,
}

impl Panel {
    fn sync_source(&mut self, source: &Value) {
        if self.source.as_ref() != Some(source) {
            self.source = Some(source.clone());
            self.reset();
        }
    }

    fn reset(&mut self) {
        self.actions.clear();
        self.draft_inputs.clear();
        self.report = None;
    }

    fn settings(&self) -> engine_ui::UiSettings {
        engine_ui::UiSettings {
            text_scale: if self.large { 2 } else { 1 },
            reduced_motion: self.reduced_motion,
            high_contrast: self.high_contrast,
            ..Default::default()
        }
    }

    fn push_action(&mut self, action: MenuAction) {
        if let Input::SetValue { value: ref text } = action.input
            && let Some(last) = self.actions.last_mut()
            && last.target == action.target
            && matches!(last.input, Input::SetValue { .. })
        {
            last.input = Input::SetValue {
                value: text.clone(),
            };
            self.report = None;
            return;
        }
        if self.actions.len() < 256 {
            self.actions.push(action);
            self.report = None;
        }
    }

    fn evaluate(&mut self, def: &MenuDef) -> Result<&Value, &str> {
        let settings = self.settings();
        let result = self
            .report
            .get_or_insert_with(|| preview(def.clone(), &self.actions, &settings));
        result.as_ref().map_err(String::as_str)
    }

    pub(super) fn draw(&mut self, ui: &mut egui::Ui, source: &Value) {
        ui.collapsing("Game menu accessibility", |ui| {
            self.sync_source(source);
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
                    ui.colored_label(ui.visuals().error_fg_color, err.to_string());
                    return;
                }
            };
            let report = match self.evaluate(&def) {
                Ok(v) => v.clone(),
                Err(err) => {
                    ui.colored_label(ui.visuals().error_fg_color, err);
                    return;
                }
            };

            let page = report["page"].as_str().unwrap_or_default().to_owned();
            let contrast = report["contrast_ratio"].as_f64().unwrap_or_default();
            ui.label(format!(
                "Page: {page} · contrast {contrast:.2}:1 · {}00% text",
                report["text_scale"].as_u64().unwrap_or(1)
            ));
            if report["normal_text_contrast_pass"] == false {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    "Contrast is below 4.5:1 for normal text.",
                );
            }
            if let Some(sim) = report["simulated_contrast_milli"].as_object() {
                let p = sim["protanopia"].as_u64().unwrap_or(0) as f64 / 1000.0;
                let d = sim["deuteranopia"].as_u64().unwrap_or(0) as f64 / 1000.0;
                let t = sim["tritanopia"].as_u64().unwrap_or(0) as f64 / 1000.0;
                ui.small(format!(
                    "CVD contrast: protanopia {p:.2}:1 · deuteranopia {d:.2}:1 · tritanopia {t:.2}:1"
                ));
                if p < 4.5 || d < 4.5 || t < 4.5 {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "One or more simulated color-vision views fall below 4.5:1.",
                    );
                }
            }
            ui.small(format!(
                "Focus pulse: {} · Button flash: {}",
                if report["focus_pulse_allowed"] == true {
                    "on"
                } else {
                    "off"
                },
                if report["button_flash_allowed"] == true {
                    "on"
                } else {
                    "off"
                }
            ));
            if let Some(missing) = report["missing_control_labels"].as_array()
                && !missing.is_empty()
            {
                let ids: Vec<&str> = missing.iter().filter_map(Value::as_str).collect();
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("Missing labels on focusable controls: {}", ids.join(", ")),
                );
            }

            let mut node_values: BTreeMap<String, String> = BTreeMap::new();
            if let Some(nodes) = report["tree"]["nodes"].as_array() {
                for node in nodes {
                    if let (Some(label), Some(val)) =
                        (node["label"].as_str(), node["value"].as_str())
                    {
                        node_values.insert(label.to_owned(), val.to_owned());
                    }
                }
            }

            let Some(p) = def.pages.get(&page) else {
                return;
            };
            ui.separator();
            ui.strong(&p.heading);

            let mut pending: Option<MenuAction> = None;
            for item in &p.items {
                match item {
                    Item::TextInput { id, label, value } => {
                        let key = (page.clone(), id.clone());
                        let live = node_values
                            .get(label)
                            .cloned()
                            .unwrap_or_else(|| value.clone());
                        let draft = self.draft_inputs.entry(key).or_insert(live);
                        ui.horizontal(|ui| {
                            ui.label(label);
                            if ui.text_edit_singleline(draft).changed() {
                                pending = Some(MenuAction {
                                    target: id.clone(),
                                    input: Input::SetValue {
                                        value: draft.clone(),
                                    },
                                });
                            }
                        });
                    }
                    Item::Caption {
                        speaker, text, cue, ..
                    } => {
                        let suffix = cue
                            .as_deref()
                            .filter(|c| !c.is_empty())
                            .map(|c| format!(" [cue: {c}]"))
                            .unwrap_or_default();
                        ui.label(format!("{speaker}: {text}{suffix}"));
                    }
                    Item::Button { id, label, .. } => {
                        if ui.button(label).clicked() {
                            pending = Some(MenuAction {
                                target: id.clone(),
                                input: Input::Activate,
                            });
                        }
                    }
                }
            }

            ui.collapsing("Retained accessibility tree", |ui| {
                if let Some(nodes) = report["tree"]["nodes"].as_array() {
                    for node in nodes {
                        let role = node["role"].as_str().unwrap_or_default();
                        let label = node["label"].as_str().unwrap_or_default();
                        let val = node["value"].as_str().unwrap_or_default();
                        let focused = if node["focused"] == true {
                            " [focused]"
                        } else {
                            ""
                        };
                        if val.is_empty() {
                            ui.small(format!("{role} · {label}{focused}"));
                        } else {
                            ui.small(format!("{role} · {label} = {val:?}{focused}"));
                        }
                    }
                }
            });

            if ui.button("Restart menu preview").clicked() {
                self.reset();
            } else if let Some(action) = pending {
                self.push_action(action);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harbor_menu_preview_preserves_text_input_across_pages_and_matches_mcp_audit() {
        let source: Value =
            serde_json::from_str(include_str!("../../../testdata/accessibility/menu.json"))
                .expect("load harbor menu.json");
        let def: MenuDef = serde_json::from_value(source.clone()).unwrap();
        let mut panel = Panel::default();
        panel.sync_source(&source);

        // Coalesced text edits on the same input stay compact and update the retained tree.
        panel.push_action(MenuAction {
            target: "name".into(),
            input: Input::SetValue {
                value: "Mar".into(),
            },
        });
        panel.push_action(MenuAction {
            target: "name".into(),
            input: Input::SetValue {
                value: "Marin".into(),
            },
        });
        assert_eq!(panel.actions.len(), 1);
        let first = panel.evaluate(&def).unwrap().clone();
        assert_eq!(first["page"], "welcome");
        assert_eq!(first["normal_text_contrast_pass"], true);
        assert_eq!(first["missing_control_labels"], serde_json::json!([]));
        assert!(
            first["tree"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["role"] == "text_input" && n["value"] == "Marin")
        );

        // Navigate to the ferryman dialogue page and verify captions + audio cue.
        panel.push_action(MenuAction {
            target: "speak".into(),
            input: Input::Activate,
        });
        let ferry = panel.evaluate(&def).unwrap().clone();
        assert_eq!(ferry["page"], "ferry");
        assert!(
            ferry["tree"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["role"] == "status" && n["label"] == "Harbor bell: Two bells ring.")
        );

        // Return to welcome page and confirm edited name persisted in the retained session.
        panel.push_action(MenuAction {
            target: "back".into(),
            input: Input::Activate,
        });
        let back = panel.evaluate(&def).unwrap().clone();
        assert_eq!(back["page"], "welcome");
        assert!(
            back["tree"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["role"] == "text_input" && n["value"] == "Marin")
        );

        // High-contrast and reduced-motion toggles match the shared preview interpreter.
        panel.high_contrast = true;
        panel.reduced_motion = true;
        panel.large = true;
        panel.report = None;
        let hc = panel.evaluate(&def).unwrap().clone();
        assert_eq!(hc["contrast_ratio"], 21.0);
        assert_eq!(hc["text_scale"], 2);
        assert_eq!(hc["focus_pulse_allowed"], false);
        assert_eq!(hc["button_flash_allowed"], false);
        let sim = hc["simulated_contrast_milli"].as_object().unwrap();
        assert_eq!(sim["protanopia"], 21_000);
        assert_eq!(sim["deuteranopia"], 21_000);
        assert_eq!(sim["tritanopia"], 21_000);
    }
}
