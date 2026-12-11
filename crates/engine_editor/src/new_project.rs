//! Studio's native project folder dialog and shared cold-start creation draft.
use crate::StudioState;
use engine_scene::project::{EmptyProject, ProjectDraft, ProjectHistory, check_destination};
use std::{path::Path, process::Command};

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    create: bool,
    directory: String,
    name: String,
    tile_size: u32,
    draft: ProjectDraft,
    error: Option<String>,
}

impl Panel {
    pub(super) fn begin(&mut self, create: bool) {
        *self = Self {
            open: true,
            create,
            name: "Untitled Project".into(),
            tile_size: 16,
            ..Self::default()
        };
    }
    pub(super) fn show(&mut self, ctx: &egui::Context, studio: &mut StudioState) {
        if !self.open {
            return;
        }
        let mut opened = true;
        let title = if self.create {
            "New empty project"
        } else {
            "Open project"
        };
        egui::Window::new(title)
            .open(&mut opened)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(if self.create {
                    "New or empty project directory"
                } else {
                    "Project directory"
                });
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut self.directory);
                    if ui.button("Browse…").clicked() {
                        match choose_directory() {
                            Ok(Some(path)) => {
                                self.directory = path;
                                self.error = None;
                            }
                            Ok(None) => {}
                            Err(e) => self.error = Some(e),
                        }
                    }
                });
                let root = Path::new(self.directory.trim());
                if self.create {
                    let info = self.draft.inspect();
                    let staged = !info["project"].is_null();
                    ui.add_enabled_ui(!staged, |ui| {
                        ui.label("Project name");
                        ui.text_edit_singleline(&mut self.name);
                        ui.horizontal(|ui| {
                            ui.label("Tile size (pixels)");
                            ui.add(egui::DragValue::new(&mut self.tile_size).range(1..=256));
                        });
                    });
                    if staged {
                        ui.label(format!("Main · {} px tiles · 0 entities", self.tile_size));
                        if ui.button("Undo creation").clicked() {
                            self.error = self
                                .draft
                                .history(self.draft.revision(), ProjectHistory::Undo, "studio")
                                .err();
                        }
                        if ui.button("Save and open project").clicked() {
                            self.error = studio.open_staged_project(root, &self.draft).err();
                            self.open = self.error.is_some();
                        }
                    } else {
                        if ui.button("Stage empty project").clicked() {
                            self.error = check_destination(root)
                                .map_err(|e| e.to_string())
                                .and_then(|()| {
                                    self.draft.create(
                                        self.draft.revision(),
                                        EmptyProject {
                                            name: self.name.clone(),
                                            tile_size: self.tile_size,
                                        },
                                        false,
                                        "studio",
                                    )
                                })
                                .err();
                        }
                        if info["can_redo"] == true && ui.button("Redo creation").clicked() {
                            match self.draft.history(
                                self.draft.revision(),
                                ProjectHistory::Redo,
                                "studio",
                            ) {
                                Ok(receipt) => {
                                    if let Ok(project) = serde_json::from_value::<EmptyProject>(
                                        receipt["project"].clone(),
                                    ) {
                                        self.name = project.name;
                                        self.tile_size = project.tile_size;
                                        self.error = None;
                                    }
                                }
                                Err(e) => self.error = Some(e),
                            }
                        }
                    }
                } else if ui.button("Open project").clicked() {
                    self.error = studio
                        .open_project_directory(root)
                        .err()
                        .map(|e| e.to_string());
                    self.open = self.error.is_some();
                }
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
        self.open &= opened;
    }
}

impl StudioState {
    /// Publish a staged blank project, then replace the active scene with its saved default.
    pub fn open_staged_project(&mut self, root: &Path, draft: &ProjectDraft) -> Result<(), String> {
        if self.has_any_unsaved_changes() {
            return Err(
                "Save or discard the current project's edits before creating another project."
                    .into(),
            );
        }
        draft.persist(draft.revision(), root)?;
        self.open_project_directory(root).map_err(|e| e.to_string())
    }
}

fn choose_directory() -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    let dialogs: &[(&str, &[&str])] = &[
        (
            "zenity",
            &[
                "--file-selection",
                "--directory",
                "--title=Choose a project directory",
            ],
        ),
        (
            "kdialog",
            &[
                "--getexistingdirectory",
                ".",
                "--title",
                "Choose a project directory",
            ],
        ),
    ];
    #[cfg(target_os = "windows")]
    let dialogs: &[(&str, &[&str])] = &[(
        "powershell.exe",
        &[
            "-NoProfile",
            "-STA",
            "-Command",
            "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.FolderBrowserDialog; if ($f.ShowDialog() -eq 'OK') { [Console]::OutputEncoding = New-Object Text.UTF8Encoding($false); [Console]::Write($f.SelectedPath) }",
        ],
    )];
    #[cfg(target_os = "macos")]
    let dialogs: &[(&str, &[&str])] = &[(
        "osascript",
        &[
            "-e",
            "POSIX path of (choose folder with prompt \"Choose a project directory\")",
        ],
    )];
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let dialogs: &[(&str, &[&str])] = &[];
    for (program, args) in dialogs {
        match Command::new(program).args(*args).output() {
            Ok(output) if output.status.success() => {
                let path = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
                let path = path.trim_end_matches(['\r', '\n']);
                return Ok((!path.is_empty()).then(|| path.to_owned()));
            }
            Ok(output) if output.status.code() == Some(1) => return Ok(None),
            _ => {}
        }
    }
    Err("Enter the directory path here. The desktop folder picker is unavailable.".into())
}
