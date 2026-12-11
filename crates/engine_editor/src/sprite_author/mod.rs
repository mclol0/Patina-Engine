//! Project sprite import, reimport, frame picking, hitboxes and preview for the Studio drop wizard.
mod clips;
mod hitboxes;
mod layout;
use crate::StudioState;
use engine_scene::{
    command_bus::SceneTransaction,
    sprite_source::{SpriteSource, asset_path, native},
};
use engine_sprite::project::{Edit, Preview, SourceFile, SpriteDocument};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

struct Draft {
    doc: SpriteDocument,
    synchronized: Value,
    previewed: Value,
    definition: Value,
    preview: Option<Preview>,
    textures: BTreeMap<usize, egui::TextureHandle>,
    clip: usize,
    play_ms: f64,
    playing: bool,
    picks: clips::Picks,
    hitboxes: hitboxes::HitboxEditor,
    json: String,
}
impl Draft {
    fn new(doc: SpriteDocument) -> Self {
        let definition = doc.definition().unwrap_or(Value::Null);
        Self {
            doc,
            synchronized: definition.clone(),
            previewed: Value::Null,
            definition,
            preview: None,
            textures: Default::default(),
            clip: 0,
            play_ms: 0.,
            playing: true,
            picks: Default::default(),
            hitboxes: Default::default(),
            json: String::new(),
        }
    }
    fn commit_hitbox_edit(&mut self, edit: Edit) -> Result<(), String> {
        if self.definition == self.synchronized {
            let expected = (self.previewed == self.definition)
                .then(|| self.preview.as_ref().map(Preview::source_digest))
                .flatten();
            let result = self
                .doc
                .edit(self.doc.revision(), edit, false, expected.as_deref())?;
            let definition = self.doc.definition().unwrap_or(Value::Null);
            self.definition = definition.clone();
            self.synchronized = definition.clone();
            self.previewed = definition;
            self.preview = Some(result);
            self.textures.clear();
            Ok(())
        } else if let Edit::SetHitboxes {
            scope,
            key,
            rectangles,
        } = edit
        {
            engine_sprite::project::set_hitboxes(&mut self.definition, scope, key, rectangles)?;
            self.apply(true)
        } else {
            Ok(())
        }
    }
    fn apply(&mut self, dry_run: bool) -> Result<(), String> {
        let expected = (!dry_run && self.previewed == self.definition)
            .then(|| self.preview.as_ref().map(Preview::source_digest))
            .flatten();
        let result = self.doc.edit(
            self.doc.revision(),
            Edit::Replace {
                definition: self.definition.clone(),
            },
            dry_run,
            expected.as_deref(),
        )?;
        self.previewed = self.definition.clone();
        if !dry_run {
            self.synchronized = self.definition.clone();
        }
        self.preview = Some(result);
        self.textures.clear();
        self.play_ms = 0.;
        Ok(())
    }
    fn save(&mut self) -> Result<(), String> {
        if self.definition != self.synchronized || self.doc.revision() == 0 {
            self.apply(false)?;
        }
        self.doc.save(self.doc.revision())
    }
    fn reload(&mut self) -> Result<(), String> {
        self.definition = self.doc.definition().unwrap_or(Value::Null);
        self.synchronized = self.definition.clone();
        self.previewed = self.definition.clone();
        self.textures.clear();
        self.play_ms = 0.;
        self.preview = None;
        if self.definition != Value::Null {
            self.preview = Some(self.doc.preview()?);
        }
        Ok(())
    }
    fn texture(&mut self, ctx: &egui::Context, page: usize) -> Option<&egui::TextureHandle> {
        let image = self.preview.as_ref()?.pages.get(page)?;
        Some(self.textures.entry(page).or_insert_with(|| {
            ctx.load_texture(
                format!("sprite-import-{}-{page}", self.doc.source()),
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.width as usize, image.height as usize],
                    &image.rgba8,
                ),
                egui::TextureOptions::NEAREST,
            )
        }))
    }
    fn draw_frame(&mut self, ui: &mut egui::Ui, dt: f32) -> Option<String> {
        let Some(preview) = &self.preview else {
            return None;
        };
        if preview.clips.is_empty() {
            return None;
        }
        self.clip = self.clip.min(preview.clips.len() - 1);
        let mut clip = self.clip;
        egui::ComboBox::from_label("Animation preview")
            .selected_text(clip_label(&preview.clips[clip]))
            .show_ui(ui, |ui| {
                for (i, c) in preview.clips.iter().enumerate() {
                    ui.selectable_value(&mut clip, i, clip_label(c));
                }
            });
        if clip != self.clip {
            self.clip = clip;
            self.play_ms = 0.;
        }
        let clip_info = preview.clips[self.clip].clone();
        let playback = preview.playback(self.clip)?;
        let frame_count = playback.step_count().max(1);
        ui.horizontal(|ui| {
            if ui
                .button(if self.playing {
                    "Pause animation"
                } else {
                    "Play animation"
                })
                .clicked()
            {
                self.playing = !self.playing;
            }
            if ui.button("Prev frame").clicked() {
                self.playing = false;
                let step = playback.step_at(self.play_ms as u64);
                let prev = if step == 0 { frame_count - 1 } else { step - 1 };
                self.play_ms = playback.step_start_ms(prev) as f64;
            }
            if ui.button("Next frame").clicked() {
                self.playing = false;
                let step = playback.step_at(self.play_ms as u64);
                let next = (step + 1) % frame_count;
                self.play_ms = playback.step_start_ms(next) as f64;
            }
        });
        if self.playing {
            self.play_ms += f64::from(dt.clamp(0., 0.25)) * 1000.;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        let i = playback.at(self.play_ms as u64);
        let frame = preview.frames[i].clone();
        let [x, y, w, h]: [u32; 4] =
            serde_json::from_value(frame["rect"].clone()).unwrap_or_default();
        let source_size: [u32; 2] =
            serde_json::from_value(frame["source_size"].clone()).unwrap_or([w.max(1), h.max(1)]);
        let trim_offset: [f32; 2] =
            serde_json::from_value(frame["trim_offset"].clone()).unwrap_or([0.0, 0.0]);
        let pivot: [f32; 2] = serde_json::from_value(frame["pivot"].clone()).unwrap_or([0.0, 0.0]);
        let frame_id = frame["id"].as_str().unwrap_or("").to_owned();
        let clip_id = clip_info["id"].as_str().unwrap_or("").to_owned();
        let page = frame["page"].as_u64().unwrap_or_default() as usize;
        ui.label(format!(
            "{frame_id} · {} ms · {} × {} px",
            frame["duration_ms"].as_u64().unwrap_or(100),
            w,
            h
        ));
        let tex = self.texture(ui.ctx(), page)?.clone();
        let size = tex.size_vec2();
        let uv = egui::Rect::from_min_max(
            egui::pos2(x as f32 / size.x, y as f32 / size.y),
            egui::pos2((x + w) as f32 / size.x, (y + h) as f32 / size.y),
        );
        let view = hitboxes::FrameView {
            frame_id: &frame_id,
            clip_id: &clip_id,
            texture: &tex,
            uv,
            rect: [x, y, w, h],
            source_size,
            trim_offset,
            pivot,
        };
        let canvas_edit = self.hitboxes.draw_canvas(ui, &self.definition, &view);
        let panel_edit =
            self.hitboxes
                .draw_controls(ui, &self.definition, &frame_id, &clip_id, source_size);
        if let Some(edit) = canvas_edit.or(panel_edit) {
            return self.commit_hitbox_edit(edit).err();
        }
        None
    }
}
fn clip_label(c: &Value) -> String {
    format!(
        "{} · {}",
        c["sheet"].as_str().unwrap_or(""),
        c["name"].as_str().unwrap_or("")
    )
}
#[derive(Default)]
pub(super) struct Panel {
    docs: BTreeMap<(PathBuf, String), Draft>,
    selected: Option<(PathBuf, String)>,
    pub(super) position: [f32; 2],
    tile_frame: u32,
    tile_view: Option<Value>,
    target: String,
    status: String,
}
impl Panel {
    /// Sprite sources with edits not yet saved: unapplied settings or applied revisions.
    pub(super) fn unsaved(&self) -> Vec<String> {
        self.docs
            .iter()
            .filter(|(_, d)| d.definition != d.synchronized || d.doc.dirty())
            .map(|((_, source), _)| source.clone())
            .collect()
    }
    /// Save every sprite with unsaved edits; stops at the first that fails.
    pub(super) fn save_unsaved(&mut self) -> Result<(), String> {
        for ((_, source), draft) in &mut self.docs {
            if draft.definition != draft.synchronized || draft.doc.dirty() {
                draft.save().map_err(|e| format!("{source}: {e}"))?;
            }
        }
        Ok(())
    }
    /// Drop unsaved edits; the files on disk are unchanged and reopen as saved.
    pub(super) fn discard_unsaved(&mut self) {
        self.docs
            .retain(|_, d| !(d.definition != d.synchronized || d.doc.dirty()));
        if self
            .selected
            .as_ref()
            .is_some_and(|key| !self.docs.contains_key(key))
        {
            self.selected = None;
        }
    }
    fn select(&mut self, root: &Path, doc: SpriteDocument) -> Result<(), String> {
        let key = (root.to_owned(), doc.source().to_owned());
        let d = self
            .docs
            .entry(key.clone())
            .or_insert_with(|| Draft::new(doc));
        if d.preview.is_none() && d.definition != Value::Null {
            d.apply(true)?;
        }
        self.tile_view = None;
        self.tile_frame = 0;
        self.target = key.1.clone();
        self.selected = Some(key);
        Ok(())
    }
    pub(super) fn drop_files(&mut self, root: &Path, paths: &[PathBuf]) -> Result<(), String> {
        if paths.is_empty() || paths.len() > 256 {
            return Err("drop 1..256 sprite sources".into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        if paths.len() == 1
            && let Ok(inside) = paths[0]
                .canonicalize()
                .map_err(|e| e.to_string())?
                .strip_prefix(&root)
        {
            let logical = inside.to_string_lossy().replace('\\', "/");
            if asset_path(&logical) {
                return self.select(&root, SpriteDocument::open(&root, &logical)?);
            }
        }
        let mut files = Vec::new();
        let mut left = 64 * 1024 * 1024usize;
        for path in paths {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("source filename is not UTF-8")?
                .to_owned();
            let mut bytes = vec![];
            File::open(path)
                .and_then(|f| f.take(left as u64 + 1).read_to_end(&mut bytes))
                .map_err(|e| e.to_string())?;
            left = left.checked_sub(bytes.len()).ok_or("drop exceeds 64 MiB")?;
            files.push(SourceFile { name, bytes });
        }
        let id = paths[0]
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("invalid sprite name")?
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>();
        let doc = SpriteDocument::stage(&root, &id, files)?;
        self.select(&root, doc)
    }
    pub(super) fn error(&mut self, error: String) {
        self.status = error;
    }
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, studio: &mut StudioState, dt: f32) {
        let Some(root) = studio
            .files
            .project_root
            .as_ref()
            .and_then(|p| p.canonicalize().ok())
        else {
            ui.label("Open a project folder to import a sprite.");
            return;
        };
        ui.label("Drop a native Aseprite file, a layered PSD file, a PNG sheet, or an ordered set of PNG/PSD frames.");
        ui.horizontal(|ui| {
            ui.label("Project asset");
            ui.text_edit_singleline(&mut self.target);
            if ui.button("Open sprite").clicked() {
                let result = SpriteDocument::open(&root, &self.target)
                    .and_then(|doc| self.select(&root, doc));
                self.status = result.err().unwrap_or_default();
            }
        });
        if let Some(key) = &self.selected
            && key.0 == root
            && let Some(d) = self.docs.get_mut(key)
        {
            ui.label(d.doc.source());
            for warning in d.preview.iter().flat_map(Preview::webgl2_warnings) {
                ui.colored_label(egui::Color32::from_rgb(230, 170, 60), warning);
            }
            if native(d.doc.source()) {
                layout::native(ui, &mut d.definition, d.preview.as_ref());
            } else {
                layout::png(ui, &mut d.definition, d.preview.as_ref());
                d.picks.draw(ui, &mut d.definition, d.preview.as_ref());
            }
            ui.collapsing("Import JSON", |ui| {
                if ui.button("Load current settings as JSON").clicked() {
                    d.json = serde_json::to_string_pretty(&d.definition).unwrap_or_default();
                }
                ui.text_edit_multiline(&mut d.json);
                if ui.button("Use these settings").clicked() {
                    match serde_json::from_str(&d.json) {
                        Ok(v) => d.definition = v,
                        Err(e) => self.status = e.to_string(),
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("Preview import").clicked() {
                    self.status = d.apply(true).err().unwrap_or_default();
                }
                if ui.button("Apply settings").clicked() {
                    self.status = d
                        .apply(false)
                        .map(|()| "Changes applied".to_owned())
                        .unwrap_or_else(|e| e);
                }
                if ui.button("Save sprite").clicked() {
                    self.status = d
                        .save()
                        .map(|()| format!("Saved {}", d.doc.source()))
                        .unwrap_or_else(|e| e);
                }
                for (button, redo) in [("Undo import", false), ("Redo import", true)] {
                    if ui.button(button).clicked() {
                        self.status = d
                            .doc
                            .undo_redo(d.doc.revision(), redo)
                            .and_then(|()| d.reload())
                            .err()
                            .unwrap_or_default();
                    }
                }
                if ui.button("Reimport source").clicked() {
                    self.status = d.apply(true).err().unwrap_or_default();
                }
            });
            if let Some(err) = d.draw_frame(ui, dt) {
                self.status = err;
            }
            ui.horizontal(|ui| {
                ui.label("Canvas position");
                ui.add(egui::DragValue::new(&mut self.position[0]).prefix("X "));
                ui.add(egui::DragValue::new(&mut self.position[1]).prefix("Y "));
            });
            if let Some(clip) = d.preview.as_ref().and_then(|p| p.clips.get(d.clip))
                && ui
                    .add_enabled(
                        studio.pie.is_none(),
                        egui::Button::new("Save and place sprite on canvas"),
                    )
                    .clicked()
            {
                let sprite = SpriteSource {
                    source: d.doc.source().into(),
                    sheet: clip["sheet"].as_str().unwrap_or_default().into(),
                    clip: clip["id"].as_str().unwrap_or_default().into(),
                };
                self.status = d
                    .save()
                    .and_then(|_| {
                        engine_sprite::project::place_sprite(&root, self.position, sprite)
                    })
                    .and_then(|edit| place(studio, edit))
                    .map(|id| format!("Placed sprite {}", id.0))
                    .unwrap_or_else(|e| e);
            }
            if d.preview
                .as_ref()
                .and_then(|p| p.native.as_ref())
                .and_then(|v| v["tilesets"].as_array())
                .is_some_and(|v| !v.is_empty())
            {
                let hidden = d.definition["include_hidden"].as_bool().unwrap_or(false);
                ui.collapsing("Tile Set import", |ui| {
                    ui.add(egui::DragValue::new(&mut self.tile_frame).prefix("Frame "));
                    if ui.button("Inspect tile layers").clicked() {
                        match d.doc.tilemap(self.tile_frame, hidden, 0, 1) {
                            Ok(v) => self.tile_view = Some(v),
                            Err(e) => {
                                self.tile_view = None;
                                self.status = e;
                            }
                        }
                    }
                    if let Some(v) = &self.tile_view
                        && v["frame"] == self.tile_frame
                        && v["include_hidden"] == hidden
                    {
                        for layer in v["layers"].as_array().into_iter().flatten() {
                            ui.label(format!(
                                "{} · grid {} px · {} cells",
                                layer["name"].as_str().unwrap_or_default(),
                                layer["grid"],
                                layer["cells"]
                            ));
                        }
                    }
                    if ui
                        .add_enabled(
                            studio.pie.is_none(),
                            egui::Button::new("Save and place tilemap on canvas"),
                        )
                        .clicked()
                    {
                        let map = engine_scene::sprite_source::TileSource {
                            source: d.doc.source().into(),
                            frame: self.tile_frame,
                            include_hidden: hidden,
                        };
                        self.status = d
                            .save()
                            .and_then(|_| {
                                engine_sprite::project::place_tilemap(&root, self.position, map)
                            })
                            .and_then(|edit| place(studio, edit))
                            .map(|id| format!("Placed tilemap {}", id.0))
                            .unwrap_or_else(|e| e);
                    }
                });
            }
            if let Some(id) = studio.selected_entity
                && let Some(clip) = d.preview.as_ref().and_then(|p| p.clips.get(d.clip))
                && ui
                    .add_enabled(
                        studio.pie.is_none(),
                        egui::Button::new("Assign clip to selected entity"),
                    )
                    .clicked()
            {
                let s = SpriteSource {
                    source: d.doc.source().into(),
                    sheet: clip["sheet"].as_str().unwrap_or_default().into(),
                    clip: clip["id"].as_str().unwrap_or_default().into(),
                };
                self.status = bind(studio, &root, id, &s)
                    .err()
                    .unwrap_or_else(|| "Assigned sprite animation".into());
            }
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }
}
fn place(
    studio: &mut StudioState,
    edit: engine_scene::command_bus::SceneEdit,
) -> Result<engine_scene::SceneEntityId, String> {
    let id = studio.doc.next_placement_id().map_err(|e| e.to_string())?;
    let tx = SceneTransaction {
        expected_revision: studio.undo.revision(),
        label: "Place imported artwork",
        edits: &[edit],
    };
    tx.run(
        &mut studio.doc,
        &mut studio.undo,
        &studio.registry,
        &studio.prefabs,
        false,
    )
    .map_err(|e| e.to_string())?;
    studio.select_entity(Some(id), false);
    Ok(id)
}
fn bind(
    studio: &mut StudioState,
    root: &Path,
    entity: engine_scene::SceneEntityId,
    selection: &SpriteSource,
) -> Result<(), String> {
    let edits = engine_sprite::project::binding(root, entity, selection)?;
    let tx = SceneTransaction {
        expected_revision: studio.undo.revision(),
        label: "Bind sprite animation",
        edits: &edits,
    };
    tx.run(
        &mut studio.doc,
        &mut studio.undo,
        &studio.registry,
        &studio.prefabs,
        false,
    )
    .map_err(|e| format!("{e:?}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const ASE: &[u8] = include_bytes!("../../../../testdata/aseprite/basic-16x16.aseprite");
    const PNG: &[u8] = include_bytes!("../../../../testdata/aseprite/basic-16x16.png");

    #[test]
    fn settings_and_applied_edits_are_unsaved_until_saved_or_discarded() {
        let project = tempfile::tempdir().unwrap();
        let ase = project.path().join("hero.aseprite");
        std::fs::write(&ase, ASE).unwrap();
        let mut panel = Panel::default();
        panel.drop_files(project.path(), &[ase]).unwrap();
        panel.save_unsaved().unwrap();
        assert!(panel.unsaved().is_empty(), "a saved asset is clean");
        let key = panel.selected.clone().unwrap();
        panel.docs.get_mut(&key).unwrap().definition["padding"] = json!(2);
        assert_eq!(panel.unsaved(), ["hero.aseprite"]);
        panel.docs.get_mut(&key).unwrap().apply(false).unwrap();
        assert_eq!(
            panel.unsaved(),
            ["hero.aseprite"],
            "applied but unsaved revisions are unsaved work"
        );
        panel.save_unsaved().unwrap();
        assert!(panel.unsaved().is_empty());

        panel.docs.get_mut(&key).unwrap().definition["padding"] = json!(3);
        panel.discard_unsaved();
        assert!(panel.unsaved().is_empty());
        assert!(panel.selected.is_none());
    }

    #[test]
    fn dropped_aseprite_reimports_the_actual_export_and_persists_a_clip_binding() {
        let project = tempfile::tempdir().unwrap();
        let inbox = tempfile::tempdir().unwrap();
        let src = inbox.path().join("pilot.aseprite");
        std::fs::write(&src, ASE).unwrap();
        let mut panel = Panel::default();
        panel.drop_files(project.path(), &[src]).unwrap();
        let draft = panel
            .docs
            .get_mut(panel.selected.as_ref().unwrap())
            .unwrap();
        draft.definition["trim"] = json!(false);
        draft.definition["padding"] = json!(0);
        draft.apply(true).unwrap();
        assert!(!project.path().join(draft.doc.source()).exists());
        draft.save().unwrap();
        let p = draft.doc.preview().unwrap();
        let frame = &p.frames[0];
        let [x, y, w, h]: [u32; 4] = serde_json::from_value(frame["rect"].clone()).unwrap();
        let reference = engine_assets::ImageAsset::from_png_bytes(PNG).unwrap();
        assert_eq!((w, h), (16, 16));
        let page = &p.pages[frame["page"].as_u64().unwrap() as usize];
        for iy in 0..h {
            let row = ((iy + y) * page.width + x) as usize * 4;
            for ix in 0..w as usize {
                let offset = (iy as usize * w as usize + ix) * 4;
                let expected = &reference.rgba8[offset..offset + 4];
                let got = &page.rgba8[row + ix * 4..row + ix * 4 + 4];
                assert_eq!(got[3], expected[3]);
                if expected[3] > 0 {
                    assert_eq!(got, expected);
                }
            }
        }
        let mut studio = StudioState::new_with_sample();
        let entity = *studio.doc.entities.keys().next().unwrap();
        let selection = SpriteSource {
            source: draft.doc.source().into(),
            sheet: "merged".into(),
            clip: p.clips[0]["id"].as_str().unwrap().into(),
        };
        bind(&mut studio, project.path(), entity, &selection).unwrap();
        assert_eq!(
            studio.doc.entities[&entity].components[engine_scene::sprite_source::COMPONENT],
            json!(selection)
        );
        studio.doc = engine_scene::SceneDocument::new_template("Empty", 16);
        studio.undo = engine_scene::UndoStack::new();
        let id = place(
            &mut studio,
            engine_sprite::project::place_sprite(project.path(), [25., -7.], selection.clone())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(studio.selected_entity, Some(id));
        assert_eq!(
            studio.doc.entities[&id].components["engine.transform"]["xy"],
            json!([25., -7.])
        );
        studio
            .undo
            .undo(&mut studio.doc, &studio.registry, &studio.prefabs)
            .unwrap();
        assert!(studio.doc.entities.is_empty());
        studio
            .undo
            .redo(&mut studio.doc, &studio.registry, &studio.prefabs)
            .unwrap();
        assert_eq!(
            studio.doc.entities[&id].components[engine_scene::sprite_source::COMPONENT],
            json!(selection)
        );
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            assert!(draft.draw_frame(ui, 0.016).is_none());
        });
        output.textures_delta.clear();
        assert_eq!(draft.textures.len(), 1);
    }

    #[test]
    fn studio_hitbox_editor_commits_undoable_frame_and_clip_rectangles_for_native_and_png() {
        use engine_sprite::project::{Hitbox, HitboxScope};
        let project = tempfile::tempdir().unwrap();
        let ase = project.path().join("hero.aseprite");
        std::fs::write(&ase, ASE).unwrap();
        let mut panel = Panel::default();
        panel.drop_files(project.path(), &[ase]).unwrap();
        let draft = panel
            .docs
            .get_mut(panel.selected.as_ref().unwrap())
            .unwrap();
        // Clip fallback on untagged native Aseprite ("default").
        draft
            .commit_hitbox_edit(Edit::SetHitboxes {
                scope: HitboxScope::Clip,
                key: "default".into(),
                rectangles: Some(vec![Hitbox {
                    id: 0,
                    rect: [2, 2, 12, 12],
                    sensor: false,
                }]),
            })
            .unwrap();
        assert_eq!(draft.doc.revision(), 1);
        assert_eq!(draft.definition["hitboxes"]["clips"]["default"][0]["id"], 0);
        // Frame override with sensor rectangle.
        draft
            .commit_hitbox_edit(Edit::SetHitboxes {
                scope: HitboxScope::Frame,
                key: "0".into(),
                rectangles: Some(vec![
                    Hitbox {
                        id: 0,
                        rect: [2, 2, 12, 12],
                        sensor: false,
                    },
                    Hitbox {
                        id: 1,
                        rect: [10, 4, 6, 8],
                        sensor: true,
                    },
                ]),
            })
            .unwrap();
        assert_eq!(draft.doc.revision(), 2);
        // Reject unknown frame target cleanly without advancing revision.
        assert!(
            draft
                .commit_hitbox_edit(Edit::SetHitboxes {
                    scope: HitboxScope::Frame,
                    key: "99".into(),
                    rectangles: Some(vec![Hitbox {
                        id: 0,
                        rect: [0, 0, 4, 4],
                        sensor: false,
                    }]),
                })
                .is_err()
        );
        assert_eq!(draft.doc.revision(), 2);
        // Render interactive canvas and hitbox controls in headless egui.
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            assert!(draft.draw_frame(ui, 0.016).is_none());
        });
        output.textures_delta.clear();
        // Undo reverts frame override while keeping clip fallback.
        draft.doc.undo_redo(draft.doc.revision(), false).unwrap();
        draft.reload().unwrap();
        assert!(draft.definition["hitboxes"]["frames"].is_null());
        assert_eq!(draft.definition["hitboxes"]["clips"]["default"][0]["id"], 0);
        // Redo and persist, then reopen from disk through shared SpriteDocument.
        draft.doc.undo_redo(draft.doc.revision(), true).unwrap();
        draft.reload().unwrap();
        draft.save().unwrap();
        let reopened = SpriteDocument::open(project.path(), "hero.aseprite").unwrap();
        assert_eq!(
            reopened.definition().unwrap()["hitboxes"],
            draft.definition["hitboxes"]
        );
    }

    #[test]
    fn dropped_png_sheet_uses_row_columns_margins_and_stable_ordered_timing() {
        let project = tempfile::tempdir().unwrap();
        let png = project.path().join("tiles.png");
        std::fs::write(&png, PNG).unwrap();
        let mut panel = Panel::default();
        panel.drop_files(project.path(), &[png]).unwrap();
        let draft = panel
            .docs
            .get_mut(panel.selected.as_ref().unwrap())
            .unwrap();
        draft.definition["layout"] =
            json!({"kind":"sheet","source":"image_0","grid":{"kind":"count","columns":2,"rows":2}});
        draft.definition["clips"] = json!([{"id":"turn","name":"Turn","frames":[{"frame":"image_0@1,1","duration_ms":30},{"frame":"image_0@0,0","duration_ms":90}]}]);
        draft.apply(true).unwrap();
        let p = draft.preview.as_ref().unwrap();
        assert_eq!(p.catalog.len(), 4);
        assert_eq!(p.frames[0]["id"], "image_0@1,1");
        assert_eq!(p.frames[1]["duration_ms"], 90);
        draft.save().unwrap();
        let asset = project.path().join(draft.doc.source());
        assert!(asset.exists());
        draft.doc.undo_redo(draft.doc.revision(), false).unwrap();
        draft.reload().unwrap();
        draft.save().unwrap();
        assert!(!asset.exists());
    }

    #[test]
    fn dropped_layered_psd_previews_layers_switches_to_psd_layers_saves_and_places() {
        use engine_sprite_import::{PsdBlendMode, PsdWriteEntry, encode_psd_rgba8};

        let solid = |rgba: [u8; 4], w: usize, h: usize| -> Vec<u8> {
            let mut out = Vec::with_capacity(w * h * 4);
            for _ in 0..(w * h) {
                out.extend_from_slice(&rgba);
            }
            out
        };
        let body = solid([210, 72, 64, 255], 16, 16);
        let helm = solid([52, 188, 240, 255], 8, 6);
        let guide = solid([255, 0, 255, 255], 16, 16);
        let psd = encode_psd_rgba8(
            16,
            16,
            &[
                PsdWriteEntry::Pixel {
                    name: "Body",
                    left: 0,
                    top: 0,
                    width: 16,
                    height: 16,
                    opacity: 255,
                    visible: true,
                    blend: PsdBlendMode::Normal,
                    rgba8: &body,
                },
                PsdWriteEntry::GroupEnd,
                PsdWriteEntry::Pixel {
                    name: "Helmet",
                    left: 4,
                    top: 0,
                    width: 8,
                    height: 6,
                    opacity: 255,
                    visible: true,
                    blend: PsdBlendMode::Normal,
                    rgba8: &helm,
                },
                PsdWriteEntry::GroupHeader {
                    name: "Armor",
                    visible: true,
                    opacity: 255,
                },
                PsdWriteEntry::Pixel {
                    name: "Guide",
                    left: 0,
                    top: 0,
                    width: 16,
                    height: 16,
                    opacity: 255,
                    visible: false,
                    blend: PsdBlendMode::Normal,
                    rgba8: &guide,
                },
            ],
            true,
        )
        .unwrap();

        let project = tempfile::tempdir().unwrap();
        let inbox = tempfile::tempdir().unwrap();
        let src = inbox.path().join("knight.psd");
        std::fs::write(&src, &psd).unwrap();

        let mut panel = Panel::default();
        panel.drop_files(project.path(), &[src]).unwrap();
        let draft = panel
            .docs
            .get_mut(panel.selected.as_ref().unwrap())
            .unwrap();
        let p = draft.preview.as_ref().unwrap();
        assert_eq!(p.layers.len(), 4);
        assert_eq!(p.layers[0]["key"], "Guide");
        assert_eq!(p.layers[0]["visible"], false);
        assert_eq!(p.layers[1]["key"], "Armor");
        assert_eq!(p.layers[2]["key"], "Armor/Helmet");
        assert_eq!(p.layers[3]["key"], "Body");

        // Switch to psd_layers layout extracting visible pixel layers as frames.
        draft.definition["layout"] =
            json!({"kind": "psd_layers", "source": "image_0", "include_hidden": false});
        draft.apply(false).unwrap();
        let p2 = draft.preview.as_ref().unwrap();
        assert_eq!(p2.catalog.len(), 2);
        assert_eq!(p2.catalog[0]["id"], "image_0@Body");
        assert_eq!(p2.catalog[1]["id"], "image_0@Armor/Helmet");

        // Save and place on an empty scene cleanly.
        draft.save().unwrap();
        let mut studio = StudioState::new_with_sample();
        studio.doc = engine_scene::SceneDocument::new_template("PsdStage", 16);
        studio.undo = engine_scene::UndoStack::new();
        let selection = SpriteSource {
            source: draft.doc.source().into(),
            sheet: "merged".into(),
            clip: "default".into(),
        };
        let id = place(
            &mut studio,
            engine_sprite::project::place_sprite(project.path(), [32., 48.], selection).unwrap(),
        )
        .unwrap();
        assert_eq!(studio.selected_entity, Some(id));
        assert!(project.path().join("sprites/knight/knight.psd").is_file());
        assert!(
            project
                .path()
                .join("sprites/knight/knight.sprite.json")
                .is_file()
        );
    }
}
