//! The inspector's destruction check for an `engine.destructible` entity: the same
//! [`inspect`] MCP `destruction_validate` and `destruction_report` run, so Studio and an agent
//! see the same findings, supports and weak points. It only reads; settings change through
//! the reflected component's fields, which are undoable like any other edit.
use crate::StudioState;
use engine_scene::{
    SceneEntityId,
    destruction::{Severity, StructureReport, inspect},
};

#[derive(Default)]
pub(super) struct Panel {
    /// The entity and scene revision `report` describes.
    checked: Option<(SceneEntityId, u64)>,
    report: Option<Result<StructureReport, String>>,
}

impl Panel {
    /// Check `id` again now (the cooked file may have changed on disk).
    pub(super) fn refresh(&mut self, studio: &StudioState, id: SceneEntityId) {
        self.checked = Some((id, studio.undo.revision()));
        let reports = inspect(
            studio.files.project_root.as_deref(),
            &studio.doc,
            &studio.registry,
            &studio.prefabs,
            Some(id),
        );
        self.report = Some(match reports {
            Ok(mut r) if r.len() == 1 => Ok(r.remove(0)),
            Ok(_) => Err("No destructible on this entity.".into()),
            Err(e) => Err(format!("{} ({})", e.message, e.code)),
        });
    }

    /// The latest check.
    #[cfg(test)]
    pub(super) fn report(&self) -> Option<&Result<StructureReport, String>> {
        self.report.as_ref()
    }

    pub(super) fn draw(&mut self, ui: &mut egui::Ui, studio: &StudioState, id: SceneEntityId) {
        if self.checked != Some((id, studio.undo.revision())) {
            self.refresh(studio, id);
        }
        egui::CollapsingHeader::new("Destruction check")
            .id_salt(("destruction_check", id.0))
            .default_open(true)
            .show(ui, |ui| {
                if ui
                    .small_button("Check again")
                    .on_hover_text("Re-read the cooked structure from disk.")
                    .clicked()
                {
                    self.refresh(studio, id);
                }
                match &self.report {
                    None => {}
                    Some(Err(e)) => {
                        ui.colored_label(ui.visuals().error_fg_color, e);
                    }
                    Some(Ok(r)) => show(ui, r),
                }
            });
    }
}

fn show(ui: &mut egui::Ui, r: &StructureReport) {
    ui.label(format!(
        "Preset {}, material {}.",
        r.preset.as_str(),
        r.material.as_str()
    ));
    if let Some(a) = &r.analysis {
        ui.label(format!(
            "{} pieces ({} anchors), {} bonds, {:.0} kg. {} unsupported in {} islands; {} overloaded at rest.",
            a.pieces,
            a.anchors,
            a.bonds,
            a.mass_kg,
            a.unsupported.len(),
            a.islands.len(),
            a.overloaded
        ));
        ui.weak(format!(
            "Analysis: {} work units, {} ticks at the desktop budget. Bodies cap: {} in 3D, {} in 2D.",
            a.analysis_units,
            a.analysis_ticks,
            cap(a.budgets_3d.active_bodies),
            cap(a.budgets_2d.active_bodies),
        ));
        if !a.weak_points.is_empty() {
            ui.label("Weak points (worst first):");
            for w in &a.weak_points {
                ui.monospace(format!(
                    "bond {:>5}  {:>6.0}%  {:?}",
                    w.bond.0,
                    w.utilisation * 100.0,
                    w.mode
                ));
            }
        }
        ui.weak(format!("Cooked hash {}", a.cooked_hash));
    }
    if r.findings.is_empty() {
        ui.label("No problems found.");
    }
    for f in &r.findings {
        let color = match f.severity {
            Severity::Error => ui.visuals().error_fg_color,
            Severity::Warning => ui.visuals().warn_fg_color,
        };
        ui.colored_label(
            color,
            format!("{}: expected {}, got {}", f.code, f.expected, f.got),
        );
        ui.weak(format!("{} ({})", f.hint, f.path));
    }
}

fn cap(n: Option<u32>) -> String {
    n.map_or_else(|| "set by the creator".into(), |n| n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_scene::{EntityRecord, SceneDocument};
    use serde_json::json;

    #[test]
    fn the_inspector_check_is_the_shared_check_and_follows_edits() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join("one.structure.json"),
            include_str!("../../../testdata/destruction/one_pillar.structure.json"),
        )
        .unwrap();
        let mut studio = StudioState::new_with_sample();
        studio.doc = SceneDocument::new_template("House", 16);
        studio.files.project_root = Some(project.path().to_owned());
        let id = studio.doc.allocate_entity_id();
        studio.doc.entities.insert(
            id,
            EntityRecord {
                id,
                prefab: None,
                components: Default::default(),
            },
        );
        let mut panel = Panel::default();
        panel.refresh(&studio, id);
        assert!(panel.report().unwrap().is_err(), "not destructible yet");
        studio
            .set_entity_property(
                id,
                engine_scene::destruction::COMPONENT,
                "structure",
                json!("one.structure.json"),
                None,
            )
            .unwrap();
        panel.refresh(&studio, id);
        let Some(Ok(report)) = panel.report() else {
            panic!("{:?}", panel.report());
        };
        assert_eq!(report.findings[0].code, "destruction.overloaded_at_rest");
        let shared = inspect(
            studio.files.project_root.as_deref(),
            &studio.doc,
            &studio.registry,
            &studio.prefabs,
            Some(id),
        )
        .unwrap();
        assert_eq!(&shared[0], report);
        // Drawing re-checks after an undo, without a manual refresh.
        studio.undo().unwrap();
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| panel.draw(ui, &studio, id));
        out.textures_delta.clear();
        assert!(panel.report().unwrap().is_err());
    }
}
