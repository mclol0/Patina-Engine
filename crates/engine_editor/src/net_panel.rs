//! Studio Networking Preset Cards, live honesty/security warnings, and adverse-network
//! conformance runner bound directly to `scene.properties.network_session` via shared undoable
//! commands (parity with MCP `net_preset` and `Net::*()` Rust builders).
use crate::StudioState;
use egui::{Color32, RichText, Ui};
use engine_net::{
    ConformanceReport, DedicatedServerReport, DeploymentPreflightReport,
    FallbackSessionCheckReport, HardeningReport, ModesReport, Net, NetPresetConfig, NetProfile,
    PRESET_CARDS, PlayX2Report, QuicBenchReport, ReplayEvidenceReport, ReplicationReport,
    SchemaManifest, WarningSeverity, WebTransportCheckReport, check_deployment_preflight,
    run_conformance_profile, run_dedicated_server_smoke, run_fallback_session_check,
    run_hardening_check, run_modes_check, run_play_x2_session, run_quic_loopback_check,
    run_replay_evidence_check, run_replication_check, run_webtransport_loopback_check,
};
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct Panel {
    profile: Option<NetProfile>,
    last_report: Option<Result<ConformanceReport, String>>,
    last_replication: Option<Result<ReplicationReport, String>>,
    last_modes: Option<ModesReport>,
    last_quic: Option<Result<QuicBenchReport, String>>,
    last_webtransport: Option<Result<WebTransportCheckReport, String>>,
    last_fallback: Option<Result<FallbackSessionCheckReport, String>>,
    last_hardening: Option<HardeningReport>,
    last_preflight: Option<DeploymentPreflightReport>,
    last_replay: Option<ReplayEvidenceReport>,
    last_play_x2: Option<Result<PlayX2Report, String>>,
    last_schema: Option<SchemaManifest>,
    last_dedicated: Option<Result<DedicatedServerReport, String>>,
}

impl Panel {
    pub(crate) fn draw(&mut self, ui: &mut Ui, studio: &mut StudioState, current: &Value) {
        let active_cfg: Option<NetPresetConfig> = if current.is_null() {
            None
        } else {
            serde_json::from_value(current.clone()).ok()
        };

        ui.collapsing("Networking presets & conformance", |ui| {
            ui.label("Pick a game-type preset (applied through shared undoable scene history):");
            ui.horizontal_wrapped(|ui| {
                for card in PRESET_CARDS {
                    let selected = active_cfg
                        .as_ref()
                        .is_some_and(|cfg| cfg.mode == card.mode);
                    let resp = ui
                        .selectable_label(selected, card.title)
                        .on_hover_text(format!("{}\n\nNote: {}", card.summary, card.honesty_note));
                    if resp.clicked()
                        && let Some(cfg) = Net::from_slug(card.id)
                    {
                        studio.last_error_banner = studio
                            .set_scene_property(engine_scene::net::FIELD, Some(json!(cfg)))
                            .err()
                            .map(|e| e.to_string());
                    }
                }
            });

            if let Some(cfg) = &active_cfg {
                ui.separator();
                ui.label(format!(
                    "Mode: {:?} · Transport: {:?} · Hosting: {:?} · Players: {} · Tick: {} Hz · Snap: {} Hz",
                    cfg.mode,
                    cfg.transport,
                    cfg.hosting,
                    cfg.max_players,
                    cfg.sim_tick_hz,
                    cfg.snapshot_hz
                ));
                let warnings = cfg.warnings();
                if warnings.is_empty() {
                    ui.label(
                        RichText::new("No standing configuration warnings.")
                            .color(Color32::from_rgb(108, 224, 152)),
                    );
                } else {
                    for w in warnings {
                        let col = match w.severity {
                            WarningSeverity::Error => Color32::from_rgb(248, 113, 113),
                            WarningSeverity::Warning => Color32::from_rgb(251, 191, 36),
                            WarningSeverity::Info => Color32::from_rgb(147, 197, 253),
                        };
                        ui.label(
                            RichText::new(format!("[{}] {}", w.code, w.message)).color(col),
                        );
                        ui.small(format!("Fix: {}", w.fix_hint));
                    }
                }
            }

            ui.separator();
            let mut chosen = self.profile.unwrap_or(NetProfile::WifiJitter);
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_label("Adverse profile")
                    .selected_text(format!("{chosen:?}"))
                    .show_ui(ui, |ui| {
                        for p in [
                            NetProfile::InProcess,
                            NetProfile::Lan,
                            NetProfile::GoodBroadband,
                            NetProfile::WifiJitter,
                            NetProfile::BadMobile,
                            NetProfile::Satellite,
                            NetProfile::DegradedWebSocket,
                        ] {
                            ui.selectable_value(&mut chosen, p, format!("{p:?}"));
                        }
                    });
                self.profile = Some(chosen);
                if ui.button("Run conformance check").clicked() {
                    self.last_report = Some(
                        run_conformance_profile(chosen, 0xC0DE_2026).map_err(|e| e.to_string()),
                    );
                }
                if ui.button("Run replication check").clicked() {
                    self.last_replication = Some(run_replication_check().map_err(|e| e.to_string()));
                }
                if ui.button("Run mode & shard check").clicked() {
                    self.last_modes = Some(run_modes_check());
                }
                if ui.button("Run QUIC TLS 1.3 check").clicked() {
                    self.last_quic = Some(run_quic_loopback_check().map_err(|e| e.to_string()));
                }
                if ui.button("Run WebTransport check").clicked() {
                    self.last_webtransport =
                        Some(run_webtransport_loopback_check().map_err(|e| e.to_string()));
                }
                if ui.button("Run fallback check").clicked() {
                    self.last_fallback =
                        Some(run_fallback_session_check().map_err(|e| e.to_string()));
                }
                if ui.button("Run fuzz & bot soak").clicked() {
                    self.last_hardening = Some(run_hardening_check(0xCAFE_2026));
                }
                if ui.button("Deployment preflight").clicked() {
                    let cfg = active_cfg.clone().unwrap_or_else(Net::coop);
                    self.last_preflight = Some(check_deployment_preflight(&cfg, None, None));
                }
                if ui.button("Run replay & bisect check").clicked() {
                    self.last_replay = Some(run_replay_evidence_check());
                }
                if ui.button("Run Play x2 QUIC smoke check").clicked() {
                    let cfg = active_cfg.clone().unwrap_or_else(Net::coop);
                    self.last_play_x2 = Some(
                        run_play_x2_session(&cfg, &studio.doc.name).map_err(|e| e.to_string()),
                    );
                }
                if ui.button("Schema manifest").clicked() {
                    self.last_schema =
                        Some(SchemaManifest::default_2d_for_game(&studio.doc.name, 0));
                }
                if ui.button("Dedicated server metrics").clicked() {
                    let cfg = active_cfg.clone().unwrap_or_else(Net::coop).dedicated();
                    self.last_dedicated =
                        Some(run_dedicated_server_smoke(&cfg).map_err(|e| e.to_string()));
                }
            });

            if let Some(Err(e)) = &self.last_report {
                ui.label(
                    RichText::new(format!("Conformance check error: {e}"))
                        .color(Color32::from_rgb(248, 113, 113)),
                );
            }
            if let Some(Ok(r)) = &self.last_report {
                let col = if r.passed {
                    Color32::from_rgb(108, 224, 152)
                } else {
                    Color32::from_rgb(248, 113, 113)
                };
                ui.label(
                    RichText::new(format!(
                        "{:?}: {} · {} B/input · {} ns/pkt · rx {}/{} · RTT {:?} ms",
                        r.profile,
                        if r.passed { "PASS" } else { "FAIL" },
                        r.bytes_per_input_packet,
                        r.codec_ns_per_packet,
                        r.inputs_received,
                        r.inputs_sent,
                        r.median_rtt_ms
                    ))
                    .color(col),
                );
            }
            if let Some(Err(e)) = &self.last_replication {
                ui.label(
                    RichText::new(format!("Replication check error: {e}"))
                        .color(Color32::from_rgb(248, 113, 113)),
                );
            }
            if let Some(Ok(rep)) = &self.last_replication {
                let col = if rep.passed {
                    Color32::from_rgb(108, 224, 152)
                } else {
                    Color32::from_rgb(248, 113, 113)
                };
                ui.label(
                    RichText::new(format!(
                        "Replication: {} · full {} B -> delta {} B · {} ns/client · interest hidden off-wire: {} · anomalies: {}",
                        if rep.passed { "PASS" } else { "FAIL" },
                        rep.full_snapshot_bytes,
                        rep.delta_snapshot_bytes,
                        rep.snapshot_ns_per_client,
                        rep.interest_hidden_absent_from_wire,
                        rep.hostile_anomalies_recorded
                    ))
                    .color(col),
                );
            }
            if let Some(modes) = &self.last_modes {
                let col = if modes.passed {
                    Color32::from_rgb(108, 224, 152)
                } else {
                    Color32::from_rgb(248, 113, 113)
                };
                ui.label(
                    RichText::new(format!(
                        "Modes & Shards: {} · rollback {}f ({} ns) · lockstep {} turns · rewind clamp: {} · shard handoff/replay/shed: {}/{}/{}",
                        if modes.passed { "PASS" } else { "FAIL" },
                        modes.rollback_resim_frames,
                        modes.rollback_resim_ns,
                        modes.lockstep_turns_committed,
                        modes.rewind_abuse_clamped,
                        modes.shard_handoff_ok,
                        modes.shard_replay_rejected,
                        modes.shard_overload_shed
                    ))
                    .color(col),
                );
            }
            if let Some(quic) = &self.last_quic {
                match quic {
                    Ok(q) => {
                        let col = if q.passed {
                            Color32::from_rgb(108, 224, 152)
                        } else {
                            Color32::from_rgb(248, 113, 113)
                        };
                        ui.label(
                            RichText::new(format!(
                                "QUIC {}: {} · ALPN {} · hs {} ms · dg {}/{} ({} ns/pkt) · rel {} · wrong pin rejected: {}",
                                q.tls_version,
                                if q.passed { "PASS" } else { "FAIL" },
                                q.alpn,
                                q.handshake_ms,
                                q.datagrams_received,
                                q.datagrams_sent,
                                q.encrypted_datagram_ns_per_packet,
                                q.reliable_messages_received,
                                q.wrong_pin_rejected
                            ))
                            .color(col),
                        );
                    }
                    Err(e) => {
                        ui.label(
                            RichText::new(format!("QUIC check error: {e}"))
                                .color(Color32::from_rgb(248, 113, 113)),
                        );
                    }
                }
            }
            if let Some(fb) = &self.last_fallback {
                match fb {
                    Ok(f) => {
                        let col = if f.passed {
                            Color32::from_rgb(108, 224, 152)
                        } else {
                            Color32::from_rgb(248, 113, 113)
                        };
                        ui.label(
                            RichText::new(format!(
                                "UDP-dropped fallback: {} · fallback used {} ({}) · welcomed in {} ms as player {} controlling entity {} · {} snapshots · avatar x {} -> {} (1/64 px)",
                                if f.passed { "PASS" } else { "FAIL" },
                                f.used_fallback,
                                f.fallback_reason,
                                f.welcomed_after_ms,
                                f.player,
                                f.controlled_entity,
                                f.snapshots_received,
                                f.first_x_q64,
                                f.last_x_q64
                            ))
                            .color(col),
                        );
                    }
                    Err(e) => {
                        ui.label(
                            RichText::new(format!("Fallback check error: {e}"))
                                .color(Color32::from_rgb(248, 113, 113)),
                        );
                    }
                }
            }
            if let Some(wt) = &self.last_webtransport {
                match wt {
                    Ok(w) => {
                        let col = if w.passed {
                            Color32::from_rgb(108, 224, 152)
                        } else {
                            Color32::from_rgb(248, 113, 113)
                        };
                        ui.label(
                            RichText::new(format!(
                                "WebTransport: {} · ALPN {} · CONNECT {} in {} ms · datagram {} · stream {} · close reason {} · unknown path {} · other origin {} · WebSocket fallback other origin {} / allowed origin {} · native client on same port {}",
                                if w.passed { "PASS" } else { "FAIL" },
                                w.alpn,
                                w.connect_status,
                                w.session_open_ms,
                                w.datagram_round_trip,
                                w.reliable_round_trip,
                                w.server_close_reason.as_deref().unwrap_or("none"),
                                w.unknown_path_status,
                                w.refused_origin_status,
                                w.ws_refused_origin_status,
                                w.ws_allowed_origin_status,
                                w.native_client_on_same_port
                            ))
                            .color(col),
                        );
                    }
                    Err(e) => {
                        ui.label(
                            RichText::new(format!("WebTransport check error: {e}"))
                                .color(Color32::from_rgb(248, 113, 113)),
                        );
                    }
                }
            }
            if let Some(h) = &self.last_hardening {
                let col = if h.passed {
                    Color32::from_rgb(108, 224, 152)
                } else {
                    Color32::from_rgb(248, 113, 113)
                };
                ui.label(
                    RichText::new(format!(
                        "Hardening: {} · fuzz {}/{} ({} ns/case) · soak {} bots p95/p99 {}/{} us · {} B/bot/tick · honest {}/{} · rate-limited {}",
                        if h.passed { "PASS" } else { "FAIL" },
                        h.fuzz.rejected_cleanly,
                        h.fuzz.total_hostile_cases,
                        h.fuzz.ns_per_case,
                        h.bot_soak.bot_count,
                        h.bot_soak.server_tick_p95_us,
                        h.bot_soak.server_tick_p99_us,
                        h.bot_soak.avg_bytes_per_bot_per_tick,
                        h.bot_soak.honest_bots_converged,
                        h.bot_soak.bot_count.saturating_sub(1),
                        h.bot_soak.rate_limited_packets
                    ))
                    .color(col),
                );
            }
            if let Some(pf) = &self.last_preflight {
                let col = if pf.ready_for_public_deploy {
                    Color32::from_rgb(108, 224, 152)
                } else {
                    Color32::from_rgb(248, 113, 113)
                };
                ui.label(
                    RichText::new(format!(
                        "Deployment Preflight: {} · {} checks ({} blockers)",
                        if pf.ready_for_public_deploy {
                            "READY"
                        } else {
                            "BLOCKED"
                        },
                        pf.checks.len(),
                        pf.checks
                            .iter()
                            .filter(|c| c.severity == WarningSeverity::Error)
                            .count()
                    ))
                    .color(col),
                );
            }
            if let Some(sm) = &self.last_schema {
                ui.label(
                    RichText::new(format!(
                        "Schema Manifest: {} · hash 0x{:016x} · {} components",
                        sm.game_id,
                        sm.schema_hash,
                        sm.components.len()
                    ))
                    .color(Color32::from_rgb(147, 197, 253)),
                );
            }
            if let Some(rp) = &self.last_replay {
                let col = if rp.passed {
                    Color32::from_rgb(108, 224, 152)
                } else {
                    Color32::from_rgb(248, 113, 113)
                };
                ui.label(
                    RichText::new(format!(
                        "Replay Evidence: {} · {} ticks verified · tampered bisected to tick {:?} · bundle {} B · digest {}",
                        if rp.passed { "PASS" } else { "FAIL" },
                        rp.recorded_ticks,
                        rp.tampered_first_divergent_tick,
                        rp.bundle_json_bytes,
                        &rp.bundle_digest[..rp.bundle_digest.len().min(16)]
                    ))
                    .color(col),
                );
            }
            if let Some(px2) = &self.last_play_x2 {
                match px2 {
                    Ok(r) => {
                        let col = if r.passed {
                            Color32::from_rgb(108, 224, 152)
                        } else {
                            Color32::from_rgb(248, 113, 113)
                        };
                        ui.label(
                            RichText::new(format!(
                                "Play x2: {} · {} · pin {} · C1/C2 x={}/{} q64 · secret isolated: {} · inspected {} B (mismatch refused: {})",
                                if r.passed { "PASS" } else { "FAIL" },
                                r.transport_used,
                                r.short_fingerprint,
                                r.client1_pos_x_q64,
                                r.client2_observed_hero1_x_q64,
                                r.client1_saw_owner_secret && r.client2_owner_secret_absent,
                                r.inspected_packet.wire_bytes,
                                r.mismatched_manifest_refused
                            ))
                            .color(col),
                        );
                    }
                    Err(e) => {
                        ui.label(
                            RichText::new(format!("Play x2 error: {e}"))
                                .color(Color32::from_rgb(248, 113, 113)),
                        );
                    }
                }
            }
            if let Some(ded) = &self.last_dedicated {
                match ded {
                    Ok(d) => {
                        let col = if d.passed {
                            Color32::from_rgb(108, 224, 152)
                        } else {
                            Color32::from_rgb(248, 113, 113)
                        };
                        ui.label(
                            RichText::new(format!(
                                "Dedicated Metrics: {} · {} · peers {}/{} · p50/p95/p99 {}/{}/{} us · replay ok: {} · Prometheus {} B",
                                if d.passed { "PASS" } else { "FAIL" },
                                d.metrics.transport_protocol,
                                d.metrics.active_peers,
                                d.metrics.max_peers,
                                d.metrics.tick_p50_us,
                                d.metrics.tick_p95_us,
                                d.metrics.tick_p99_us,
                                d.replay_verified,
                                d.prometheus_text.len()
                            ))
                            .color(col),
                        );
                    }
                    Err(e) => {
                        ui.label(
                            RichText::new(format!("Dedicated metrics error: {e}"))
                                .color(Color32::from_rgb(248, 113, 113)),
                        );
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_net_panel_switches_presets_reports_warnings_and_undoes() {
        let mut studio = StudioState::new_with_sample();
        let fps_listen = Net::fps().players(16).listen();
        studio
            .set_scene_property(engine_scene::net::FIELD, Some(json!(fps_listen)))
            .unwrap();
        let stored: NetPresetConfig =
            serde_json::from_value(studio.doc.properties[engine_scene::net::FIELD].clone())
                .unwrap();
        assert!(
            stored
                .warnings()
                .iter()
                .any(|w| w.code == "fps_listen_host_untrusted")
        );

        // Render headless UI cleanly including preflight, schema manifest and the same
        // WebTransport check MCP runs.
        let webtransport = run_webtransport_loopback_check().unwrap();
        assert!(webtransport.passed, "{webtransport:?}");
        let fallback = run_fallback_session_check().unwrap();
        assert!(fallback.passed, "{fallback:?}");
        let mut panel = Panel {
            last_preflight: Some(check_deployment_preflight(&stored, None, None)),
            last_schema: Some(SchemaManifest::default_2d_for_game(&studio.doc.name, 0)),
            last_webtransport: Some(Ok(webtransport)),
            last_fallback: Some(Ok(fallback)),
            ..Panel::default()
        };
        let current = studio.doc.properties[engine_scene::net::FIELD].clone();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            panel.draw(ui, &mut studio, &current);
        });
        output.textures_delta.clear();

        // Undo reverts scene property cleanly.
        studio.undo().unwrap();
        assert!(!studio.doc.properties.contains_key(engine_scene::net::FIELD));
    }
}
