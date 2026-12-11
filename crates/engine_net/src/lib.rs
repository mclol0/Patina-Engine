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
#[cfg(all(feature = "quic", not(target_family = "wasm")))]
pub mod fallback_check;
pub mod fallback_client;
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
pub mod session_client;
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
#[cfg(all(feature = "quic", not(target_family = "wasm")))]
pub use fallback_check::{FallbackSessionCheckReport, run_fallback_session_check};
pub use fallback_client::{DEFAULT_PRIMARY_CONNECT_DEADLINE_MS, FallbackClient};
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
    AssignRefusal, ClientInboundOutcome, ClientSession, ClockSync, DEFAULT_HANDSHAKE_TIMEOUT_MS,
    RejectCode, ServerInboundOutcome, ServerPolicy, ServerSessionManager, SessionMessage,
    SessionState,
};
pub use session_client::{SessionClient, SessionEvent, SessionTarget};
pub use sim_transport::{LinkCondition, NetProfile, SimulatedEndpoint, SimulatedLink};
pub use traits::{
    AllowAllLocalAuth, AuthRefusal, Authenticator, AuthorityModel, CodecLimits, ConnectionFacts,
    Lane, MAX_AUTH_TICKET_BYTES, MAX_DATAGRAM_BYTES, MAX_RELIABLE_MESSAGE_BYTES, NET_API_VERSION,
    NetCodec, NetError, PeerId, PlayerId, SimulationMode, TransportAdapter, TransportEvent,
    TransportSecurity, TransportStats,
};
pub use webtransport_adapter::{CertSha256Pin, WebTransportAdapter, WebTransportConfig};
#[cfg(all(feature = "quic", not(target_family = "wasm")))]
pub use webtransport_server::{
    WebTransportCheckReport, WebTransportServerConfig, run_webtransport_loopback_check,
};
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

/// Received events held before `drain_events`; further messages are dropped and counted.
pub const MAX_WS_INBOUND_EVENTS: usize = 4096;

#[derive(Default)]
struct SharedQueues {
    outbound: VecDeque<Vec<u8>>,
    inbound: VecDeque<NetEvent>,
    connected: bool,
    closing: bool,
    dropped_inbound: u64,
}

impl SharedQueues {
    /// Queue an event; past [`MAX_WS_INBOUND_EVENTS`] new messages are dropped, never lifecycle
    /// events.
    fn push_inbound(&mut self, event: NetEvent) {
        if matches!(event, NetEvent::Binary(_)) && self.inbound.len() >= MAX_WS_INBOUND_EVENTS {
            self.dropped_inbound = self.dropped_inbound.saturating_add(1);
            return;
        }
        self.inbound.push_back(event);
    }
}

/// Cross-platform binary WebSocket client stored in `Resources`.
pub struct WsClient {
    config: Option<WsConfig>,
    shared: Arc<Mutex<SharedQueues>>,
    /// The browser socket of the current connection (browser Wasm only).
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    web_socket: Option<u64>,
}

impl Default for WsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WsClient {
    /// Stop the native worker thread (and its reconnects) or close the browser socket.
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl WsClient {
    /// Creates an idle `WsClient` (call `connect` when ready to dial a server).
    pub fn new() -> Self {
        Self {
            config: None,
            shared: Arc::new(Mutex::new(SharedQueues::default())),
            #[cfg(all(target_family = "wasm", target_os = "unknown"))]
            web_socket: None,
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
        {
            self.web_socket = Some(web_ws::open(&config, shared));
        }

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
        // The browser socket is driven by events, so send now rather than wait for one.
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        if guard.connected
            && let Some(id) = self.web_socket
        {
            web_ws::flush(id, &mut guard);
        }
        Ok(())
    }

    /// Received messages dropped because [`MAX_WS_INBOUND_EVENTS`] were already waiting.
    pub fn dropped_inbound(&self) -> u64 {
        lock_or_recover(&self.shared).dropped_inbound
    }

    /// Current number of buffered outbound messages awaiting socket flush.
    pub fn queued_outbound_len(&self) -> usize {
        lock_or_recover(&self.shared).outbound.len()
    }

    /// Returns `true` if the underlying WebSocket handshake is currently open.
    pub fn is_connected(&self) -> bool {
        lock_or_recover(&self.shared).connected
    }

    /// Cleanly closes any active connection and stops auto-reconnect. The first call after
    /// `connect` reports `NetEvent::Disconnected`.
    pub fn disconnect(&mut self) {
        let mut guard = lock_or_recover(&self.shared);
        let was_open = self.config.is_some() && !guard.closing;
        guard.closing = true;
        guard.connected = false;
        guard.outbound.clear();
        if was_open {
            guard.push_inbound(NetEvent::Disconnected {
                reason: "disconnected locally".into(),
            });
        }
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        if let Some(id) = self.web_socket.take() {
            web_ws::close(id);
        }
    }

    /// Drains newly received `NetEvent`s into the caller or `Events<NetEvent>`.
    pub fn drain_events(&self) -> Vec<NetEvent> {
        let mut guard = lock_or_recover(&self.shared);
        guard.inbound.drain(..).collect()
    }
}

#[cfg(not(target_family = "wasm"))]
fn spawn_native_ws_worker(config: WsConfig, shared: Arc<Mutex<SharedQueues>>) {
    use std::time::Duration;
    use tungstenite::Message;
    use tungstenite::stream::MaybeTlsStream;

    std::thread::spawn(move || {
        let mut attempt: u32 = 0;

        loop {
            if lock_or_recover(&shared).closing {
                return;
            }

            match tungstenite::client::connect_with_config(
                config.url.as_str(),
                Some(ws_adapter::bounded_ws_config()),
                3,
            ) {
                Ok((mut socket, _response)) => {
                    attempt = 0;
                    if let MaybeTlsStream::Plain(tcp) = socket.get_mut() {
                        let _ = tcp.set_nonblocking(true);
                    }
                    {
                        let mut g = lock_or_recover(&shared);
                        if g.closing {
                            let _ = socket.close(None);
                            return;
                        }
                        g.connected = true;
                        g.push_inbound(NetEvent::Connected {
                            url: config.url.clone(),
                        });
                    }

                    let closed_reason = 'session: loop {
                        // Hand queued frames to the socket while its bounded write buffer has
                        // room, then read whatever has arrived. Frames it cannot take yet stay in
                        // `outbound`, whose cap pushes back on the caller as `SendQueueFull`.
                        loop {
                            let next = {
                                let mut g = lock_or_recover(&shared);
                                if g.closing {
                                    let _ = socket.close(None);
                                    let _ = socket.flush();
                                    return;
                                }
                                g.outbound.pop_front()
                            };
                            let Some(bytes) = next else { break };
                            match socket.write(Message::Binary(bytes.into())) {
                                // A would-block write still queued the frame for the next flush.
                                Ok(()) => {}
                                Err(ref e) if ws_adapter::ws_would_block(e) => {}
                                Err(tungstenite::Error::WriteBufferFull(frame)) => {
                                    // Not queued: put it back at the front, in order.
                                    if let Message::Frame(frame) = *frame {
                                        lock_or_recover(&shared)
                                            .outbound
                                            .push_front(frame.into_payload().to_vec());
                                    }
                                    break;
                                }
                                Err(e) => break 'session e.to_string(),
                            }
                        }
                        match socket.flush() {
                            Ok(()) => {}
                            Err(tungstenite::Error::Io(ref io_err))
                                if io_err.kind() == std::io::ErrorKind::WouldBlock => {}
                            Err(e) => break e.to_string(),
                        }

                        match socket.read() {
                            Ok(Message::Binary(b)) => {
                                lock_or_recover(&shared).push_inbound(NetEvent::Binary(b.to_vec()));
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

                    let mut g = lock_or_recover(&shared);
                    g.connected = false;
                    if g.closing {
                        return;
                    }
                    // Frames queued for the session that ended must not reach the next one.
                    g.outbound.clear();
                    g.push_inbound(NetEvent::Disconnected {
                        reason: closed_reason,
                    });
                }
                Err(e) => {
                    let mut g = lock_or_recover(&shared);
                    g.connected = false;
                    if config.auto_reconnect {
                        g.push_inbound(NetEvent::Error(e.to_string()));
                    } else if !g.closing {
                        // As in the browser: without a reconnect this client is finished, so
                        // say so and refuse further sends instead of queueing them forever.
                        g.closing = true;
                        g.outbound.clear();
                        g.push_inbound(NetEvent::Disconnected {
                            reason: format!("websocket failed to open: {e}"),
                        });
                    }
                }
            }

            if !config.auto_reconnect || lock_or_recover(&shared).closing {
                return;
            }
            attempt = attempt.saturating_add(1);
            let delay_ms =
                compute_backoff_ms(attempt, config.initial_backoff_ms, config.max_backoff_ms);
            lock_or_recover(&shared).push_inbound(NetEvent::Reconnecting { attempt, delay_ms });
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
    });
}

/// Browser WebSockets still open in this page. A socket and its event handlers are released
/// when it closes or its `WsClient` disconnects or is dropped.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
#[must_use]
pub fn open_browser_websockets() -> usize {
    web_ws::open_sockets()
}

/// Browser WebSocket glue. Sockets live in a thread-local table keyed by a plain ID, so
/// `WsClient` stays `Send + Sync`. One ID serves a client for its whole life: with
/// `auto_reconnect`, a closed socket is replaced after `compute_backoff_ms`, as on native.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod web_ws {
    use super::{NetEvent, SharedQueues, WsConfig, compute_backoff_ms, lock_or_recover};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};

    /// A browser socket and the event handlers it calls, released together.
    struct OpenSocket {
        ws: web_sys::WebSocket,
        _on_open: Closure<dyn FnMut(web_sys::Event)>,
        _on_message: Closure<dyn FnMut(web_sys::MessageEvent)>,
        _on_error: Closure<dyn FnMut(web_sys::Event)>,
        _on_close: Closure<dyn FnMut(web_sys::CloseEvent)>,
    }

    impl OpenSocket {
        /// Detach the handlers, so the browser stops calling them before they are freed.
        fn detach(&self) {
            self.ws.set_onopen(None);
            self.ws.set_onmessage(None);
            self.ws.set_onerror(None);
            self.ws.set_onclose(None);
        }
    }

    /// A reconnect waiting for its backoff: the browser timer and the callback it will run.
    struct PendingReconnect {
        timer: JsValue,
        _callback: Closure<dyn FnMut()>,
    }

    thread_local! {
        static SOCKETS: RefCell<BTreeMap<u64, OpenSocket>> =
            const { RefCell::new(BTreeMap::new()) };
        static RECONNECTS: RefCell<BTreeMap<u64, PendingReconnect>> =
            const { RefCell::new(BTreeMap::new()) };
        static NEXT_ID: Cell<u64> = const { Cell::new(1) };
    }

    /// Browser sockets and pending reconnect timers still held in this page (for leak checks).
    pub(super) fn open_sockets() -> usize {
        SOCKETS.with(|map| map.borrow().len()) + RECONNECTS.with(|map| map.borrow().len())
    }

    fn global_call(method: &str, args: &[&JsValue]) -> Option<JsValue> {
        let global = js_sys::global();
        let function = js_sys::Reflect::get(&global, &JsValue::from_str(method))
            .ok()?
            .dyn_into::<js_sys::Function>()
            .ok()?;
        let list = js_sys::Array::new();
        for arg in args {
            list.push(arg);
        }
        js_sys::Reflect::apply(&function, &global, &list).ok()
    }

    /// Open `config.url` for a new client and return the client's ID.
    pub(super) fn open(config: &WsConfig, shared: Arc<Mutex<SharedQueues>>) -> u64 {
        let id = NEXT_ID.with(|next| {
            let id = next.get();
            next.set(id.saturating_add(1));
            id
        });
        dial(id, Rc::new(config.clone()), shared, Rc::new(Cell::new(0)));
        id
    }

    /// One connection attempt for client `id`; `attempt` counts failures since the last success.
    fn dial(
        id: u64,
        config: Rc<WsConfig>,
        shared: Arc<Mutex<SharedQueues>>,
        attempt: Rc<Cell<u32>>,
    ) {
        if lock_or_recover(&shared).closing {
            return;
        }
        let ws = match web_sys::WebSocket::new(&config.url) {
            Ok(ws) => ws,
            Err(err) => {
                lock_or_recover(&shared).push_inbound(NetEvent::Error(format!(
                    "Failed to construct WebSocket: {err:?}"
                )));
                if config.auto_reconnect {
                    schedule_reconnect(id, config, shared, attempt);
                } else {
                    let mut g = lock_or_recover(&shared);
                    g.closing = true;
                    g.push_inbound(NetEvent::Disconnected {
                        reason: format!("websocket could not be created: {err:?}"),
                    });
                }
                return;
            }
        };
        ws.set_binary_type(web_sys::BinaryType::Arraybuffer);

        let shared_open = Arc::clone(&shared);
        let attempt_open = Rc::clone(&attempt);
        let url = config.url.clone();
        let on_open = Closure::<dyn FnMut(web_sys::Event)>::new(move |_e: web_sys::Event| {
            let mut g = lock_or_recover(&shared_open);
            if g.closing {
                return;
            }
            attempt_open.set(0);
            g.connected = true;
            g.push_inbound(NetEvent::Connected { url: url.clone() });
            flush(id, &mut g);
        });
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));

        let shared_msg = Arc::clone(&shared);
        let on_msg =
            Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
                if let Ok(buffer) = e.data().dyn_into::<js_sys::ArrayBuffer>() {
                    let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
                    lock_or_recover(&shared_msg).push_inbound(NetEvent::Binary(bytes));
                }
            });
        ws.set_onmessage(Some(on_msg.as_ref().unchecked_ref()));

        let shared_error = Arc::clone(&shared);
        let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |_e: web_sys::Event| {
            lock_or_recover(&shared_error).push_inbound(NetEvent::Error("WebSocket error".into()));
        });
        ws.set_onerror(Some(on_error.as_ref().unchecked_ref()));

        let shared_close = Arc::clone(&shared);
        let on_close =
            Closure::<dyn FnMut(web_sys::CloseEvent)>::new(move |e: web_sys::CloseEvent| {
                // This handler is one of the closures being released, so free them after it
                // returns.
                if let Some(socket) = SOCKETS.with(|map| map.borrow_mut().remove(&id)) {
                    socket.detach();
                    wasm_bindgen_futures::spawn_local(async move { drop(socket) });
                }
                let mut g = lock_or_recover(&shared_close);
                if g.closing {
                    g.connected = false;
                    return;
                }
                let was_connected = g.connected;
                g.connected = false;
                // Browsers hide why an upgrade failed (a refused origin's 403 included), and
                // most closes carry no reason; say at least whether the socket ever opened.
                let reason = match (e.reason(), was_connected) {
                    (reason, _) if !reason.is_empty() => reason,
                    (_, true) => format!("websocket closed (code {})", e.code()),
                    (_, false) => format!(
                        "websocket failed to open (code {}): the server refused the upgrade or \
                         could not be reached",
                        e.code()
                    ),
                };
                if !config.auto_reconnect {
                    g.closing = true;
                    g.push_inbound(NetEvent::Disconnected { reason });
                    return;
                }
                if was_connected {
                    // Frames queued for the session that ended must not reach the next one.
                    g.outbound.clear();
                    g.push_inbound(NetEvent::Disconnected { reason });
                } else {
                    g.push_inbound(NetEvent::Error(reason));
                }
                drop(g);
                schedule_reconnect(
                    id,
                    Rc::clone(&config),
                    Arc::clone(&shared_close),
                    Rc::clone(&attempt),
                );
            });
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        SOCKETS.with(|map| {
            map.borrow_mut().insert(
                id,
                OpenSocket {
                    ws,
                    _on_open: on_open,
                    _on_message: on_msg,
                    _on_error: on_error,
                    _on_close: on_close,
                },
            )
        });
    }

    /// Report the next attempt and dial again after its backoff.
    fn schedule_reconnect(
        id: u64,
        config: Rc<WsConfig>,
        shared: Arc<Mutex<SharedQueues>>,
        attempt: Rc<Cell<u32>>,
    ) {
        attempt.set(attempt.get().saturating_add(1));
        let delay_ms = compute_backoff_ms(
            attempt.get(),
            config.initial_backoff_ms,
            config.max_backoff_ms,
        );
        lock_or_recover(&shared).push_inbound(NetEvent::Reconnecting {
            attempt: attempt.get(),
            delay_ms,
        });
        let callback = Closure::<dyn FnMut()>::new(move || {
            // This callback is the pending reconnect being released; free it after it returns.
            if let Some(pending) = RECONNECTS.with(|map| map.borrow_mut().remove(&id)) {
                wasm_bindgen_futures::spawn_local(async move { drop(pending) });
            }
            dial(
                id,
                Rc::clone(&config),
                Arc::clone(&shared),
                Rc::clone(&attempt),
            );
        });
        // Backoffs are capped by the config; a delay past i32::MAX ms waits the longest a
        // browser timer can.
        let delay = JsValue::from(i32::try_from(delay_ms).unwrap_or(i32::MAX));
        let Some(timer) = global_call("setTimeout", &[callback.as_ref(), &delay]) else {
            return;
        };
        RECONNECTS.with(|map| {
            map.borrow_mut().insert(
                id,
                PendingReconnect {
                    timer,
                    _callback: callback,
                },
            )
        });
    }

    /// Hand every queued frame to the open browser socket.
    pub(super) fn flush(id: u64, queues: &mut SharedQueues) {
        SOCKETS.with(|map| {
            let map = map.borrow();
            let Some(OpenSocket { ws, .. }) = map.get(&id) else {
                return;
            };
            // `send` throws only while the socket is still connecting; the frame then stays
            // queued for the next flush.
            while let Some(frame) = queues.outbound.front() {
                if ws.send_with_u8_array(frame).is_err() {
                    break;
                }
                queues.outbound.pop_front();
            }
        });
    }

    /// Close client `id`'s socket and cancel a pending reconnect.
    pub(super) fn close(id: u64) {
        if let Some(socket) = SOCKETS.with(|map| map.borrow_mut().remove(&id)) {
            socket.detach();
            let _ = socket.ws.close();
        }
        if let Some(pending) = RECONNECTS.with(|map| map.borrow_mut().remove(&id)) {
            let _ = global_call("clearTimeout", &[&pending.timer]);
        }
    }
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
