//! Unified Studio export menu listing Web, Windows, macOS and Linux targets.
//! Native desktop builds run on their matching host OS; other desktop targets stay visible
//! and disabled with a plain host-OS explanation.
use crate::StudioState;
use engine_sprite::project::export::{ExportTarget, available_targets, export_scene, template_for};
use serde_json::Value;
use std::path::Path;

pub(super) struct Panel {
    open: bool,
    target: ExportTarget,
    receipt: Option<Value>,
    error: Option<String>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            target: ExportTarget::host_desktop().unwrap_or(ExportTarget::Web),
            receipt: None,
            error: None,
        }
    }
}

impl Panel {
    pub(super) fn open(&mut self) {
        self.open = true;
        self.error = None;
        if !self.target.host_supported() {
            self.target = ExportTarget::host_desktop().unwrap_or(ExportTarget::Web);
        }
    }

    pub(super) fn run_export(
        &mut self,
        studio: &StudioState,
        target: ExportTarget,
    ) -> Result<Value, String> {
        self.target = target;
        if let Some(reason) = target.unavailable_reason() {
            let err = reason.to_owned();
            self.error = Some(err.clone());
            self.receipt = None;
            return Err(err);
        }
        let root = studio
            .files
            .project_root
            .as_deref()
            .ok_or_else(|| "Open a project folder before exporting.".to_owned())?;
        let template = template_for(target)?;
        let receipt = export_scene(
            root,
            &studio.doc,
            &studio.registry,
            &studio.prefabs,
            target,
            &template,
        )?;
        self.error = None;
        self.receipt = Some(receipt.clone());
        Ok(receipt)
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, studio: &StudioState) {
        if !self.open {
            return;
        }
        let mut opened = true;
        egui::Window::new("Export game")
            .open(&mut opened)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label("Choose a platform target for this scene.");
                ui.add_space(4.0);
                for info in available_targets() {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(info.available, |ui| {
                            ui.radio_value(&mut self.target, info.target, info.label);
                        });
                        if let Some(reason) = info.reason {
                            ui.weak(reason);
                        }
                    });
                }
                ui.add_space(6.0);
                let can_export =
                    self.target.host_supported() && studio.files.project_root.is_some();
                if studio.files.project_root.is_none() {
                    ui.weak("Open or create a project directory before exporting.");
                }
                if ui
                    .add_enabled(can_export, egui::Button::new("Export"))
                    .clicked()
                    && let Err(err) = self.run_export(studio, self.target)
                {
                    self.error = Some(err);
                    self.receipt = None;
                }
                if let Some(receipt) = &self.receipt {
                    let dir = receipt["directory"].as_str().unwrap_or_default();
                    let entry = receipt["entry"].as_str().unwrap_or_default();
                    let target = receipt["target"].as_str().unwrap_or_default();
                    let root = studio
                        .files
                        .project_root
                        .as_deref()
                        .unwrap_or_else(|| Path::new("."));
                    ui.separator();
                    ui.label(format!(
                        "Exported {target} build: {}",
                        root.join(dir).display()
                    ));
                    ui.label(format!("Entry: {entry}"));
                    if target == "web" {
                        ui.weak("Serve the exported directory over HTTP to play in a browser.");
                    } else {
                        ui.weak("Run or distribute the exported directory standalone.");
                    }
                }
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
        self.open &= opened;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_scene::sprite_source::SpriteSource;
    use engine_sprite::project::{Edit, SourceFile, SpriteDocument};
    use serde_json::json;

    const PNG: &[u8] = include_bytes!("../../../testdata/aseprite/basic-16x16.png");

    #[test]
    fn export_panel_lists_all_four_targets_and_gates_non_host_desktop_targets() {
        let targets = available_targets();
        assert_eq!(targets.len(), 4);
        assert!(
            targets
                .iter()
                .any(|t| t.target == ExportTarget::Web && t.available && t.reason.is_none())
        );
        for info in &targets {
            if info.available {
                assert!(info.reason.is_none());
            } else {
                assert!(
                    info.reason
                        .is_some_and(|r| r.starts_with("Build this target on "))
                );
            }
        }
        let mut panel = Panel::default();
        panel.open();
        let studio = StudioState::new_with_sample();
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| panel.show(ui.ctx(), &studio));
        out.textures_delta.clear();

        for info in targets {
            if !info.available {
                let err = panel.run_export(&studio, info.target).unwrap_err();
                assert_eq!(Some(err.as_str()), info.reason);
            }
        }
    }

    #[test]
    fn export_panel_exports_host_desktop_and_web_builds_from_an_authored_project() {
        let project = tempfile::tempdir().unwrap();
        let mut doc = SpriteDocument::stage(
            project.path(),
            "pilot",
            vec![SourceFile {
                name: "actor.png".into(),
                bytes: PNG.to_vec(),
            }],
        )
        .unwrap();
        let def = doc.definition().unwrap();
        doc.edit(0, Edit::Replace { definition: def }, false, None)
            .unwrap();
        doc.save(1).unwrap();

        let mut studio = StudioState::new_with_sample();
        studio.doc = engine_scene::SceneDocument::new_template("Paper Town", 16);
        studio.files.project_root = Some(project.path().to_owned());
        let edit = engine_sprite::project::place_sprite(
            project.path(),
            [32.0, 24.0],
            SpriteSource {
                source: "sprites/pilot/pilot.sprite.json".into(),
                sheet: "merged".into(),
                clip: "default".into(),
            },
        )
        .unwrap();
        engine_scene::command_bus::SceneTransaction {
            expected_revision: 0,
            label: "Place pilot",
            edits: &[edit],
        }
        .run(
            &mut studio.doc,
            &mut studio.undo,
            &studio.registry,
            &studio.prefabs,
            false,
        )
        .unwrap();

        // Exercise export_scene directly with deterministic synthetic player templates so
        // this unit test does not depend on prebuilt target artifacts.
        let templates = tempfile::tempdir().unwrap();
        let web_dir = templates.path().join("web");
        std::fs::create_dir(&web_dir).unwrap();
        for name in [
            "index.html",
            "authored_scene.js",
            "icon-192.png",
            "icon-512.png",
            "manifest.webmanifest",
        ] {
            std::fs::write(web_dir.join(name), name).unwrap();
        }
        std::fs::write(
            web_dir.join("authored_scene_bg.wasm"),
            b"\0asm\x01\0\0\0test",
        )
        .unwrap();
        let web_receipt = export_scene(
            project.path(),
            &studio.doc,
            &studio.registry,
            &studio.prefabs,
            ExportTarget::Web,
            &web_dir,
        )
        .unwrap();
        assert_eq!(web_receipt["target"], json!("web"));
        assert!(
            project
                .path()
                .join(web_receipt["entry"].as_str().unwrap())
                .is_file()
        );

        if let Some(desktop) = ExportTarget::host_desktop() {
            let bin = templates.path().join("player");
            let magic: &[u8] = match desktop {
                ExportTarget::Linux => b"\x7fELFdummy",
                ExportTarget::Windows => b"MZdummy",
                ExportTarget::MacOs => b"\xCF\xFA\xED\xFEdummy",
                ExportTarget::Web => unreachable!(),
            };
            std::fs::write(&bin, magic).unwrap();
            let desk_receipt = export_scene(
                project.path(),
                &studio.doc,
                &studio.registry,
                &studio.prefabs,
                desktop,
                &bin,
            )
            .unwrap();
            assert_eq!(desk_receipt["target"], json!(desktop.as_str()));
            let entry = project.path().join(desk_receipt["entry"].as_str().unwrap());
            assert!(entry.exists());
            let dir = project
                .path()
                .join(desk_receipt["directory"].as_str().unwrap());
            let assets = if desktop == ExportTarget::MacOs {
                entry.join("Contents/Resources/assets")
            } else {
                dir.join("assets")
            };
            assert!(assets.join("scene.json").is_file());
            assert!(assets.join("sprites/pilot/actor.png").is_file());
        }
    }

    /// Studio's Export game window exports the bundled Meadowbrook starter with the same
    /// shared `export_scene` MCP uses, carrying its starter art and the guide's script.
    #[test]
    fn studio_exports_the_meadowbrook_starter_with_its_script() {
        fn copy(from: &std::path::Path, to: &std::path::Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let target = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy(&entry.path(), &target);
                } else {
                    std::fs::copy(entry.path(), target).unwrap();
                }
            }
        }
        let project = tempfile::tempdir().unwrap();
        copy(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tools/distribution/templates/Meadowbrook"),
            project.path(),
        );
        let mut studio = StudioState::new_with_sample();
        studio.open_project_directory(project.path()).unwrap();
        assert_eq!(studio.doc.name, "Meadowbrook Sample");
        let web = tempfile::tempdir().unwrap();
        for name in [
            "index.html",
            "authored_scene.js",
            "icon-192.png",
            "icon-512.png",
            "manifest.webmanifest",
        ] {
            std::fs::write(web.path().join(name), name).unwrap();
        }
        std::fs::write(
            web.path().join("authored_scene_bg.wasm"),
            b"\0asm\x01\0\0\0test",
        )
        .unwrap();
        let receipt = export_scene(
            project.path(),
            &studio.doc,
            &studio.registry,
            &studio.prefabs,
            ExportTarget::Web,
            web.path(),
        )
        .unwrap();
        let dir = project.path().join(receipt["directory"].as_str().unwrap());
        let scene: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("assets/scene.json")).unwrap()).unwrap();
        assert!(scene["scripts"]["behaviors/guide.pscript"].is_string());
        assert!(dir.join("assets/patina/starter_atlas.png").is_file());
    }
}
