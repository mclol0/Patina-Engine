//! Isolated cutscene preview. Neither dragging the cursor nor playing the preview dispatches game cues.
use engine_scene::{
    SceneEntityId,
    timeline::{Player, Timeline},
};
use serde_json::Value;
#[derive(Default)]
pub(super) struct Panel {
    current: Option<(SceneEntityId, Value, Player)>,
    last: Option<f64>,
    fraction: f64,
}
impl Panel {
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, id: SceneEntityId, definition: &Value) {
        egui::CollapsingHeader::new("Cutscene preview")
            .id_salt(("cutscene", id.0))
            .default_open(true)
            .show(ui, |ui| {
                if self
                    .current
                    .as_ref()
                    .is_none_or(|(e, d, _)| *e != id || d != definition)
                {
                    let player = serde_json::from_value::<Timeline>(definition.clone())
                        .map_err(|e| e.to_string())
                        .and_then(|t| Player::new(&t));
                    match player {
                        Ok(p) => self.current = Some((id, definition.clone(), p)),
                        Err(e) => {
                            self.current = None;
                            ui.label(e);
                            return;
                        }
                    }
                    self.last = None;
                    self.fraction = 0.;
                }
                let p = &mut self.current.as_mut().unwrap().2;
                ui.horizontal(|ui| {
                    if ui
                        .button(if p.playing() { "Pause" } else { "Play" })
                        .clicked()
                    {
                        if p.playing() {
                            p.pause();
                        } else if p.tick() == p.duration() {
                            p.restart();
                        } else {
                            p.play();
                        }
                        self.last = None;
                        self.fraction = 0.;
                    }
                    if ui.button("Skip to end").clicked() {
                        p.skip();
                    }
                });
                let mut tick = p.tick();
                if ui
                    .add(egui::Slider::new(&mut tick, 0..=p.duration()).text("Fixed tick"))
                    .changed()
                {
                    p.pause();
                    p.seek(tick).expect("slider is bounded");
                    self.last = None;
                    self.fraction = 0.;
                }
                if p.playing() {
                    let now = ui.input(|i| i.time);
                    if let Some(prev) = self.last.replace(now) {
                        self.fraction += (now - prev).clamp(0., 0.25) * 60.;
                        let whole = self.fraction.floor();
                        p.advance(whole as u32);
                        self.fraction -= whole;
                    }
                    ui.ctx().request_repaint();
                }
                let f = p.snapshot();
                ui.label(format!(
                    "Camera ({:.1}, {:.1})",
                    f.camera.center.x, f.camera.center.y
                ));
                for (actor, pos) in f.transforms {
                    ui.label(format!("{actor} ({:.1}, {:.1})", pos.x, pos.y));
                }
                if let Some(s) = f.subtitle {
                    ui.label(format!("Subtitle · {}", s.key.0));
                }
            });
    }
}
