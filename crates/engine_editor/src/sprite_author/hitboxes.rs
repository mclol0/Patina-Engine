//! Interactive untrimmed-frame hitbox rectangle editor backed by shared `Edit::SetHitboxes` commands.
use engine_sprite::project::{Edit, Hitbox, HitboxScope, Hitboxes};
use serde_json::Value;

pub(super) struct FrameView<'a> {
    pub frame_id: &'a str,
    pub clip_id: &'a str,
    pub texture: &'a egui::TextureHandle,
    pub uv: egui::Rect,
    pub rect: [u32; 4],
    pub source_size: [u32; 2],
    pub trim_offset: [f32; 2],
    pub pivot: [f32; 2],
}

#[derive(Default)]
pub(super) struct HitboxEditor {
    pub scope: HitboxScope,
    pub selected: Option<u16>,
    pub draw_sensor: bool,
    drag_start: Option<[i32; 2]>,
    drag_current: Option<[i32; 2]>,
}

fn parse_hitboxes(definition: &Value) -> Hitboxes {
    definition
        .get("hitboxes")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn next_hitbox_id(rects: &[Hitbox]) -> Option<u16> {
    (0..=u16::MAX).find(|id| !rects.iter().any(|r| r.id == *id))
}

fn pixel_from_pos(pos: egui::Pos2, origin: egui::Pos2, scale: f32) -> [i32; 2] {
    let rel = (pos - origin) / scale;
    [
        (rel.x.floor() as i32).clamp(-65_536, 65_536),
        (rel.y.floor() as i32).clamp(-65_536, 65_536),
    ]
}

fn rect_from_drag(a: [i32; 2], b: [i32; 2]) -> Option<[i32; 4]> {
    let min_x = a[0].min(b[0]);
    let min_y = a[1].min(b[1]);
    let max_x = a[0].max(b[0]) + 1;
    let max_y = a[1].max(b[1]) + 1;
    let w = max_x - min_x;
    let h = max_y - min_y;
    (w >= 1 && h >= 1 && w <= 65_536 && h <= 65_536).then_some([min_x, min_y, w, h])
}

impl HitboxEditor {
    /// Draw the untrimmed sprite frame with pivot crosshair and interactive hitbox rectangles.
    /// Returns a shared [`Edit::SetHitboxes`] command when a drag completes.
    pub(super) fn draw_canvas(
        &mut self,
        ui: &mut egui::Ui,
        definition: &Value,
        view: &FrameView<'_>,
    ) -> Option<Edit> {
        let hitboxes = parse_hitboxes(definition);
        let sw = view.source_size[0].max(1) as f32;
        let sh = view.source_size[1].max(1) as f32;
        let scale = (192.0 / sw.max(sh)).clamp(1.0, 12.0);
        let canvas_size = egui::vec2(sw * scale, sh * scale);
        let (canvas, response) = ui.allocate_exact_size(canvas_size, egui::Sense::click_and_drag());
        let painter = ui.painter_at(canvas);

        // Untrimmed frame backing and border.
        painter.rect_filled(canvas, 0.0, egui::Color32::from_rgb(28, 30, 36));
        painter.rect_stroke(
            canvas,
            0.0,
            egui::Stroke::new(1.0, egui::Color32::from_rgb(76, 82, 96)),
            egui::StrokeKind::Inside,
        );

        // Trimmed pixels placed at trim_offset inside the untrimmed source frame.
        let sprite_min =
            canvas.min + egui::vec2(view.trim_offset[0] * scale, view.trim_offset[1] * scale);
        let sprite_size = egui::vec2(
            view.rect[2].max(1) as f32 * scale,
            view.rect[3].max(1) as f32 * scale,
        );
        painter.image(
            view.texture.id(),
            egui::Rect::from_min_size(sprite_min, sprite_size),
            view.uv,
            egui::Color32::WHITE,
        );

        // Pivot crosshair in untrimmed coordinates.
        let pivot_pos = canvas.min + egui::vec2(view.pivot[0] * scale, view.pivot[1] * scale);
        let cross = egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(230, 230, 255, 190),
        );
        painter.line_segment(
            [
                pivot_pos - egui::vec2(5.0, 0.0),
                pivot_pos + egui::vec2(5.0, 0.0),
            ],
            cross,
        );
        painter.line_segment(
            [
                pivot_pos - egui::vec2(0.0, 5.0),
                pivot_pos + egui::vec2(0.0, 5.0),
            ],
            cross,
        );

        let (active_rects, inherited) = self.visible_rects(&hitboxes, view.frame_id, view.clip_id);
        for hb in active_rects {
            let [x, y, w, h] = hb.rect;
            let r = egui::Rect::from_min_size(
                canvas.min + egui::vec2(x as f32 * scale, y as f32 * scale),
                egui::vec2(w as f32 * scale, h as f32 * scale),
            );
            let selected = !inherited && self.selected == Some(hb.id);
            let (fill, stroke) = match (hb.sensor, inherited, selected) {
                (_, _, true) => (
                    egui::Color32::from_rgba_unmultiplied(255, 235, 90, 48),
                    egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 240, 80)),
                ),
                (true, true, false) => (
                    egui::Color32::from_rgba_unmultiplied(255, 180, 64, 24),
                    egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 180, 64, 150),
                    ),
                ),
                (false, true, false) => (
                    egui::Color32::from_rgba_unmultiplied(64, 196, 255, 24),
                    egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(64, 196, 255, 150),
                    ),
                ),
                (true, false, false) => (
                    egui::Color32::from_rgba_unmultiplied(255, 180, 64, 48),
                    egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 180, 64)),
                ),
                (false, false, false) => (
                    egui::Color32::from_rgba_unmultiplied(64, 196, 255, 48),
                    egui::Stroke::new(1.5, egui::Color32::from_rgb(64, 196, 255)),
                ),
            };
            painter.rect_filled(r, 0.0, fill);
            painter.rect_stroke(r, 0.0, stroke, egui::StrokeKind::Inside);
        }

        // Click to select an existing rectangle under the pointer.
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let [px, py] = pixel_from_pos(pos, canvas.min, scale);
            self.selected = active_rects
                .iter()
                .rev()
                .find(|hb| {
                    let [x, y, w, h] = hb.rect;
                    px >= x && px < x + w && py >= y && py < y + h
                })
                .map(|hb| hb.id);
        }

        // Drag on canvas to draw a new rectangle.
        let mut edit = None;
        if response.drag_started()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let px = pixel_from_pos(pos, canvas.min, scale);
            self.drag_start = Some(px);
            self.drag_current = Some(px);
        }
        if response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.drag_current = Some(pixel_from_pos(pos, canvas.min, scale));
        }
        if let (Some(a), Some(b)) = (self.drag_start, self.drag_current)
            && let Some([x, y, w, h]) = rect_from_drag(a, b)
        {
            let preview_rect = egui::Rect::from_min_size(
                canvas.min + egui::vec2(x as f32 * scale, y as f32 * scale),
                egui::vec2(w as f32 * scale, h as f32 * scale),
            );
            let color = if self.draw_sensor {
                egui::Color32::from_rgb(255, 195, 90)
            } else {
                egui::Color32::from_rgb(100, 220, 255)
            };
            painter.rect_stroke(
                preview_rect,
                0.0,
                egui::Stroke::new(2.0, color),
                egui::StrokeKind::Inside,
            );
        }
        if response.drag_stopped()
            && let (Some(a), Some(b)) = (self.drag_start.take(), self.drag_current.take())
            && let Some(rect) = rect_from_drag(a, b)
        {
            edit = self.append_rect(&hitboxes, view.frame_id, view.clip_id, rect);
        }
        edit
    }

    /// Draw scope controls and per-rectangle editors. Returns a shared [`Edit::SetHitboxes`]
    /// command whenever the user adds, removes, edits, suppresses or clears hitboxes.
    pub(super) fn draw_controls(
        &mut self,
        ui: &mut egui::Ui,
        definition: &Value,
        frame_id: &str,
        clip_id: &str,
        source_size: [u32; 2],
    ) -> Option<Edit> {
        let hitboxes = parse_hitboxes(definition);
        let mut edit = None;
        ui.collapsing("Collision hitboxes", |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut self.scope,
                    HitboxScope::Frame,
                    format!("Frame ({frame_id})"),
                );
                ui.selectable_value(
                    &mut self.scope,
                    HitboxScope::Clip,
                    format!("Clip ({clip_id})"),
                );
            });
            ui.checkbox(&mut self.draw_sensor, "Draw new rectangles as sensor");
            let key = match self.scope {
                HitboxScope::Frame => frame_id,
                HitboxScope::Clip => clip_id,
            };
            let explicit = match self.scope {
                HitboxScope::Frame => hitboxes.frames.get(frame_id),
                HitboxScope::Clip => hitboxes.clips.get(clip_id),
            };
            let inherited_clip = hitboxes.clips.get(clip_id);
            match (self.scope, explicit, inherited_clip) {
                (HitboxScope::Frame, Some(list), _) if list.is_empty() => {
                    ui.label("Frame suppresses clip hitboxes (0 active rectangles).");
                }
                (HitboxScope::Frame, Some(list), _) => {
                    ui.label(format!(
                        "Frame override ({} rectangle{}).",
                        list.len(),
                        if list.len() == 1 { "" } else { "s" }
                    ));
                }
                (HitboxScope::Frame, None, Some(list)) => {
                    ui.label(format!(
                        "Inheriting {} clip rectangle{} from {clip_id}.",
                        list.len(),
                        if list.len() == 1 { "" } else { "s" }
                    ));
                }
                (HitboxScope::Frame, None, None) => {
                    ui.label("No hitboxes on this frame or clip. Drag on the preview or click Add hitbox.");
                }
                (HitboxScope::Clip, Some(list), _) => {
                    ui.label(format!(
                        "Clip fallback ({} rectangle{}).",
                        list.len(),
                        if list.len() == 1 { "" } else { "s" }
                    ));
                }
                (HitboxScope::Clip, None, _) => {
                    ui.label("No clip hitboxes. Drag on the preview or click Add hitbox.");
                }
            }

            ui.horizontal_wrapped(|ui| {
                let default_w = (source_size[0] as i32).clamp(1, 65_536);
                let default_h = (source_size[1] as i32).clamp(1, 65_536);
                if ui.button("Add hitbox").clicked() {
                    edit = self.append_rect(
                        &hitboxes,
                        frame_id,
                        clip_id,
                        [0, 0, default_w, default_h],
                    );
                }
                if self.scope == HitboxScope::Frame {
                    if explicit.is_none()
                        && let Some(clip_rects) = inherited_clip
                        && !clip_rects.is_empty()
                        && ui.button("Copy clip to frame").clicked()
                    {
                        edit = Some(Edit::SetHitboxes {
                            scope: HitboxScope::Frame,
                            key: frame_id.to_owned(),
                            rectangles: Some(clip_rects.clone()),
                        });
                    }
                    if explicit.is_none_or(|list| !list.is_empty())
                        && ui.button("Suppress clip on frame").clicked()
                    {
                        edit = Some(Edit::SetHitboxes {
                            scope: HitboxScope::Frame,
                            key: frame_id.to_owned(),
                            rectangles: Some(Vec::new()),
                        });
                    }
                    if explicit.is_some() && ui.button("Inherit clip").clicked() {
                        edit = Some(Edit::SetHitboxes {
                            scope: HitboxScope::Frame,
                            key: frame_id.to_owned(),
                            rectangles: None,
                        });
                    }
                } else if explicit.is_some() && ui.button("Clear clip hitboxes").clicked() {
                    edit = Some(Edit::SetHitboxes {
                        scope: HitboxScope::Clip,
                        key: clip_id.to_owned(),
                        rectangles: None,
                    });
                }
            });

            if let Some(list) = explicit
                && !list.is_empty()
            {
                let mut updated = list.clone();
                let mut changed = false;
                let mut remove = None;
                for (i, hb) in updated.iter_mut().enumerate() {
                    ui.push_id(hb.id, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let is_sel = self.selected == Some(hb.id);
                            if ui
                                .selectable_label(is_sel, format!("#{}", hb.id))
                                .clicked()
                            {
                                self.selected = Some(hb.id);
                            }
                            let x = ui
                                .add(
                                    egui::DragValue::new(&mut hb.rect[0])
                                        .prefix("x ")
                                        .range(-65_536..=65_536),
                                )
                                .changed();
                            let y = ui
                                .add(
                                    egui::DragValue::new(&mut hb.rect[1])
                                        .prefix("y ")
                                        .range(-65_536..=65_536),
                                )
                                .changed();
                            let w = ui
                                .add(
                                    egui::DragValue::new(&mut hb.rect[2])
                                        .prefix("w ")
                                        .range(1..=65_536),
                                )
                                .changed();
                            let h = ui
                                .add(
                                    egui::DragValue::new(&mut hb.rect[3])
                                        .prefix("h ")
                                        .range(1..=65_536),
                                )
                                .changed();
                            let sensor = ui.checkbox(&mut hb.sensor, "Sensor").changed();
                            if x || y || w || h || sensor {
                                self.selected = Some(hb.id);
                                changed = true;
                            }
                            if ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                }
                if let Some(i) = remove {
                    let removed = updated.remove(i);
                    if self.selected == Some(removed.id) {
                        self.selected = None;
                    }
                    let next = if self.scope == HitboxScope::Clip && updated.is_empty() {
                        None
                    } else {
                        Some(updated)
                    };
                    edit = Some(Edit::SetHitboxes {
                        scope: self.scope,
                        key: key.to_owned(),
                        rectangles: next,
                    });
                } else if changed {
                    edit = Some(Edit::SetHitboxes {
                        scope: self.scope,
                        key: key.to_owned(),
                        rectangles: Some(updated),
                    });
                }
            }
        });
        edit
    }

    fn visible_rects<'a>(
        &self,
        hitboxes: &'a Hitboxes,
        frame_id: &str,
        clip_id: &str,
    ) -> (&'a [Hitbox], bool) {
        match self.scope {
            HitboxScope::Frame => {
                if let Some(list) = hitboxes.frames.get(frame_id) {
                    (list.as_slice(), false)
                } else if let Some(list) = hitboxes.clips.get(clip_id) {
                    (list.as_slice(), true)
                } else {
                    (&[], false)
                }
            }
            HitboxScope::Clip => (
                hitboxes
                    .clips
                    .get(clip_id)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                false,
            ),
        }
    }

    fn append_rect(
        &mut self,
        hitboxes: &Hitboxes,
        frame_id: &str,
        clip_id: &str,
        rect: [i32; 4],
    ) -> Option<Edit> {
        let (key, mut list) = match self.scope {
            HitboxScope::Frame => (
                frame_id.to_owned(),
                hitboxes
                    .frames
                    .get(frame_id)
                    .or_else(|| hitboxes.clips.get(clip_id))
                    .cloned()
                    .unwrap_or_default(),
            ),
            HitboxScope::Clip => (
                clip_id.to_owned(),
                hitboxes.clips.get(clip_id).cloned().unwrap_or_default(),
            ),
        };
        if list.len() >= 16 {
            return None;
        }
        let id = next_hitbox_id(&list)?;
        list.push(Hitbox {
            id,
            rect,
            sensor: self.draw_sensor,
        });
        self.selected = Some(id);
        Some(Edit::SetHitboxes {
            scope: self.scope,
            key,
            rectangles: Some(list),
        })
    }
}
