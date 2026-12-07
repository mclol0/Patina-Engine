//! `egui 0.37` + `egui-wgpu 0.37` + `egui-winit 0.37` implementation of
//! [`engine_render::OverlayPass`] for [`engine_render::RenderPhase::DebugOverlay`] (`ADR-0011` `S1`).
//!
//! Renders:
//! - Subtle corner pill (`REC | F9 Pin`) while unpaused (never present in `frame_clean.png`).
//! - Full interactive world-pinning HUD while [`engine_core::DebugPause`] is active: click/drag
//!   pin reticle, live `plane_xy` / `foot_contact_xy` / `h_assumption` / `PinDescriber` readout,
//!   category pills, note `TextEdit` (tracking keyboard focus so gameplay keys stay dropped),
//!   `Save & Copy ID (Ctrl+Enter)`, **`Export Bundle (.zip)`**, and session pin history.

#[cfg(not(target_arch = "wasm32"))]
use std::cell::RefCell;
use std::collections::HashMap;

use egui::{
    Align, Area, Color32, Context, CornerRadius, Event as EguiEvent, Frame, Id, Key, Layout,
    Margin, Modifiers, Order, PointerButton, Pos2, RawInput, Rect, RichText, Sense, Stroke,
    StrokeKind, TextEdit, vec2,
};
use engine_core::{DebugPause, Resources};
use engine_platform::WindowResource;
use engine_render::{OverlayPass, OverlayRenderContext, wgpu};
use glam::Vec2;

use crate::debug_pins::{DebugPinsController, PinCategory, PinKind, PinSpace};

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static WINIT_EGUI_STATE: RefCell<Option<(Context, egui_winit::State)>> = const { RefCell::new(None) };
}

fn new_overlay_context() -> Context {
    let ctx = Context::default();
    ctx.all_styles_mut(|style| {
        style.animation_time = 0.0;
    });
    ctx
}

/// Forwards a live `winit` [`winit::event::WindowEvent`] into `egui_winit::State` on the window thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn feed_winit_event_to_egui(
    window: &winit::window::Window,
    event: &winit::event::WindowEvent,
) -> bool {
    WINIT_EGUI_STATE.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if borrow.is_none() {
            let ctx = new_overlay_context();
            let state = egui_winit::State::new(
                ctx.clone(),
                egui::ViewportId::ROOT,
                window,
                Some(window.scale_factor() as f32),
                window.theme(),
                Some(4096),
            );
            *borrow = Some((ctx, state));
        }
        if let Some((_ctx, state)) = borrow.as_mut() {
            state.on_window_event(window, event).consumed
        } else {
            false
        }
    })
}

/// `egui-wgpu` overlay pass installed into [`engine_render::Renderer`] via
/// [`engine_render::OverlayPassHook`].
pub struct EguiDebugOverlayPass {
    headless_ctx: Context,
    renderers: HashMap<wgpu::TextureFormat, egui_wgpu::Renderer>,
}

impl Default for EguiDebugOverlayPass {
    fn default() -> Self {
        Self::new()
    }
}

impl EguiDebugOverlayPass {
    /// Creates a new `EguiDebugOverlayPass`.
    pub fn new() -> Self {
        Self {
            headless_ctx: new_overlay_context(),
            renderers: HashMap::new(),
        }
    }
}

impl OverlayPass for EguiDebugOverlayPass {
    fn render(
        &mut self,
        _render_world: &Resources,
        sim_resources: &Resources,
        ctx: OverlayRenderContext<'_>,
    ) -> u32 {
        let Some(controller) = sim_resources.get::<DebugPinsController>() else {
            return 0;
        };
        let paused = DebugPause::is_active(sim_resources);
        if !paused && !controller.show_recording_pill() {
            return 0;
        }

        let ppp = ctx.scale_factor.clamp(0.5, 4.0);
        let screen_points = vec2(
            (ctx.output_size.x.max(1) as f32) / ppp,
            (ctx.output_size.y.max(1) as f32) / ppp,
        );

        let synthetic_events = controller.drain_egui_events(ppp);

        #[cfg(not(target_arch = "wasm32"))]
        let win_handle = sim_resources
            .get::<WindowResource>()
            .map(|w| w.window.clone());

        #[cfg(not(target_arch = "wasm32"))]
        let (active_ctx, mut full_output) = if let Some(window) = win_handle.as_deref() {
            WINIT_EGUI_STATE.with(|slot| {
                let mut borrow = slot.borrow_mut();
                if borrow.is_none() {
                    let ectx = new_overlay_context();
                    let state = egui_winit::State::new(
                        ectx.clone(),
                        egui::ViewportId::ROOT,
                        window,
                        Some(ppp),
                        window.theme(),
                        Some(ctx.device.limits().max_texture_dimension_2d as usize),
                    );
                    *borrow = Some((ectx, state));
                }
                let (ectx, state) = borrow.as_mut().expect("initialized above");
                let mut raw = state.take_egui_input(window);
                raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, screen_points));
                raw.events.extend(synthetic_events);
                let mut out = ectx.run_ui(raw, |root_ui| {
                    draw_overlay_hud(root_ui, controller, paused, ppp);
                });
                if ectx.cumulative_pass_nr() <= 1 {
                    for (id, deltas) in out.textures_delta.set.drain() {
                        let egui_r = self.renderers.entry(ctx.output_format).or_insert_with(|| {
                            egui_wgpu::Renderer::new(
                                ctx.device,
                                ctx.output_format,
                                egui_wgpu::RendererOptions::default(),
                            )
                        });
                        for delta in &deltas {
                            egui_r.update_texture(ctx.device, ctx.queue, id, delta);
                        }
                    }
                    out.textures_delta.clear();
                    let mut raw2 = RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen_points)),
                        ..RawInput::default()
                    };
                    raw2.viewports
                        .entry(egui::ViewportId::ROOT)
                        .or_default()
                        .native_pixels_per_point = Some(ppp);
                    out = ectx.run_ui(raw2, |root_ui| {
                        draw_overlay_hud(root_ui, controller, paused, ppp);
                    });
                }
                state.handle_platform_output(window, out.platform_output.clone());
                (ectx.clone(), out)
            })
        } else {
            let make_raw = |events| {
                let mut r = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen_points)),
                    events,
                    ..RawInput::default()
                };
                r.viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .native_pixels_per_point = Some(ppp);
                r
            };
            let mut out = self
                .headless_ctx
                .run_ui(make_raw(synthetic_events), |root_ui| {
                    draw_overlay_hud(root_ui, controller, paused, ppp);
                });
            if self.headless_ctx.cumulative_pass_nr() <= 1 {
                for (id, deltas) in out.textures_delta.set.drain() {
                    let egui_r = self.renderers.entry(ctx.output_format).or_insert_with(|| {
                        egui_wgpu::Renderer::new(
                            ctx.device,
                            ctx.output_format,
                            egui_wgpu::RendererOptions::default(),
                        )
                    });
                    for delta in &deltas {
                        egui_r.update_texture(ctx.device, ctx.queue, id, delta);
                    }
                }
                out.textures_delta.clear();
                out = self.headless_ctx.run_ui(make_raw(Vec::new()), |root_ui| {
                    draw_overlay_hud(root_ui, controller, paused, ppp);
                });
            }
            (self.headless_ctx.clone(), out)
        };

        #[cfg(target_arch = "wasm32")]
        let (active_ctx, mut full_output) = {
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen_points)),
                events: synthetic_events,
                ..RawInput::default()
            };
            raw.viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(ppp);
            let out = self.headless_ctx.run_ui(raw, |root_ui| {
                draw_overlay_hud(root_ui, controller, paused, ppp);
            });
            (self.headless_ctx.clone(), out)
        };

        let egui_renderer = self.renderers.entry(ctx.output_format).or_insert_with(|| {
            egui_wgpu::Renderer::new(
                ctx.device,
                ctx.output_format,
                egui_wgpu::RendererOptions::default(),
            )
        });

        // Drain `textures_delta.set` on every path to satisfy epaint's Drop invariant (`egui 0.37`).
        for (id, deltas) in full_output.textures_delta.set.drain() {
            for delta in &deltas {
                egui_renderer.update_texture(ctx.device, ctx.queue, id, delta);
            }
        }

        let paint_jobs = active_ctx.tessellate(full_output.shapes, ppp);
        let screen_desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [ctx.output_size.x.max(1), ctx.output_size.y.max(1)],
            pixels_per_point: ppp,
        };
        let user_cmd_bufs = egui_renderer.update_buffers(
            ctx.device,
            ctx.queue,
            ctx.encoder,
            &paint_jobs,
            &screen_desc,
        );
        if !user_cmd_bufs.is_empty() {
            ctx.queue.submit(user_cmd_bufs);
        }

        let draw_calls = if paint_jobs.is_empty() {
            0
        } else {
            let pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("engine_debug_overlay_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: ctx.output_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut static_pass = pass.forget_lifetime();
            egui_renderer.render(&mut static_pass, &paint_jobs, &screen_desc);
            1
        };

        for id in full_output.textures_delta.free.drain() {
            egui_renderer.free_texture(&id);
        }

        draw_calls
    }
}

/// Converts physical key/mouse synthetic events into `egui::Event`s for headless overlay rendering.
pub fn translate_synthetic_to_egui_events(
    cursor_phys: Vec2,
    ppp: f32,
    input: &engine_platform::PlatformHookInput,
) -> Vec<EguiEvent> {
    let scale = ppp.max(0.5);
    let pos = Pos2::new(cursor_phys.x / scale, cursor_phys.y / scale);
    match input {
        engine_platform::PlatformHookInput::CursorMoved { position } => {
            vec![EguiEvent::PointerMoved(Pos2::new(
                position.x / scale,
                position.y / scale,
            ))]
        }
        engine_platform::PlatformHookInput::MouseButton { button, pressed } => {
            let eb = match button {
                winit::event::MouseButton::Left => Some(PointerButton::Primary),
                winit::event::MouseButton::Right => Some(PointerButton::Secondary),
                winit::event::MouseButton::Middle => Some(PointerButton::Middle),
                _ => None,
            };
            eb.into_iter()
                .map(|b| EguiEvent::PointerButton {
                    pos,
                    button: b,
                    pressed: *pressed,
                    modifiers: Modifiers::NONE,
                })
                .collect()
        }
        engine_platform::PlatformHookInput::Key {
            key,
            pressed,
            repeat,
            text,
        } => {
            let mut out = Vec::new();
            if let Some(ek) = map_keycode(*key) {
                out.push(EguiEvent::Key {
                    key: ek,
                    physical_key: Some(ek),
                    pressed: *pressed,
                    repeat: *repeat,
                    modifiers: Modifiers::NONE,
                });
            }
            if *pressed
                && let Some(t) = text
                && !t.is_empty()
            {
                out.push(EguiEvent::Text(t.clone()));
            }
            out
        }
        engine_platform::PlatformHookInput::TextCommit(t) => {
            if t.is_empty() {
                Vec::new()
            } else {
                vec![EguiEvent::Text(t.clone())]
            }
        }
        engine_platform::PlatformHookInput::MouseWheel { .. } => Vec::new(),
    }
}

fn map_keycode(code: winit::keyboard::KeyCode) -> Option<Key> {
    use winit::keyboard::KeyCode as K;
    Some(match code {
        K::Backspace => Key::Backspace,
        K::Enter | K::NumpadEnter => Key::Enter,
        K::Escape => Key::Escape,
        K::Tab => Key::Tab,
        K::Space => Key::Space,
        K::ArrowLeft => Key::ArrowLeft,
        K::ArrowRight => Key::ArrowRight,
        K::ArrowUp => Key::ArrowUp,
        K::ArrowDown => Key::ArrowDown,
        K::Delete => Key::Delete,
        K::Home => Key::Home,
        K::End => Key::End,
        _ => return None,
    })
}

fn draw_overlay_hud(
    root_ui: &mut egui::Ui,
    controller: &DebugPinsController,
    paused: bool,
    ppp: f32,
) {
    let ctx = root_ui.ctx().clone();
    if !paused {
        // Subtle recording badge rendered strictly in `DebugOverlay` (never in `frame_clean.png`).
        Area::new(Id::NULL.with("patina_debug_rec_pill"))
            .fade_in(false)
            .order(Order::Foreground)
            .anchor(egui::Align2::RIGHT_TOP, vec2(-12.0, 10.0))
            .show(&ctx, |ui| {
                let pill_frame = Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(16, 20, 29, 210))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(214, 92, 92)))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(8, 4));
                pill_frame.show(ui, |ui| {
                    let resp = ui.add(
                        egui::Button::new(
                            RichText::new("REC | F9 Pin")
                                .size(12.0)
                                .color(Color32::from_rgb(242, 245, 250)),
                        )
                        .frame(false),
                    );
                    if resp.clicked() {
                        controller.request_pause_toggle();
                    }
                });
            });
        return;
    }

    // Full-screen interactive pinning canvas behind the inspector panel.
    let screen_rect = ctx.viewport_rect();
    Area::new(Id::NULL.with("patina_debug_pin_canvas"))
        .fade_in(false)
        .order(Order::Background)
        .fixed_pos(screen_rect.min)
        .show(&ctx, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(screen_rect.size(), Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_stroke(
                rect.shrink(1.5),
                CornerRadius::ZERO,
                Stroke::new(2.0, Color32::from_rgb(255, 86, 86)),
                StrokeKind::Inside,
            );

            if response.drag_started()
                && let Some(pos) = response.interact_pointer_pos()
            {
                controller.begin_pin_drag(Vec2::new(pos.x * ppp, pos.y * ppp));
            }
            if response.dragged()
                && let Some(pos) = response.interact_pointer_pos()
            {
                controller.update_pin_drag(Vec2::new(pos.x * ppp, pos.y * ppp));
            }
            if response.clicked()
                && let Some(pos) = response.interact_pointer_pos()
            {
                controller.set_point_pin(Vec2::new(pos.x * ppp, pos.y * ppp));
            }

            if let Some(pin) = controller.current_resolved_pin() {
                if let Some(hit) = &pin.sprite_hit {
                    let min_pt = Pos2::new(hit.screen_aabb[0] / ppp, hit.screen_aabb[1] / ppp);
                    let max_pt = Pos2::new(hit.screen_aabb[2] / ppp, hit.screen_aabb[3] / ppp);
                    painter.rect_stroke(
                        Rect::from_min_max(min_pt, max_pt),
                        CornerRadius::ZERO,
                        Stroke::new(2.0, Color32::from_rgb(48, 232, 160)),
                        StrokeKind::Outside,
                    );
                }
                match (pin.kind, pin.region_box_physical_px) {
                    (PinKind::RegionBox, Some([lo, hi])) => {
                        let r = Rect::from_min_max(
                            Pos2::new(lo[0] / ppp, lo[1] / ppp),
                            Pos2::new(hi[0] / ppp, hi[1] / ppp),
                        );
                        painter.rect_stroke(
                            r,
                            CornerRadius::ZERO,
                            Stroke::new(2.0, Color32::from_rgb(255, 86, 86)),
                            StrokeKind::Inside,
                        );
                    }
                    _ => {
                        let c = Pos2::new(
                            pin.window_physical_px[0] / ppp,
                            pin.window_physical_px[1] / ppp,
                        );
                        let stroke = Stroke::new(2.0, Color32::from_rgb(255, 86, 86));
                        painter.line_segment(
                            [Pos2::new(c.x - 12.0, c.y), Pos2::new(c.x - 3.0, c.y)],
                            stroke,
                        );
                        painter.line_segment(
                            [Pos2::new(c.x + 3.0, c.y), Pos2::new(c.x + 12.0, c.y)],
                            stroke,
                        );
                        painter.line_segment(
                            [Pos2::new(c.x, c.y - 12.0), Pos2::new(c.x, c.y - 3.0)],
                            stroke,
                        );
                        painter.line_segment(
                            [Pos2::new(c.x, c.y + 3.0), Pos2::new(c.x, c.y + 12.0)],
                            stroke,
                        );
                    }
                }
            }
        });

    // Floating world-comment inspector panel.
    Area::new(Id::NULL.with("patina_debug_pin_panel"))
        .fade_in(false)
        .order(Order::Foreground)
        .anchor(egui::Align2::RIGHT_TOP, vec2(-14.0, 44.0))
        .show(&ctx, |ui| {
            let card = Frame::new()
                .fill(Color32::from_rgba_unmultiplied(14, 18, 26, 250))
                .stroke(Stroke::new(1.5, Color32::from_rgb(228, 114, 92)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12));

            card.show(ui, |ui| {
                ui.set_width(340.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("WORLD PIN — PAUSED (Local Only)")
                            .strong()
                            .color(Color32::from_rgb(255, 196, 136)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Resume (F9)").clicked() {
                            controller.request_pause_toggle();
                        }
                    });
                });
                ui.add_space(4.0);

                if let Some(pin) = controller.current_resolved_pin() {
                    let coord_summary = match (pin.pin_space, pin.plane_xy) {
                        (PinSpace::World2d, Some([px, py])) => format!(
                            "World2d plane=({px:.1}, {py:.1}) | H={:.1} ({:?})",
                            pin.h_assumption, pin.h_assumption_source
                        ),
                        _ => format!(
                            "Ui px=({:.0}, {:.0})",
                            pin.window_physical_px[0], pin.window_physical_px[1]
                        ),
                    };
                    ui.label(
                        RichText::new(coord_summary)
                            .monospace()
                            .size(12.0)
                            .color(Color32::from_rgb(184, 224, 255)),
                    );
                    if let Some(foot) = pin.foot_contact_xy {
                        ui.label(
                            RichText::new(format!("Foot contact=({:.1}, {:.1})", foot[0], foot[1]))
                                .monospace()
                                .size(11.5)
                                .color(Color32::from_rgb(255, 218, 128)),
                        );
                    }
                    if let Some(desc) = &pin.describer {
                        ui.label(
                            RichText::new(format!("Target: {}", desc.label))
                                .size(12.0)
                                .color(Color32::from_rgb(132, 240, 188)),
                        );
                    }
                } else {
                    ui.label(
                        RichText::new("Click or drag anywhere on the scene to place a pin.")
                            .size(12.0)
                            .color(Color32::from_gray(190)),
                    );
                }

                ui.add_space(6.0);
                let mut selected_cat = controller.category();
                ui.horizontal_wrapped(|ui| {
                    for cat in PinCategory::ALL {
                        if ui
                            .selectable_label(selected_cat == cat, cat.label())
                            .clicked()
                        {
                            selected_cat = cat;
                            controller.set_category(cat);
                        }
                    }
                });

                ui.add_space(6.0);
                let mut note = controller.note();
                let note_resp = ui.add(
                    TextEdit::multiline(&mut note)
                        .id(Id::NULL.with("patina_debug_note_input"))
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text("Describe the bug at this pin..."),
                );
                if note_resp.changed() {
                    controller.set_note(note);
                }
                controller.set_note_focused(note_resp.has_focus());

                let ctrl_enter = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let save_clicked = ui.button("Save & Copy ID (Ctrl+Enter)").clicked();
                    if save_clicked || ctrl_enter {
                        controller.request_save();
                    }
                    if ui.button("Export Bundle (.zip)").clicked() {
                        controller.request_export_latest_zip();
                    }
                });

                if let Some(status) = controller.last_status_message() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(status)
                            .size(11.5)
                            .color(Color32::from_rgb(176, 232, 188)),
                    );
                }

                let history = controller.saved_history_summary();
                if !history.is_empty() {
                    ui.separator();
                    ui.label(
                        RichText::new("Session Pins (Local PC; export .zip for remote agents)")
                            .size(11.0)
                            .color(Color32::from_gray(175)),
                    );
                    for (id, cat, snippet) in history.into_iter().rev().take(4) {
                        ui.horizontal(|ui| {
                            if ui.small_button("Copy").clicked() {
                                controller.copy_id_to_clipboard(&id);
                            }
                            if ui.small_button(".zip").clicked() {
                                controller.request_export_zip_for_id(&id);
                            }
                            ui.label(
                                RichText::new(format!("{id} [{}] {snippet}", cat.label()))
                                    .size(11.0)
                                    .monospace(),
                            );
                        });
                    }
                }
            });
        });
}
