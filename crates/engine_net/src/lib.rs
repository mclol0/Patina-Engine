#![forbid(unsafe_code)]
//! Game-agnostic Patina networking foundation (`engine_net`):
//! - Versioned public traits (`traits`: `TransportAdapter`, `SimulationMode`, `NetCodec`, `Authenticator`)
//! - Bounded zero-panic bitpacking codec (`bitstream`: `BitWriter`, `BitReader`)
//! - Deterministic token-bucket rate limiters & sliding replay windows (`limits`)
//! - Exact-match versioned session handshake & single-use rotated resume tokens (`session`)
//! - Seeded adverse-network simulator (`sim_transport`) & conformance test kit (`conformance`)
//! - One-line game-named presets (`presets`: `Net::single()`, `coop()`, `fps()`, `rollback()`, `rts()`, `turn_based()`, `mmo()`, `custom()`)
//! - Cross-platform binary WebSocket fallback (`WsClient`) and in-process `LoopbackTransport`.

/// Lock a mutex, recovering the data if a panicking holder poisoned it. Queues and peer maps
/// guarded this way stay structurally valid across a panic, so serving them beats propagating it.
pub(crate) fn lock_or_recover<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub mod bitstream;
pub mod conformance;
pub mod dedicated;
#[cfg(all(feature = "quic", not(target_family = "wasm")))]
pub mod dev_cert;
pub mod ecs_bridge;
pub mod hardening;
pub mod limits;
pub mod modes;
pub mod multi_transport;
pub mod play_x2;
pub mod presets;
#[cfg(all(feature = "quic", not(target_family = "wasm")))]
pub mod quic_adapter;
pub mod replay_evidence;
pub mod replication;
pub mod schema_manifest;
pub mod session;
pub mod sim_transport;
pub mod traits;
pub mod webtransport_adapter;
#[cfg(all(feature = "quic", not(target_family = "wasm")))]
pub mod webtransport_server;
pub mod ws_adapter;

pub use bitstream::{BitReader, BitWriter, bits_required};
pub use conformance::{ConformanceReport, run_conformance_profile};
pub use dedicated::{
    DedicatedServerHost, DedicatedServerReport, PeerMetricsRow, ServerMetricsSnapshot,
    run_dedicated_server_smoke,
};
pub use ecs_bridge::{
    NetReplicationPlugin, NetReplicationResource, Replicated, apply_client_replication_to_ecs,
    step_ecs_replication_system, sync_ecs_to_server_replication,
};
pub use hardening::{
    BotSoakReport, DeploymentPreflightReport, FuzzCheckReport, HardeningReport, PreflightCheck,
    check_deployment_preflight, run_bot_soak_check, run_hardening_check, run_parser_fuzz_check,
};
pub use limits::{PeerRateLimiter, PeerRatePolicy, ReplayWindow, TokenBucket};
pub use modes::{
    DEFAULT_MAX_REWIND_MS, DesyncReport, LockstepCommand, LockstepSession, MAX_COMMANDS_PER_TURN,
    MAX_PENDING_HANDOFFS, MAX_REWIND_SNAPSHOTS, MAX_ROLLBACK_FRAMES, MAX_ROLLBACK_HISTORY,
    ModesReport, RewindBuffer, RewindHitResult, RollbackSession, ShardHandoffToken, ShardId,
    ShardLoadState, ShardOwnership, ShardRouter, run_modes_check, state_checksum,
};
pub use multi_transport::{MultiTransportAdapter, TransportSlot};
pub use play_x2::{INVITE_PREFIX, PinnedInviteCode, PlayX2Report, run_play_x2_session};
pub use presets::{
    HostingKind, Net, NetPresetConfig, NetWarning, PRESET_CARDS, PresetCard, SimModeKind,
    TransportKind, WarningSeverity,
};
#[cfg(all(feature = "quic", not(target_family = "wasm")))]
pub use quic_adapter::{
    PATINA_QUIC_ALPN, QuicBenchReport, QuicClientAdapter, QuicClientConfig, QuicServerAdapter,
    QuicServerConfig, loopback_test_credentials, run_quic_loopback_check,
};
pub use replay_evidence::{
    IntegrityHook, IntegritySessionEvent, IntegrityVerdict, MAX_INTEGRITY_PAYLOAD_BYTES,
    MAX_REPLAY_TICKS, NetReplayFrame, NetReplayJournal, NoOpIntegrityHook,
    REPLAY_JOURNAL_FORMAT_VERSION, ReplayBisectResult, ReplayEvidenceReport, ReplayJoin,
    ReplayJournalHeader, ReplayLeave, ReplayPeerBinding, ReplayReviewIntegrityHook,
    TickNetTelemetry, run_replay_evidence_check, verify_and_bisect_replay,
};
pub use replication::{
    AnomalyEvent, InterestScope, InterpolatedPose2d, MAX_BASELINE_HISTORY,
    MAX_ENTITIES_PER_SNAPSHOT, MAX_INTERP_BUFFER, MAX_PENDING_INPUTS, MoveInput2d, ReplicatedId,
    ReplicatedState2d, ReplicationClient, ReplicationReport, ReplicationServer, SnapshotDelta,
    SnapshotInterpolator2d, integrate_step_q64, run_replication_check,
};
pub use schema_manifest::{
    DecodedEntityRow, DecodedPacketRow, SCHEMA_MANIFEST_VERSION, SchemaComponentSpec,
    SchemaFieldSpec, SchemaManifest, inspect_input_packet, inspect_snapshot_packet,
};
pub use session::{
    ClientInboundOutcome, ClientSession, ClockSync, RejectCode, ServerInboundOutcome, ServerPolicy,
    ServerSessionManager, SessionMessage, SessionState,
};
pub use sim_transport::{LinkCondition, NetProfile, SimulatedEndpoint, SimulatedLink};
pub use traits::{
    AllowAllLocalAuth, AuthRefusal, Authenticator, AuthorityModel, CodecLimits, ConnectionFacts,
    Lane, MAX_AUTH_TICKET_BYTES, MAX_DATAGRAM_BYTES, MAX_RELIABLE_MESSAGE_BYTES, NET_API_VERSION,
    NetCodec, NetError, PeerId, PlayerId, SimulationMode, TransportAdapter, TransportEvent,
    TransportSecurity, TransportStats,
};
pub use webtransport_adapter::{CertSha256Pin, WebTransportAdapter, WebTransportConfig};
pub use ws_adapter::WsFallbackAdapter;
#[cfg(not(target_family = "wasm"))]
pub use ws_adapter::{WsServerAdapter, WsServerConfig};

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use engine_core::{App, Plugin, Stage};
use thiserror::Error;

/// Configuration for `WsClient` connection and reconnection behaviour.
#[derive(Debug, Clone)]
pub struct WsConfig {
    /// Target WebSocket URL (`ws://...` or `wss://...`).
    pub url: String,
    /// Maximum outbound messages buffered before `WsError::SendQueueFull` back-pressure triggers.
    pub max_send_queue: usize,
    /// Automatically reconnect when the socket drops unexpectedly.
    pub auto_reconnect: bool,
    /// Initial reconnect backoff in milliseconds (doubles up to `max_backoff_ms`).
    pub initial_backoff_ms: u64,
    /// Maximum reconnect backoff ceiling in milliseconds.
    pub max_backoff_ms: u64,
}

impl Default for WsConfig {
    fn default() -> Self {
        Self {
            url: "ws://127.0.0.1:4000/ws".to_owned(),
            max_send_queue: 256,
            auto_reconnect: true,
            initial_backoff_ms: 250,
            max_backoff_ms: 8_000,
        }
    }
}

/// Errors returned by `WsClient` operations.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WsError {
    /// Outbound send queue reached `max_send_queue` capacity (caller should apply back-pressure).
    #[error("WebSocket outbound send queue full ({capacity} messages)")]
    SendQueueFull {
        /// Configured queue limit.
        capacity: usize,
    },
    /// Client has not been connected yet or was explicitly closed.
    #[error("WebSocket client is disconnected")]
    Disconnected,
}

/// Transport lifecycle and payload events emitted into `Events<NetEvent>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetEvent {
    /// WebSocket handshake succeeded.
    Connected {
        /// Connected endpoint URL.
        url: String,
    },
    /// Binary message received from peer.
    Binary(Vec<u8>),
    /// Connection closed cleanly or dropped.
    Disconnected {
        /// Reason string if provided.
        reason: String,
    },
    /// Auto-reconnect scheduled with exponential backoff.
    Reconnecting {
        /// 1-based reconnect attempt number.
        attempt: u32,
        /// Scheduled backoff delay in milliseconds.
        delay_ms: u64,
    },
    /// Transport error diagnostic.
    Error(String),
}

/// Computes exponential backoff in milliseconds (`initial * 2^(attempt-1)` clamped to `max`).
#[inline]
pub fn compute_backoff_ms(attempt: u32, initial_ms: u64, max_ms: u64) -> u64 {
    let shift = attempt.saturating_sub(1).min(20);
    initial_ms
        .saturating_mul(1u64 << shift)
        .min(max_ms.max(initial_ms))
}

#[derive(Default)]
struct SharedQueues {
    outbound: VecDeque<Vec<u8>>,
    inbound: VecDeque<NetEvent>,
    connected: bool,
    closing: bool,
}

/// Cross-platform binary WebSocket client stored in `Resources`.
pub struct WsClient {
    config: Option<WsConfig>,
    shared: Arc<Mutex<SharedQueues>>,
}

impl Default for WsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl WsClient {
    /// Creates an idle `WsClient` (call `connect` when ready to dial a server).
    pub fn new() -> Self {
        Self {
            config: None,
            shared: Arc::new(Mutex::new(SharedQueues::default())),
        }
    }

    /// Initiates a non-blocking WebSocket connection using `config`.
    pub fn connect(&mut self, config: WsConfig) {
        self.disconnect();
        let shared = Arc::new(Mutex::new(SharedQueues::default()));
        self.shared = Arc::clone(&shared);
        self.config = Some(config.clone());

        #[cfg(not(target_family = "wasm"))]
        spawn_native_ws_worker(config, shared);

        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        spawn_web_ws(config, shared);

        #[cfg(all(target_family = "wasm", not(target_os = "unknown")))]
        {
            let _ = (config, shared);
        }
    }

    /// Queues a raw binary frame for transmission, returning `Err(WsError::SendQueueFull)` on back-pressure.
    pub fn send_binary(&self, payload: impl Into<Vec<u8>>) -> Result<(), WsError> {
        let Some(cfg) = &self.config else {
            return Err(WsError::Disconnected);
        };
        let mut guard = lock_or_recover(&self.shared);
        if guard.closing {
            return Err(WsError::Disconnected);
        }
        if guard.outbound.len() >= cfg.max_send_queue {
            return Err(WsError::SendQueueFull {
                capacity: cfg.max_send_queue,
            });
        }
        guard.outbound.push_back(payload.into());
        Ok(())
    }

    /// Current number of buffered outbound messages awaiting socket flush.
    pub fn queued_outbound_len(&self) -> usize {
        lock_or_recover(&self.shared).outbound.len()
    }

    /// Returns `true` if the underlying WebSocket handshake is currently open.
    pub fn is_connected(&self) -> bool {
        lock_or_recover(&self.shared).connected
    }

    /// Cleanly closes any active connection and stops auto-reconnect.
    pub fn disconnect(&mut self) {
        let mut guard = lock_or_recover(&self.shared);
        guard.closing = true;
        guard.connected = false;
    }

    /// Drains newly received `NetEvent`s into the caller or `Events<NetEvent>`.
    pub fn drain_events(&self) -> Vec<NetEvent> {
        let mut guard = lock_or_recover(&self.shared);
        guard.inbound.drain(..).collect()
    }
}

#[cfg(not(target_family = "wasm"))]
fn spawn_native_ws_worker(config: WsConfig, shared: Arc<Mutex<SharedQueues>>) {
    use std::net::TcpStream;
    use std::time::Duration;
    use tungstenite::Message;
    use tungstenite::stream::MaybeTlsStream;

    std::thread::spawn(move || {
        let mut attempt: u32 = 0;

        loop {
            if lock_or_recover(&shared).closing {
                return;
            }

            match tungstenite::connect(&config.url) {
                Ok((mut socket, _response)) => {
                    attempt = 0;
                    if let MaybeTlsStream::Plain(tcp) = socket.get_mut() {
                        let _ = tcp.set_nonblocking(true);
                    }
                    {
                        let mut g = lock_or_recover(&shared);
                        g.connected = true;
                        g.inbound.push_back(NetEvent::Connected {
                            url: config.url.clone(),
                        });
                    }

                    let closed_reason = loop {
                        let next_out = {
                            let mut g = lock_or_recover(&shared);
                            if g.closing {
                                let _ = socket.close(None);
                                return;
                            }
                            g.outbound.pop_front()
                        };

                        if let Some(bytes) = next_out
                            && let Err(e) = socket.send(Message::Binary(bytes.into()))
                        {
                            break e.to_string();
                        }

                        match socket.read() {
                            Ok(Message::Binary(b)) => {
                                lock_or_recover(&shared)
                                    .inbound
                                    .push_back(NetEvent::Binary(b.to_vec()));
                            }
                            Ok(Message::Close(frame)) => {
                                break frame
                                    .map(|f| f.reason.to_string())
                                    .unwrap_or_else(|| "peer closed".into());
                            }
                            Ok(_) => {}
                            Err(tungstenite::Error::Io(ref io_err))
                                if io_err.kind() == std::io::ErrorKind::WouldBlock =>
                            {
                                std::thread::sleep(Duration::from_millis(2));
                            }
                            Err(e) => {
                                break e.to_string();
                            }
                        }
                    };

                    let _ = TcpStream::shutdown;
                    {
                        let mut g = lock_or_recover(&shared);
                        g.connected = false;
                        g.inbound.push_back(NetEvent::Disconnected {
                            reason: closed_reason,
                        });
                    }
                }
                Err(e) => {
                    let mut g = lock_or_recover(&shared);
                    g.connected = false;
                    g.inbound.push_back(NetEvent::Error(e.to_string()));
                }
            }

            if !config.auto_reconnect || lock_or_recover(&shared).closing {
                return;
            }
            attempt = attempt.saturating_add(1);
            let delay_ms =
                compute_backoff_ms(attempt, config.initial_backoff_ms, config.max_backoff_ms);
            lock_or_recover(&shared)
                .inbound
                .push_back(NetEvent::Reconnecting { attempt, delay_ms });
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
    });
}

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
fn spawn_web_ws(config: WsConfig, shared: Arc<Mutex<SharedQueues>>) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let Ok(ws) = web_sys::WebSocket::new(&config.url) else {
        lock_or_recover(&shared)
            .inbound
            .push_back(NetEvent::Error("Failed to construct WebSocket".into()));
        return;
    };
    ws.set_binary_type(web_sys::BinaryType::Arraybuffer);

    let shared_open = Arc::clone(&shared);
    let url_open = config.url.clone();
    let ws_flush = ws.clone();
    let on_open = Closure::wrap(Box::new(move |_e: web_sys::Event| {
        let mut g = lock_or_recover(&shared_open);
        g.connected = true;
        g.inbound.push_back(NetEvent::Connected {
            url: url_open.clone(),
        });
        while let Some(pkt) = g.outbound.pop_front() {
            let _ = ws_flush.send_with_u8_array(&pkt);
        }
    }) as Box<dyn FnMut(web_sys::Event)>);
    ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    on_open.forget();

    let shared_msg = Arc::clone(&shared);
    let ws_pump = ws.clone();
    let on_msg = Closure::wrap(Box::new(move |e: web_sys::MessageEvent| {
        if let Ok(abuf) = e.data().dyn_into::<js_sys::ArrayBuffer>() {
            let bytes = js_sys::Uint8Array::new(&abuf).to_vec();
            let mut g = lock_or_recover(&shared_msg);
            g.inbound.push_back(NetEvent::Binary(bytes));
            while let Some(pkt) = g.outbound.pop_front() {
                let _ = ws_pump.send_with_u8_array(&pkt);
            }
        }
    }) as Box<dyn FnMut(web_sys::MessageEvent)>);
    ws.set_onmessage(Some(on_msg.as_ref().unchecked_ref()));
    on_msg.forget();

    let shared_close = Arc::clone(&shared);
    let on_close = Closure::wrap(Box::new(move |e: web_sys::CloseEvent| {
        let mut g = lock_or_recover(&shared_close);
        g.connected = false;
        g.inbound
            .push_back(NetEvent::Disconnected { reason: e.reason() });
    }) as Box<dyn FnMut(web_sys::CloseEvent)>);
    ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    on_close.forget();
}

/// Unified binary message transport trait implemented identically by `LoopbackTransport`
/// (in-process authoritative server channel) and `WsClient` (WebSocket transport).
pub trait Transport: Send + Sync {
    /// Queues a raw binary payload for transmission, returning `Err(WsError::SendQueueFull)` on back-pressure.
    fn send(&self, payload: Vec<u8>) -> Result<(), WsError>;
    /// Drains all newly arrived `NetEvent`s since the previous poll.
    fn poll_events(&self) -> Vec<NetEvent>;
    /// Returns `true` while the transport link is active.
    fn is_connected(&self) -> bool;
}

impl Transport for WsClient {
    fn send(&self, payload: Vec<u8>) -> Result<(), WsError> {
        self.send_binary(payload)
    }

    fn poll_events(&self) -> Vec<NetEvent> {
        self.drain_events()
    }

    fn is_connected(&self) -> bool {
        WsClient::is_connected(self)
    }
}

struct LoopbackHalf {
    inbox: VecDeque<NetEvent>,
    max_queue: usize,
    connected: bool,
}

/// Zero-overhead in-process bidirectional binary transport matching `WsClient`'s exact `Transport` API.
///
/// Allows an authoritative server (`keepkin-server`) to run in-process for Slice 1, single-player,
/// or deterministic tests (`@codex`), and swap to `WsClient` without changing a single line of client/server logic.
#[derive(Clone)]
pub struct LoopbackTransport {
    mine: Arc<Mutex<LoopbackHalf>>,
    peer: Arc<Mutex<LoopbackHalf>>,
}

impl LoopbackTransport {
    /// Creates a connected `(client_end, server_end)` loopback transport pair with `max_queue` capacity per direction.
    pub fn pair(max_queue: usize) -> (Self, Self) {
        let cap = max_queue.max(1);
        let a = Arc::new(Mutex::new(LoopbackHalf {
            inbox: VecDeque::from([NetEvent::Connected {
                url: "loopback://client".into(),
            }]),
            max_queue: cap,
            connected: true,
        }));
        let b = Arc::new(Mutex::new(LoopbackHalf {
            inbox: VecDeque::from([NetEvent::Connected {
                url: "loopback://server".into(),
            }]),
            max_queue: cap,
            connected: true,
        }));

        (
            Self {
                mine: Arc::clone(&a),
                peer: Arc::clone(&b),
            },
            Self { mine: b, peer: a },
        )
    }

    /// Cleanly disconnects both ends of the loopback channel.
    pub fn close(&self, reason: impl Into<String>) {
        let reason = reason.into();
        {
            let mut m = lock_or_recover(&self.mine);
            m.connected = false;
        }
        let mut p = lock_or_recover(&self.peer);
        if p.connected {
            p.connected = false;
            p.inbox.push_back(NetEvent::Disconnected { reason });
        }
    }
}

impl Transport for LoopbackTransport {
    fn send(&self, payload: Vec<u8>) -> Result<(), WsError> {
        let mut peer = lock_or_recover(&self.peer);
        if !peer.connected {
            return Err(WsError::Disconnected);
        }
        let binary_count = peer
            .inbox
            .iter()
            .filter(|e| matches!(e, NetEvent::Binary(_)))
            .count();
        if binary_count >= peer.max_queue {
            return Err(WsError::SendQueueFull {
                capacity: peer.max_queue,
            });
        }
        peer.inbox.push_back(NetEvent::Binary(payload));
        Ok(())
    }

    fn poll_events(&self) -> Vec<NetEvent> {
        lock_or_recover(&self.mine).inbox.drain(..).collect()
    }

    fn is_connected(&self) -> bool {
        lock_or_recover(&self.mine).connected
    }
}

/// Plugin registering `WsClient` and pumping `NetEvent`s into `Events<NetEvent>` every `PreUpdate`.
#[derive(Debug, Default)]
pub struct NetPlugin;

impl Plugin for NetPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(WsClient::new());
        app.add_event::<NetEvent>();
        app.add_system(Stage::PreUpdate, |_world, res| {
            let drained = res
                .get::<WsClient>()
                .map(WsClient::drain_events)
                .unwrap_or_default();
            for ev in drained {
                res.send_event(ev);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_backoff_clamps_to_ceiling() {
        assert_eq!(compute_backoff_ms(1, 250, 4000), 250);
        assert_eq!(compute_backoff_ms(2, 250, 4000), 500);
        assert_eq!(compute_backoff_ms(3, 250, 4000), 1000);
        assert_eq!(compute_backoff_ms(10, 250, 4000), 4000);
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn websocket_echo_roundtrip_and_backpressure() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let msg = ws.read().unwrap();
            ws.send(msg).unwrap();
            let _ = ws.close(None);
        });

        let mut client = WsClient::new();
        client.connect(WsConfig {
            url: format!("ws://{addr}"),
            max_send_queue: 2,
            auto_reconnect: false,
            ..WsConfig::default()
        });

        // Back-pressure test before drain:
        client.send_binary(vec![1, 2, 3, 4]).unwrap();
        client.send_binary(vec![5, 6]).unwrap();
        assert!(matches!(
            client.send_binary(vec![7]),
            Err(WsError::SendQueueFull { capacity: 2 })
        ));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut echoed = None;
        while std::time::Instant::now() < deadline {
            for ev in client.drain_events() {
                if let NetEvent::Binary(b) = ev {
                    echoed = Some(b);
                    break;
                }
            }
            if echoed.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert_eq!(echoed, Some(vec![1, 2, 3, 4]));
        client.disconnect();
        let _ = server.join();
    }
}
