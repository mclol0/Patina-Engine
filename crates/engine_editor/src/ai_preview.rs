//! Inspector playback of a selected entity's authored brain in the fixed-step Town Day scene.
use engine_ai::preview::{MAX_TOWN_TICKS, TownInspection, TownReplay, TownRole};
use engine_scene::SceneEntityId;
use serde_json::Value;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Panel {
    role: TownRole,
    source: Option<(SceneEntityId, TownRole, Value)>,
    runner: Option<TownReplay>,
    sample: Option<TownInspection>,
    error: Option<String>,
    tick: u32,
    playing: bool,
    fraction: f32,
}

impl Panel {
    pub(crate) fn draw(&mut self, ui: &mut egui::Ui, entity: SceneEntityId, definition: &Value) {
        egui::CollapsingHeader::new("Town Day preview")
            .id_salt(("town_preview", entity.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Preview role");
                    ui.selectable_value(&mut self.role, TownRole::Guard, "Guard");
                    ui.selectable_value(&mut self.role, TownRole::Resident, "Resident");
                });
                self.refresh_source(entity, definition);
                if self.runner.is_some() {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(if self.playing { "Pause" } else { "Play" })
                            .clicked()
                        {
                            self.playing = !self.playing;
                            self.fraction = 0.0;
                            if self.playing && self.tick == MAX_TOWN_TICKS {
                                self.tick = 1;
                            }
                        }
                        if ui
                            .add_enabled(self.tick < MAX_TOWN_TICKS, egui::Button::new("Step"))
                            .clicked()
                        {
                            self.playing = false;
                            self.tick += 1;
                        }
                        let field = egui::DragValue::new(&mut self.tick)
                            .prefix("Tick ")
                            .range(1..=MAX_TOWN_TICKS);
                        if ui.add(field).changed() {
                            self.playing = false;
                        }
                    });
                    if self.playing {
                        self.fraction += ui.input(|i| i.stable_dt).min(0.25) * 30.0;
                        let steps = self.fraction.floor();
                        self.fraction -= steps;
                        self.tick = (self.tick + steps as u32).min(MAX_TOWN_TICKS);
                        self.playing = self.tick < MAX_TOWN_TICKS;
                        ui.ctx()
                            .request_repaint_after(Duration::from_secs_f64(1.0 / 30.0));
                    }
                    self.update_sample();
                }
                if let Some(message) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, message);
                }
                if let Some(sample) = &self.sample {
                    show_sample(ui, sample);
                }
            });
    }
    fn refresh_source(&mut self, entity: SceneEntityId, definition: &Value) {
        if self
            .source
            .as_ref()
            .is_some_and(|(id, role, old)| *id == entity && *role == self.role && old == definition)
        {
            return;
        }
        self.source = Some((entity, self.role, definition.clone()));
        self.tick = self.tick.clamp(1, MAX_TOWN_TICKS);
        self.playing = false;
        self.fraction = 0.0;
        self.sample = None;
        self.error = None;
        let runner = serde_json::from_value(definition.clone())
            .map_err(|e| e.to_string())
            .and_then(|brain| TownReplay::new(self.role, Some(brain)));
        match runner {
            Ok(runner) => self.runner = Some(runner),
            Err(error) => {
                self.runner = None;
                self.error = Some(error);
            }
        }
    }
    fn update_sample(&mut self) {
        if self.sample.as_ref().is_some_and(|s| s.tick == self.tick) {
            return;
        }
        let Some(runner) = self.runner.as_mut() else {
            return;
        };
        match runner.seek(self.tick) {
            Ok(frame) => self.sample = Some(frame),
            Err(error) => {
                self.sample = None;
                self.runner = None;
                self.playing = false;
                self.error = Some(error);
            }
        }
    }
}

fn show_sample(ui: &mut egui::Ui, s: &TownInspection) {
    let [x, y] = s.position.0;
    ui.label(format!(
        "{:02}:{:02} · {} · ({x}, {y}) px",
        s.minute / 60,
        s.minute % 60,
        if s.raining { "Rain" } else { "Clear" }
    ));
    if let Some(d) = s.frame.recent.last() {
        ui.label(format!(
            "Action · {}",
            d.last_action.as_deref().unwrap_or("None")
        ));
        ui.label(format!("Node · {} ({:?})", d.node, d.status));
        ui.collapsing("Decision trace", |ui| {
            for n in &d.trace {
                ui.monospace(format!("{} · {:?}", n.node, n.status));
            }
            for score in &d.scores {
                ui.label(format!(
                    "{} / {} · {}",
                    score.utility, score.child, score.score
                ));
            }
        });
    }
    let p = &s.frame.perception;
    ui.collapsing("Perception", |ui| {
        ui.label(format!(
            "Visible · {}    Rays this tick · {}",
            p.visible, p.rays
        ));
        for (label, observation) in [
            ("Last seen", &p.last_seen),
            ("Last heard", &p.last_heard),
            ("Last hurt", &p.last_hurt),
        ] {
            match observation {
                Some(o) => {
                    let [x, y] = o.pixel.0;
                    ui.label(format!(
                        "{label} · #{} at ({x}, {y}), tick {}",
                        o.source, o.tick
                    ));
                }
                None => {
                    ui.label(format!("{label} · None"));
                }
            }
        }
    });
    ui.collapsing("Blackboard", |ui| {
        for (key, fact) in &s.frame.blackboard {
            ui.monospace(format!("{key} · {fact:?}"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_an_authored_action_replaces_the_live_preview_at_the_selected_tick() {
        let mut panel = Panel {
            tick: 26,
            ..Default::default()
        };
        let id = SceneEntityId(99);
        let guard: Value =
            serde_json::from_str(include_str!("../../../testdata/brains/guard.brain.json"))
                .unwrap();
        panel.refresh_source(id, &guard);
        panel.update_sample();
        let original = serde_json::to_value(panel.sample.as_ref().unwrap()).unwrap();
        assert_eq!(
            original["frame"]["recent"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["last_action"],
            "chase"
        );
        let idle =
            serde_json::json!({"root":"stand","nodes":{"stand":{"type":"action","action":"idle"}}});
        panel.refresh_source(id, &idle);
        panel.update_sample();
        let frame = &panel.sample.as_ref().unwrap().frame;
        assert_eq!(
            frame.recent.last().unwrap().last_action.as_deref(),
            Some("idle")
        );
        panel.refresh_source(id, &guard);
        panel.update_sample();
        assert_eq!(
            serde_json::to_value(panel.sample.as_ref().unwrap()).unwrap(),
            original
        );
    }
}
