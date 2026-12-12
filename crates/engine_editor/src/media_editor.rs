//! Asset tabs use the runtime image/clip and audio decoders. Sound loops are authored as
//! half-open source frame intervals, independent of device sample rate and channel count.
use crate::loop_draft::{LoopDraft, read_optional};
use crate::sprite_import::{ImportedSprite, draw_preview};
use crate::{ProjectItemKind, StudioState};
use egui::{TextureHandle, Ui};
use engine_assets::{AssetEvent, AssetServer, AudioAsset, AudioFormat, AudioLoopMeta};
use engine_audio::{Audio, AudioSettings, AudioStatus, Fade, Sound, decode_audio, encode_wav};
use engine_core::{EventReader, Resources};

use std::fs;

use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct MediaPreview {
    path: Option<PathBuf>,
    loaded: Option<Result<Media, String>>,
}
enum Media {
    Sprite(Box<ImportedSprite>, Option<TextureHandle>),
    Sound(Box<LoopPanel>),
}
struct LoopPlayback {
    range: [u64; 2],
    audio: Audio,
    res: Resources,
    reader: EventReader<AssetEvent<AudioAsset>>,
}
impl Drop for LoopPlayback {
    fn drop(&mut self) {
        self.audio.stop_all();
    }
}

struct LoopPanel {
    sound: Sound,

    playback: Option<LoopPlayback>,
    error: Option<String>,
}

impl LoopPanel {
    fn load(path: &Path) -> Result<(Self, LoopDraft), String> {
        let sidecar = path.with_added_extension("meta.json");
        let original = read_optional(&sidecar)?;
        let meta: Option<AudioLoopMeta> = original
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|e| e.to_string())?;
        let format = if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("wav"))
        {
            AudioFormat::Wav
        } else {
            AudioFormat::OggVorbis
        };
        let sound = decode_audio(
            &fs::read(path).map_err(|e| e.to_string())?,
            format,
            meta.as_ref(),
        )
        .map_err(|e| e.to_string())?;
        let (start, end) = sound.loop_frames.unwrap_or((0, sound.frames()));
        let draft = LoopDraft::new([start, end], sound.frames(), original, sidecar);
        Ok((
            Self {
                sound,
                playback: None,
                error: None,
            },
            draft,
        ))
    }
    fn preview_asset(&self, draft: &LoopDraft) -> Result<AudioAsset, String> {
        draft.validate()?;
        if draft.range[1] > self.sound.frames() {
            return Err("The source track length changed. Reopen the tab.".into());
        }
        let c = usize::from(self.sound.channels);
        let samples =
            &self.sound.samples[(draft.range[0] as usize) * c..(draft.range[1] as usize) * c];
        Ok(AudioAsset {
            path: "preview.wav".into(),
            format: AudioFormat::Wav,
            bytes: encode_wav(samples, self.sound.channels, self.sound.sample_rate),
            loop_meta: draft
                .original
                .as_deref()
                .and_then(|s| serde_json::from_str::<AudioLoopMeta>(s).ok())
                .map(|m| AudioLoopMeta {
                    volume_db: m.volume_db,
                    ..Default::default()
                }),
        })
    }
    fn play(&mut self, draft: &LoopDraft) -> Result<(), String> {
        let asset = self.preview_asset(draft)?;
        let mut assets = AssetServer::default();
        let handle = assets.insert(asset);
        let mut res = Resources::new();
        res.insert(assets);
        let mut audio = Audio::new(AudioSettings {
            max_decoded_bytes: self.sound.samples.len() * size_of::<f32>(),
            ..Default::default()
        });
        audio.set_music(handle, Fade::NONE);
        self.playback = Some(LoopPlayback {
            range: draft.range,
            audio,
            res,
            reader: Default::default(),
        });
        Ok(())
    }
    fn draw(&mut self, ui: &mut Ui, draft: &mut LoopDraft) {
        ui.label(format!(
            "{} Hz · {} channel{} · {:.2} s",
            self.sound.sample_rate,
            self.sound.channels,
            if self.sound.channels == 1 { "" } else { "s" },
            self.sound.duration_secs()
        ));
        ui.horizontal(|ui| {
            for (i, label) in ["Start frame", "End frame (exclusive)"]
                .into_iter()
                .enumerate()
            {
                ui.label(label);
                let mut value = draft.range[i];
                let response =
                    ui.add(egui::DragValue::new(&mut value).range(0..=self.sound.frames()));
                if response.changed() {
                    draft.edit(i, value, response.dragged());
                }
                if response.drag_stopped() {
                    draft.finish_drag();
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Preview loop").clicked() {
                self.error = self.play(draft).err();
            }
            if ui.button("Stop").clicked() {
                self.playback = None;
            }
            if ui.button("Save loop points").clicked() {
                self.error = draft.save().err();
            }
        });
        if self
            .playback
            .as_ref()
            .is_some_and(|p| p.range != draft.range)
        {
            self.playback = None;
        }
        if let Some(play) = &mut self.playback {
            play.audio.update(&play.res, &mut play.reader);
            if play.audio.status() == AudioStatus::Silent {
                ui.label("No audio output device");
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(20));
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }
}
impl MediaPreview {
    pub fn leave(&mut self) {
        self.loaded = None;
        self.path = None;
    }
    pub fn show(
        &mut self,
        root: &mut Ui,
        studio: &mut StudioState,
        relative: &str,
        kind: ProjectItemKind,
        dt: f32,
    ) {
        let Some(project) = &studio.files.project_root else {
            return;
        };
        let path = project.join(relative);
        if self.path.as_ref() != Some(&path) {
            self.loaded = Some(if kind == ProjectItemKind::Sound {
                LoopPanel::load(&path).map(|(s, mut draft)| {
                    if !studio.loop_drafts.contains_key(relative) {
                        if draft.recover() {
                            studio.log(
                                crate::state::LogLevel::Warn,
                                format!(
                                    "Recovered unsaved loop points for `{relative}` from their \
                                     autosave. Save to keep them, or discard to return to the \
                                     file on disk."
                                ),
                            );
                        }
                        studio.loop_drafts.insert(relative.to_owned(), draft);
                    }
                    Media::Sound(Box::new(s))
                })
            } else {
                let json = path.with_extension("json");
                ImportedSprite::load(&path, json.exists().then_some(json.as_path()))
                    .map(|s| Media::Sprite(Box::new(s), None))
            });
            self.path = Some(path);
        }
        egui::CentralPanel::default().show(root, |ui| {
            ui.heading(relative);
            match self.loaded.as_mut().expect("loaded preview") {
                Ok(Media::Sprite(s, texture)) => {
                    let t = texture.get_or_insert_with(|| {
                        ui.ctx().load_texture(
                            relative,
                            s.rgba.clone(),
                            egui::TextureOptions::NEAREST,
                        )
                    });
                    draw_preview(ui, s, t, dt);
                }
                Ok(Media::Sound(s)) => {
                    if let Some(draft) = studio.loop_drafts.get_mut(relative) {
                        s.draw(ui, draft);
                    }
                }
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                }
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsaved_loop_points_are_autosaved_recovered_and_cleared_by_save_or_discard() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let rel = "sounds/pond.wav";
        let src = root.join(rel);
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        let mut studio = StudioState::new_with_sample();
        studio
            .doc
            .save_to_path(&root.join("scenes/meadowbrook.scene.json"))
            .unwrap();
        fs::write(&src, encode_wav(&[0.0; 8], 2, 8000)).unwrap();
        studio.open_project_directory(root).unwrap();
        studio.open_project_file(rel);
        let (_, mut draft) = LoopPanel::load(&src).unwrap();
        draft.edit(0, 1, true);
        draft.edit(0, 2, true);
        draft.finish_drag();
        assert!(draft.dirty());
        studio.loop_drafts.insert(rel.into(), draft);
        assert!(!studio.undo.is_dirty());
        studio.tick_autosave(61.0);
        let sidecar =
            engine_scene::document::autosave_path_for(&src.with_added_extension("meta.json"));
        assert!(sidecar.is_file(), "dirty loop points need a recovery file");

        // Reopened after a crash: the loop comes back unsaved; Discard forgets it.
        let (_, mut again) = LoopPanel::load(&src).unwrap();
        assert!(again.recover());
        assert_eq!(again.range, [2, 4]);
        assert!(again.dirty());
        again.discard();
        assert!(!sidecar.exists());
        let (_, mut fresh) = LoopPanel::load(&src).unwrap();
        assert!(!fresh.recover());

        // Saving clears it too.
        studio.tick_autosave(61.0);
        assert!(sidecar.is_file());
        studio.loop_drafts.get_mut(rel).unwrap().save().unwrap();
        assert!(!sidecar.exists());
    }

    #[test]
    fn loop_history_stays_in_its_tab_and_survives_files_rename_save_and_reopen() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("studio-audio-history-{}", std::process::id()));
        let original = "sounds/pond.wav";
        let renamed = "sounds/creek.wav";
        let src = root.join(original);
        let dst = root.join(renamed);
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        let mut studio = StudioState::new_with_sample();
        studio
            .doc
            .save_to_path(&root.join("scenes/meadowbrook.scene.json"))
            .unwrap();
        fs::write(&src, encode_wav(&[0.0; 8], 2, 8000)).unwrap();
        let meta = src.with_added_extension("meta.json");
        let new_meta = dst.with_added_extension("meta.json");
        fs::write(&meta, r#"{"volume_db":-2}"#).unwrap();
        studio.open_project_directory(&root).unwrap();
        studio
            .place_prefab_at("npc.villager", glam::Vec2::ZERO)
            .unwrap();
        let map_before = studio.doc.clone();
        studio.open_project_file(original);
        let (_, mut draft) = LoopPanel::load(&src).unwrap();
        draft.edit(0, 1, true);
        draft.edit(0, 2, true);
        draft.finish_drag();
        studio.loop_drafts.insert(original.into(), draft);
        assert_eq!(studio.document_history_counts(), (1, 0));
        assert_eq!(studio.document_history_labels(), ["Edit loop points"]);
        studio.undo().unwrap();
        assert_eq!(studio.loop_drafts[original].range, [0, 4]);
        assert_eq!(studio.undo().unwrap(), None);
        assert_eq!(studio.doc, map_before);
        studio.redo().unwrap();
        assert_eq!(studio.loop_drafts[original].range, [2, 4]);

        fs::write(&new_meta, "occupied").unwrap();
        assert!(studio.rename_project_file(original, "creek").is_err());
        assert!(src.is_file() && meta.is_file() && !dst.exists());
        assert_eq!(fs::read_to_string(&new_meta).unwrap(), "occupied");
        fs::remove_file(&new_meta).unwrap();
        assert_eq!(
            studio.rename_project_file(original, "creek").unwrap(),
            renamed
        );
        assert!(studio.is_project_path_dirty(renamed));
        assert!(new_meta.is_file() && !meta.exists());
        fs::write(&meta, "external file").unwrap();
        assert!(studio.undo_file_operation().is_err());
        assert!(dst.is_file() && new_meta.is_file());
        fs::remove_file(&meta).unwrap();
        studio.undo_file_operation().unwrap();
        assert!(studio.is_project_path_dirty(original));
        assert!(meta.is_file() && !new_meta.exists());
        studio.rename_project_file(original, "creek").unwrap();
        studio
            .confirm_save_and_close_tab(studio.files.active_tab)
            .unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&new_meta).unwrap()).unwrap();
        assert_eq!(saved["volume_db"], -2);
        let mut reopened = StudioState::new_with_sample();
        reopened.open_project_directory(&root).unwrap();
        reopened.open_project_file(renamed);
        assert_eq!(
            reopened.files.open_tabs[reopened.files.active_tab].canonical_path(),
            renamed
        );
        assert_eq!(
            LoopPanel::load(&dst).unwrap().0.sound.loop_frames,
            Some((2, 4))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn loop_preview_and_saved_runtime_sidecar_use_identical_stereo_frame_bounds() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("studio-loop-{}.wav", std::process::id()));
        fs::write(
            &p,
            encode_wav(&[0., 0.25, 0.5, -0.5, -0.25, 0.75, 0., 0.], 2, 8000),
        )
        .unwrap();
        let side = p.with_added_extension("meta.json");
        fs::write(
            &side,
            r#"{"volume_db":-2,"project_tag":"stream","loop_start_secs":0}"#,
        )
        .unwrap();
        let (panel, mut draft) = LoopPanel::load(&p).unwrap();
        draft.range = [1, 3];
        let asset = panel.preview_asset(&draft).unwrap();
        let decoded = decode_audio(&asset.bytes, asset.format, asset.loop_meta.as_ref()).unwrap();
        assert_eq!((decoded.channels, decoded.frames()), (2, 2));
        for (a, b) in decoded.samples.iter().zip(&panel.sound.samples[2..6]) {
            assert!((a - b).abs() < 0.0001);
        }
        draft.save().unwrap();
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&side).unwrap()).unwrap();
        assert_eq!(json["project_tag"], "stream");
        assert_eq!(json["volume_db"], -2);
        assert!(json.get("loop_start_secs").is_none());
        assert_eq!(
            LoopPanel::load(&p).unwrap().0.sound.loop_frames,
            Some((1, 3))
        );
        draft.range = [3, 3];
        assert!(draft.save().is_err());
        draft.range = [1, 2];
        fs::write(&side, "{}").unwrap();
        assert!(draft.save().is_err());
        assert_eq!(fs::read_to_string(&side).unwrap(), "{}");
        fs::remove_file(side).unwrap();
        fs::remove_file(p).unwrap();
    }
}
