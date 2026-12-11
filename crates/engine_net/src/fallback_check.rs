//! Loopback check of a player whose UDP is dropped: the client tries QUIC, falls back to the
//! WebSocket path, joins a dedicated host through the session handshake, and plays.
//!
//! Studio's **Run fallback check** and MCP `net_preset` `op: "fallback_check"` both call
//! [`run_fallback_session_check`].
#![forbid(unsafe_code)]

use crate::WsConfig;
use crate::dedicated::DedicatedServerHost;
use crate::fallback_client::{DEFAULT_PRIMARY_CONNECT_DEADLINE_MS, FallbackClient};
use crate::multi_transport::MultiTransportAdapter;
use crate::presets::Net;
use crate::quic_adapter::{
    QuicClientAdapter, QuicClientConfig, QuicServerAdapter, QuicServerConfig,
    loopback_test_credentials,
};
use crate::replication::{MoveInput2d, SnapshotDelta};
use crate::session_client::{SessionClient, SessionEvent};
use crate::traits::{MAX_DATAGRAM_BYTES, NetError, PeerId, TransportAdapter, TransportSecurity};
use crate::ws_adapter::{WsFallbackAdapter, WsServerAdapter, WsServerConfig};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// How long the whole check may take. About 3 s of it is the fallback deadline.
const CHECK_DEADLINE: Duration = Duration::from_secs(20);
/// Ticks of input sent after the player is welcomed.
const INPUT_TICKS: u64 = 30;

/// Result of [`run_fallback_session_check`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackSessionCheckReport {
    /// The client ended up on the WebSocket fallback.
    pub used_fallback: bool,
    /// Why the client left QUIC.
    pub fallback_reason: String,
    /// Wall-clock milliseconds from starting the client to the server's `Welcome`.
    pub welcomed_after_ms: u64,
    pub player: u64,
    pub controlled_entity: u32,
    /// The fallback path's security as the server judged it for this peer.
    pub peer_security: TransportSecurity,
    pub snapshots_received: u32,
    /// The avatar's x position in the first and last snapshot, in 1/64 px.
    pub first_x_q64: i32,
    pub last_x_q64: i32,
    pub passed: bool,
}

fn check_error(code: &'static str, detail: impl Into<String>) -> NetError {
    NetError::Rejected {
        code,
        detail: detail.into(),
    }
}

/// Run the check on loopback; see the module docs. Takes about 3.5 s, most of it
/// [`FallbackClient`]'s deadline running out against the silent port.
///
/// # Errors
/// `fallback_check_*` codes when a socket cannot bind, the player is never welcomed, or no state
/// arrives before the deadline.
pub fn run_fallback_session_check() -> Result<FallbackSessionCheckReport, NetError> {
    let started = Instant::now();
    let mut preset = Net::coop().dedicated();
    // The fallback here is loopback ws://, as in `patina-net-server --ws-fallback-bind`.
    preset.allow_unencrypted_transport = true;
    preset.unencrypted_reason = "loopback ws:// fallback for the fallback check".into();

    let (cert_der, key_der, _) = loopback_test_credentials();
    let quic = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: 4,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })?;
    let ws = WsServerAdapter::bind(WsServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        max_peers: 4,
        allow_non_loopback: false,
        behind_tls_proxy: false,
        ..WsServerConfig::default()
    })
    .map_err(|e| check_error("fallback_check_bind", e.to_string()))?;
    let ws_url = format!("ws://{}/", ws.local_addr());
    let mut server = MultiTransportAdapter::new(quic, Some(ws));
    let mut host = DedicatedServerHost::new("patina-fallback-check", preset);

    // The player's network drops UDP: its QUIC packets go to a port that never answers.
    let silent = std::net::UdpSocket::bind("127.0.0.1:0")
        .map_err(|e| check_error("fallback_check_bind", e.to_string()))?;
    let silent_addr = silent
        .local_addr()
        .map_err(|e| check_error("fallback_check_bind", e.to_string()))?;
    let pin = loopback_test_credentials().2;
    // Non-blocking, so the fallback deadline applies as it does in browsers.
    let primary = QuicClientAdapter::connect_nonblocking(QuicClientConfig {
        server_addr: silent_addr.to_string(),
        server_name: "localhost".into(),
        pinned_cert_sha256: pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    });
    let mut client = FallbackClient::new(
        primary,
        move || {
            WsFallbackAdapter::connect(
                PeerId(1),
                WsConfig {
                    url: ws_url,
                    auto_reconnect: false,
                    ..WsConfig::default()
                },
            )
        },
        DEFAULT_PRIMARY_CONNECT_DEADLINE_MS,
    );
    let mut session =
        SessionClient::new(host.session_target(), b"fallback-check".to_vec(), [7; 16]);

    let mut events = Vec::new();
    let mut welcome = None;
    let mut welcomed_after_ms = 0;
    let mut tick = 0u64;
    let mut inputs_sent = 0u64;
    let mut xs = Vec::new();
    let clock = |at: Instant| u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
    while xs.len() < 2 || inputs_sent < INPUT_TICKS {
        if started.elapsed() > CHECK_DEADLINE {
            return Err(check_error(
                "fallback_check_timeout",
                format!(
                    "welcomed: {}, inputs sent: {inputs_sent}, snapshots: {}; fallback: {:?}",
                    welcome.is_some(),
                    xs.len(),
                    client.fallback_reason()
                ),
            ));
        }
        let now = clock(started);
        if welcome.is_some() {
            tick += 1;
            let input = MoveInput2d {
                tick,
                axis_x: 127,
                axis_y: 0,
                actions: 0,
            };
            if session
                .send_input(&mut client, tick, input.encode()?)
                .is_ok()
            {
                inputs_sent += 1;
            }
            host.step(&mut server, now);
        } else {
            host.accept_pending_connections(&mut server, now);
        }
        session.poll(&mut client, now, &mut events);
        for event in events.drain(..) {
            match event {
                SessionEvent::Welcomed {
                    player,
                    controlled_entity,
                    ..
                } => {
                    welcome = Some((player, controlled_entity));
                    welcomed_after_ms = now;
                }
                SessionEvent::Rejected { code, detail } => {
                    return Err(check_error(
                        "fallback_check_rejected",
                        format!("{code:?}: {detail}"),
                    ));
                }
                SessionEvent::Disconnected { reason } => {
                    return Err(check_error("fallback_check_disconnected", reason));
                }
                SessionEvent::State { payload, .. } => {
                    let entity = welcome.and_then(|(_, e)| e);
                    if let Ok(delta) = SnapshotDelta::decode(&payload)
                        && let Some(state) = delta.upserts.iter().find(|s| Some(s.id) == entity)
                    {
                        xs.push(state.pos_x_q64);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(16));
    }

    let (player, entity) =
        welcome.ok_or_else(|| check_error("fallback_check_timeout", "never welcomed"))?;
    let peer_security = host_peer_security(&server, &host);
    let first_x_q64 = xs.first().copied().unwrap_or(0);
    let last_x_q64 = xs.last().copied().unwrap_or(0);
    let report = FallbackSessionCheckReport {
        used_fallback: client.using_fallback(),
        fallback_reason: client.fallback_reason().unwrap_or_default().to_owned(),
        welcomed_after_ms,
        player: player.0,
        controlled_entity: entity.map_or(0, |e| e.0),
        peer_security,
        snapshots_received: u32::try_from(xs.len()).unwrap_or(u32::MAX),
        first_x_q64,
        last_x_q64,
        passed: client.using_fallback() && entity.is_some() && last_x_q64 > first_x_q64,
    };
    Ok(report)
}

/// The security the host's transport reports for the one connected peer.
fn host_peer_security(
    server: &MultiTransportAdapter<QuicServerAdapter, WsServerAdapter>,
    host: &DedicatedServerHost,
) -> TransportSecurity {
    match host.peer_ids().first() {
        Some(peer) => server.peer_security(*peer),
        None => server.security(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_whose_udp_is_dropped_joins_over_the_websocket_fallback_and_moves() {
        let report = run_fallback_session_check().unwrap();
        assert!(report.passed, "{report:?}");
        assert!(report.used_fallback);
        // The deadline, not the 5 s QUIC handshake timeout, moved the player on.
        assert_eq!(
            report.fallback_reason, "primary transport did not connect within 3000 ms",
            "{report:?}"
        );
        assert!(report.welcomed_after_ms < 4_500, "{report:?}");
        assert!(
            matches!(report.peer_security, TransportSecurity::Unencrypted { .. }),
            "{report:?}"
        );
        assert!(report.last_x_q64 > report.first_x_q64);
    }
}
