//! Browser `WebTransport` (`HTTP/3` over `QUIC` + `TLS 1.3`) implementation of [`TransportAdapter`].
//!
//! - Uses the browser's built-in `WebTransport` API via `js_sys::Reflect`, avoiding any
//!   `--cfg=web_sys_unstable_apis` build trap and shipping zero cryptography inside Wasm.
//! - Enforces `https://` URLs (fail-closed against plaintext `http://`/`ws://`).
//! - Supports optional `serverCertificateHashes` SHA-256 leaf pinning for local 13-day ECDSA
//!   development certificates.
//! - Maps unreliable lanes onto WebTransport datagrams `[lane][payload]`, and each reliable lane
//!   onto one long-lived unidirectional stream of `[lane][len u32 LE][payload]` frames, so every
//!   reliable lane is ordered. This is the framing of the native `patina-1` QUIC adapter and the
//!   server in `webtransport_server`.
//! - Bounds what the server can make it hold: datagrams above the cap are dropped, at most
//!   8 incoming streams are read at once, a malformed or oversized message cancels its stream,
//!   and the inbound queue holds at most 4096 events.
//! - On non-browser targets, validates configuration and fails closed with an explicit error
//!   directing callers to native QUIC or `WsFallbackAdapter`.
#![forbid(unsafe_code)]

use crate::lock_or_recover;

use crate::traits::{
    Lane, MAX_DATAGRAM_BYTES, MAX_RELIABLE_MESSAGE_BYTES, NetError, PeerId, TransportAdapter,
    TransportEvent, TransportSecurity, TransportStats,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Validated SHA-256 DER leaf certificate fingerprint for WebTransport `serverCertificateHashes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertSha256Pin(pub [u8; 32]);

impl CertSha256Pin {
    /// Parses a 64-character lowercase/uppercase hex SHA-256 digest (optional `:` separators).
    pub fn from_hex(hex: &str) -> Result<Self, NetError> {
        let cleaned: String = hex
            .chars()
            .filter(|c| *c != ':' && !c.is_whitespace())
            .collect();
        if cleaned.len() != 64 {
            return Err(NetError::Malformed {
                reason: format!(
                    "certificate SHA-256 pin must be 64 hex chars (got {})",
                    cleaned.len()
                ),
            });
        }
        let mut bytes = [0u8; 32];
        for (i, slot) in bytes.iter_mut().enumerate() {
            *slot = u8::from_str_radix(&cleaned[i * 2..i * 2 + 2], 16).map_err(|_| {
                NetError::Malformed {
                    reason: "certificate SHA-256 pin contains non-hex characters".into(),
                }
            })?;
        }
        if bytes.iter().all(|&b| b == 0) {
            return Err(NetError::Malformed {
                reason: "certificate SHA-256 pin cannot be all zeroes".into(),
            });
        }
        Ok(Self(bytes))
    }
}

/// Configuration for [`WebTransportAdapter`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebTransportConfig {
    /// Server endpoint URL; MUST start with `https://`.
    pub url: String,
    /// Optional pinned SHA-256 hashes of short-lived (<= 14 day) ECDSA dev certificates.
    pub cert_pins: Vec<CertSha256Pin>,
    /// Maximum unreliable datagram payload accepted by this adapter.
    pub max_datagram_bytes: usize,
    /// Most unreliable datagrams the browser may hold unsent (at least 4). Past it, new datagrams
    /// are dropped as stale and counted in `packets_dropped_stale`.
    pub max_send_queue: usize,
    /// How long an incoming reliable message may take to arrive once its first byte has, before
    /// its stream is cancelled (clamped to `100..=60_000` ms). A stream idle between messages is
    /// never timed out: each reliable lane is one long-lived stream.
    #[serde(default = "default_stream_read_timeout_ms")]
    pub stream_read_timeout_ms: u64,
}

/// The server's per-message read deadline, so both ends give a stalled message the same time.
pub const DEFAULT_STREAM_READ_TIMEOUT_MS: u64 = 5_000;

fn default_stream_read_timeout_ms() -> u64 {
    DEFAULT_STREAM_READ_TIMEOUT_MS
}

impl Default for WebTransportConfig {
    fn default() -> Self {
        Self {
            url: "https://127.0.0.1:4433/patina".to_owned(),
            cert_pins: Vec::new(),
            max_datagram_bytes: MAX_DATAGRAM_BYTES,
            max_send_queue: 64,
            stream_read_timeout_ms: DEFAULT_STREAM_READ_TIMEOUT_MS,
        }
    }
}

impl WebTransportConfig {
    /// Validates security and policy invariants before opening any network socket.
    pub fn validate(&self) -> Result<(), NetError> {
        if !self.url.starts_with("https://") || self.url.len() <= "https://".len() {
            return Err(NetError::UnencryptedRefused {
                reason: "WebTransport requires an https:// URL (plaintext is prohibited)".into(),
            });
        }
        if self.cert_pins.len() > 8 {
            return Err(NetError::Malformed {
                reason: format!("too many certificate pins ({} > 8)", self.cert_pins.len()),
            });
        }
        for pin in &self.cert_pins {
            if pin.0.iter().all(|&b| b == 0) {
                return Err(NetError::Malformed {
                    reason: "certificate SHA-256 pin cannot be all zeroes".into(),
                });
            }
        }
        if self.max_datagram_bytes == 0 || self.max_datagram_bytes > MAX_DATAGRAM_BYTES {
            return Err(NetError::PayloadTooLarge {
                lane: Lane::StateUnreliable,
                size: self.max_datagram_bytes,
                cap: MAX_DATAGRAM_BYTES,
            });
        }
        Ok(())
    }
}

#[derive(Default)]
struct SharedWtQueues {
    ready: bool,
    closed: bool,
    /// The browser's datagram size limit minus the lane byte, once the session is ready.
    #[cfg_attr(
        not(all(target_family = "wasm", target_os = "unknown")),
        allow(dead_code)
    )]
    max_datagram_payload: Option<usize>,
    events: VecDeque<TransportEvent>,
    /// Datagrams dropped since the last `poll`.
    dropped_inbound: u64,
    /// Datagrams in `events`.
    datagrams: usize,
    /// Reliable payload bytes in `events`.
    reliable_bytes: usize,
}

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod browser_handles {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    pub(super) struct BrowserWtHandle {
        pub(super) wt: js_sys::Object,
        pub(super) datagram_writer: Option<js_sys::Object>,
        pub(super) reliable: std::rc::Rc<super::browser::ReliableSender>,
        /// Datagram writes the browser has not yet settled.
        pub(super) datagrams_in_flight: std::rc::Rc<std::cell::Cell<usize>>,
        /// Wakes stream readers waiting for room in the inbound queue.
        pub(super) room: std::rc::Rc<super::browser::RoomSignal>,
    }

    thread_local! {
        pub(super) static HANDLES: RefCell<BTreeMap<u64, BrowserWtHandle>> =
            const { RefCell::new(BTreeMap::new()) };
        pub(super) static NEXT_ID: RefCell<u64> = const { RefCell::new(1) };
    }
}

/// Promise-driven session tasks. Each runs on the page's event loop and only touches the shared
/// queue, so the adapter itself stays synchronous.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod browser {
    use super::{SharedWtQueues, browser_handles::HANDLES};
    use crate::lock_or_recover;
    use crate::traits::{Lane, MAX_RELIABLE_MESSAGE_BYTES, PeerId, TransportEvent};
    use js_sys::{Function, Object, Promise, Reflect, Uint8Array};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::{JsFuture, spawn_local};

    /// Datagrams held before `poll`; newer ones are dropped past this and counted in
    /// `packets_dropped_stale`. Connection events and reliable messages are never dropped for
    /// them.
    const MAX_INBOUND_DATAGRAMS: usize = 2048;
    /// Reliable bytes held before `poll`. Past this, stream readers stop reading, so the
    /// browser's QUIC flow control holds the server back (a background tab polls rarely).
    const MAX_PENDING_RELIABLE_BYTES: usize = 4 * MAX_RELIABLE_MESSAGE_BYTES;
    /// How long a stream reader waiting for room sleeps before checking again if nothing wakes
    /// it. `poll` and closing the session wake it at once; this only bounds a missed wakeup.
    const RELIABLE_ROOM_BACKSTOP_MS: i32 = 250;
    /// Server-opened streams read at once. Later streams wait unaccepted in the browser, whose
    /// QUIC stream credit then holds the server back.
    const MAX_INCOMING_STREAMS: u32 = 8;
    /// `[lane u8][len u32 LE]`
    const RELIABLE_HEADER_BYTES: usize = 5;

    fn get(target: &JsValue, key: &str) -> Result<JsValue, JsValue> {
        Reflect::get(target, &JsValue::from_str(key))
    }

    fn call(target: &JsValue, method: &str, arg: Option<&JsValue>) -> Result<JsValue, JsValue> {
        let function: Function = get(target, method)?.dyn_into()?;
        match arg {
            Some(arg) => function.call1(target, arg),
            None => function.call0(target),
        }
    }

    async fn settle(promise: JsValue) -> Result<JsValue, JsValue> {
        JsFuture::from(promise.dyn_into::<Promise>()?).await
    }

    /// `reader.cancel()`, with its promise handled: a stream that already broke may reject it,
    /// and an unhandled rejection would reach the page as an error.
    fn cancel(reader: &JsValue) {
        if let Ok(promise) = call(reader, "cancel", None) {
            spawn_local(async move {
                let _ = settle(promise).await;
            });
        }
    }

    /// One `reader.read()`: `Ok(None)` at the end of the stream.
    async fn read(reader: &JsValue) -> Result<Option<JsValue>, JsValue> {
        let result = settle(call(reader, "read", None)?).await?;
        if get(&result, "done")?.as_bool() == Some(true) {
            return Ok(None);
        }
        get(&result, "value").map(Some)
    }

    fn push_datagram(shared: &Mutex<SharedWtQueues>, lane: Lane, payload: Vec<u8>) {
        let mut g = lock_or_recover(shared);
        if g.datagrams >= MAX_INBOUND_DATAGRAMS {
            g.dropped_inbound = g.dropped_inbound.saturating_add(1);
            return;
        }
        g.datagrams += 1;
        g.events.push_back(TransportEvent::Message {
            peer: PeerId(1),
            lane,
            payload,
        });
    }

    /// A promise that `poll` or the session's close resolves, shared by every stream reader
    /// waiting for room in the inbound queue. At most one is pending.
    #[derive(Default)]
    pub(crate) struct RoomSignal {
        pending: RefCell<Option<(Promise, Function)>>,
    }

    impl RoomSignal {
        /// Resolves on the next `wake`, or after `RELIABLE_ROOM_BACKSTOP_MS`.
        async fn wait(&self) {
            let promise = {
                let mut pending = self.pending.borrow_mut();
                if pending.is_none() {
                    let mut resolve_fn = None;
                    let promise = Promise::new(&mut |resolve, _reject| resolve_fn = Some(resolve));
                    // The executor runs synchronously, so `resolve_fn` is set.
                    *pending = resolve_fn.map(|resolve| (promise, resolve));
                }
                pending.as_ref().map(|(promise, _)| promise.clone())
            };
            match promise {
                Some(promise) => {
                    let _ = race_timeout(promise, RELIABLE_ROOM_BACKSTOP_MS).await;
                }
                None => sleep_ms(RELIABLE_ROOM_BACKSTOP_MS).await,
            }
        }

        pub(crate) fn wake(&self) {
            if let Some((_, resolve)) = self.pending.borrow_mut().take() {
                let _ = resolve.call0(&JsValue::NULL);
            }
        }
    }

    /// Wake the stream readers of session `handle_id` waiting for room.
    pub(super) fn wake_room(handle_id: u64) {
        let room = HANDLES.with(|map| map.borrow().get(&handle_id).map(|h| Rc::clone(&h.room)));
        if let Some(room) = room {
            room.wake();
        }
    }

    /// Await `promise`, giving up after `ms`: `None` on timeout. The timer is cleared once
    /// either settles, and `race` subscribes to `promise`, so a later rejection is handled.
    async fn race_timeout(promise: Promise, ms: i32) -> Option<Result<JsValue, JsValue>> {
        let timed_out = JsValue::from_str("patina-timeout");
        let global = js_sys::global();
        let mut timer_id = None::<JsValue>;
        let timer = Promise::new(&mut |resolve, _reject| {
            // setTimeout(resolve, ms, marker): no Rust closure, so nothing to outlive.
            if let Ok(set_timeout) =
                get(&global, "setTimeout").and_then(|f| f.dyn_into::<Function>())
            {
                let args = js_sys::Array::of3(&resolve, &JsValue::from(ms.max(1)), &timed_out);
                timer_id = Reflect::apply(&set_timeout, &global, &args).ok();
            }
        });
        let outcome = JsFuture::from(Promise::race(&js_sys::Array::of2(&promise, &timer))).await;
        if let Some(id) = timer_id {
            let _ = call(&global, "clearTimeout", Some(&id));
        }
        match outcome {
            Ok(value) if value == timed_out => None,
            other => Some(other),
        }
    }

    /// Queue a reliable message, waiting while `MAX_PENDING_RELIABLE_BYTES` are already held.
    /// Returns `false` once the session has closed.
    async fn push_reliable(
        shared: &Mutex<SharedWtQueues>,
        room: &RoomSignal,
        lane: Lane,
        payload: Vec<u8>,
    ) -> bool {
        loop {
            {
                let mut g = lock_or_recover(shared);
                if g.closed {
                    return false;
                }
                if g.reliable_bytes == 0
                    || g.reliable_bytes + payload.len() <= MAX_PENDING_RELIABLE_BYTES
                {
                    g.reliable_bytes += payload.len();
                    g.events.push_back(TransportEvent::Message {
                        peer: PeerId(1),
                        lane,
                        payload,
                    });
                    return true;
                }
            }
            room.wait().await;
        }
    }

    fn report_closed(shared: &Mutex<SharedWtQueues>, reason: String) {
        let mut g = lock_or_recover(shared);
        if g.closed {
            return;
        }
        g.closed = true;
        g.ready = false;
        g.events.push_back(TransportEvent::Disconnected {
            peer: PeerId(1),
            reason,
        });
    }

    /// Wait for `ready`, start the readers, then report the session's end.
    pub(super) fn spawn_session(
        handle_id: u64,
        wt: Object,
        shared: Arc<Mutex<SharedWtQueues>>,
        remote_label: String,
        max_datagram_bytes: usize,
        stream_read_timeout: web_time::Duration,
    ) {
        let wt: JsValue = wt.into();
        let room = HANDLES
            .with(|map| map.borrow().get(&handle_id).map(|h| Rc::clone(&h.room)))
            .unwrap_or_default();
        // `closed` rejects when the session fails or is closed early (Firefox: "close() called
        // on WebTransport while connecting"). Handle it before anything can return early, so
        // no path leaves the page an unhandled rejection.
        if let Ok(closed) = get(&wt, "closed") {
            spawn_local(async move {
                let _ = settle(closed).await;
            });
        }
        spawn_local(async move {
            let ready = match get(&wt, "ready") {
                Ok(ready) => settle(ready).await,
                Err(e) => Err(e),
            };
            if let Err(err) = ready {
                HANDLES.with(|map| map.borrow_mut().remove(&handle_id));
                report_closed(
                    &shared,
                    format!("WebTransport ready failed (fall back to wss://): {err:?}"),
                );
                return;
            }
            let datagrams = get(&wt, "datagrams").ok();
            let writer = datagrams
                .as_ref()
                .and_then(|d| get(d, "writable").ok())
                .and_then(|w| call(&w, "getWriter", None).ok())
                .and_then(|w| w.dyn_into::<Object>().ok());
            let browser_limit = datagrams
                .as_ref()
                .and_then(|d| get(d, "maxDatagramSize").ok())
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v >= 1.0 && *v <= 65_536.0)
                // The filter bounds the value, so the cast cannot truncate.
                .map(|v| v as usize - 1);
            HANDLES.with(|map| {
                if let Some(handle) = map.borrow_mut().get_mut(&handle_id) {
                    handle.datagram_writer = writer;
                }
            });
            {
                let mut g = lock_or_recover(&shared);
                if g.closed {
                    return;
                }
                g.ready = true;
                g.max_datagram_payload =
                    Some(browser_limit.map_or(max_datagram_bytes, |b| b.min(max_datagram_bytes)));
                g.events.push_back(TransportEvent::Connected {
                    peer: PeerId(1),
                    remote_label,
                });
            }
            if let Some(datagrams) = datagrams {
                spawn_local(read_datagrams(
                    datagrams,
                    Arc::clone(&shared),
                    max_datagram_bytes,
                ));
            }
            spawn_local(read_incoming_streams(
                wt.clone(),
                Arc::clone(&shared),
                Rc::clone(&room),
                stream_read_timeout,
            ));
            let reason = match get(&wt, "closed") {
                Ok(closed) => match settle(closed).await {
                    Ok(info) => format!(
                        "WebTransport session closed: {}",
                        get(&info, "reason")
                            .ok()
                            .and_then(|r| r.as_string())
                            .unwrap_or_default()
                    ),
                    Err(err) => format!("WebTransport session failed: {err:?}"),
                },
                Err(err) => format!("WebTransport session failed: {err:?}"),
            };
            // The session is over; release its JavaScript objects. Readers waiting for room
            // wake, see the close and stop.
            HANDLES.with(|map| map.borrow_mut().remove(&handle_id));
            report_closed(&shared, reason);
            room.wake();
        });
    }

    /// Sessions whose JavaScript objects are still held (for leak checks).
    pub(super) fn open_handles() -> usize {
        HANDLES.with(|map| map.borrow().len())
    }

    async fn read_datagrams(datagrams: JsValue, shared: Arc<Mutex<SharedWtQueues>>, cap: usize) {
        let Ok(reader) = get(&datagrams, "readable").and_then(|r| call(&r, "getReader", None))
        else {
            return;
        };
        while let Ok(Some(chunk)) = read(&reader).await {
            let Ok(chunk) = chunk.dyn_into::<Uint8Array>() else {
                continue;
            };
            let bytes = chunk.to_vec();
            let Some((&lane, payload)) = bytes.split_first() else {
                continue;
            };
            if payload.len() > cap {
                continue;
            }
            // Reliable lanes travel only on streams; a datagram claiming one is dropped.
            if let Some(lane) = Lane::from_wire(lane)
                && !lane.is_reliable()
            {
                push_datagram(&shared, lane, payload.to_vec());
            }
        }
    }

    /// Counts streams being read and wakes the accept loop when one finishes.
    #[derive(Default)]
    struct StreamSlots {
        in_progress: Cell<u32>,
        waiter: RefCell<Option<Function>>,
    }

    impl StreamSlots {
        /// Wait until fewer than `MAX_INCOMING_STREAMS` streams are being read, then take a slot.
        async fn acquire(&self) {
            while self.in_progress.get() >= MAX_INCOMING_STREAMS {
                let freed = Promise::new(&mut |resolve, _reject| {
                    *self.waiter.borrow_mut() = Some(resolve);
                });
                let _ = JsFuture::from(freed).await;
            }
            self.in_progress.set(self.in_progress.get() + 1);
        }

        fn release(&self) {
            self.in_progress
                .set(self.in_progress.get().saturating_sub(1));
            if let Some(resolve) = self.waiter.borrow_mut().take() {
                let _ = resolve.call0(&JsValue::NULL);
            }
        }
    }

    async fn read_incoming_streams(
        wt: JsValue,
        shared: Arc<Mutex<SharedWtQueues>>,
        room: Rc<RoomSignal>,
        stream_read_timeout: web_time::Duration,
    ) {
        let Ok(reader) =
            get(&wt, "incomingUnidirectionalStreams").and_then(|s| call(&s, "getReader", None))
        else {
            return;
        };
        let slots = Rc::new(StreamSlots::default());
        loop {
            // Take a slot before accepting, so waiting streams stay unaccepted in the browser.
            slots.acquire().await;
            let Ok(Some(stream)) = read(&reader).await else {
                return;
            };
            let slots = Rc::clone(&slots);
            let shared = Arc::clone(&shared);
            let room = Rc::clone(&room);
            spawn_local(async move {
                read_messages(&stream, &shared, &room, stream_read_timeout).await;
                slots.release();
            });
        }
    }

    enum StreamRead {
        Chunk(JsValue),
        /// The stream ended or failed.
        End,
        TimedOut,
    }

    /// One `reader.read()`, given up at `deadline`.
    async fn read_before(reader: &JsValue, deadline: web_time::Instant) -> StreamRead {
        let remaining = deadline.saturating_duration_since(web_time::Instant::now());
        if remaining.is_zero() {
            return StreamRead::TimedOut;
        }
        let Ok(read) = call(reader, "read", None).and_then(|p| p.dyn_into::<Promise>()) else {
            return StreamRead::End;
        };
        let ms = i32::try_from(remaining.as_millis()).unwrap_or(i32::MAX);
        match race_timeout(read, ms).await {
            None => StreamRead::TimedOut,
            Some(Ok(result)) => match get(&result, "done").map(|d| d.as_bool()) {
                Ok(Some(false)) => get(&result, "value").map_or(StreamRead::End, StreamRead::Chunk),
                _ => StreamRead::End,
            },
            Some(Err(_)) => StreamRead::End,
        }
    }

    /// Read a stream's `[lane][len u32 LE][payload]` messages until it ends, queueing each as it
    /// completes. A malformed or oversized message cancels the rest of the stream, and so does a
    /// message not complete `timeout` after its first byte. Between messages the stream may idle.
    async fn read_messages(
        stream: &JsValue,
        shared: &Mutex<SharedWtQueues>,
        room: &RoomSignal,
        timeout: web_time::Duration,
    ) {
        let Ok(reader) = call(stream, "getReader", None) else {
            return;
        };
        let mut bytes: Vec<u8> = Vec::new();
        // Set while a message is partly read.
        let mut deadline: Option<web_time::Instant> = None;
        loop {
            let next = match deadline {
                None => match read(&reader).await {
                    Ok(Some(chunk)) => StreamRead::Chunk(chunk),
                    Ok(None) | Err(_) => StreamRead::End,
                },
                Some(deadline) => read_before(&reader, deadline).await,
            };
            let chunk = match next {
                StreamRead::Chunk(chunk) => chunk,
                // Leftover bytes at the end are a truncated message; drop them.
                StreamRead::End => return,
                StreamRead::TimedOut => {
                    cancel(&reader);
                    return;
                }
            };
            let Ok(chunk) = chunk.dyn_into::<Uint8Array>() else {
                cancel(&reader);
                return;
            };
            // Copy from the chunk only what the message being read still needs, after its header
            // checks out: a chunk may be large, and only one message at a time is held in Wasm
            // memory.
            let chunk_len = chunk.length();
            let mut offset = 0u32;
            while offset < chunk_len {
                let wanted = if bytes.len() < RELIABLE_HEADER_BYTES {
                    RELIABLE_HEADER_BYTES - bytes.len()
                } else {
                    let len = u32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
                    // Checked when the header completed, so this cannot exceed the cap.
                    let len = usize::try_from(len).unwrap_or(usize::MAX);
                    (RELIABLE_HEADER_BYTES + len).saturating_sub(bytes.len())
                };
                let take = u32::try_from(wanted)
                    .unwrap_or(u32::MAX)
                    .min(chunk_len - offset);
                bytes.extend_from_slice(&chunk.subarray(offset, offset + take).to_vec());
                offset += take;
                if bytes.len() == RELIABLE_HEADER_BYTES {
                    let len = u32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
                    // Unreliable lanes travel only as datagrams; a stream claiming one is
                    // cancelled.
                    let lane = Lane::from_wire(bytes[0]).filter(|lane| lane.is_reliable());
                    let len = usize::try_from(len)
                        .ok()
                        .filter(|len| *len <= MAX_RELIABLE_MESSAGE_BYTES);
                    let (Some(_), Some(len)) = (lane, len) else {
                        cancel(&reader);
                        return;
                    };
                    bytes.reserve_exact(len);
                }
                if bytes.len() < RELIABLE_HEADER_BYTES {
                    continue;
                }
                let len = u32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
                let len = usize::try_from(len).unwrap_or(usize::MAX);
                if bytes.len() < RELIABLE_HEADER_BYTES + len {
                    continue;
                }
                let Some(lane) = Lane::from_wire(bytes[0]) else {
                    return;
                };
                let payload = bytes.split_off(RELIABLE_HEADER_BYTES);
                bytes.clear();
                // The next message, if it has started, gets its own full time.
                deadline = None;
                if !push_reliable(shared, room, lane, payload).await {
                    cancel(&reader);
                    return;
                }
            }
            if bytes.is_empty() {
                deadline = None;
            } else if deadline.is_none() {
                deadline = Some(web_time::Instant::now() + timeout);
            }
        }
    }

    pub(super) enum DatagramSend {
        Sent,
        /// The browser has `limit` writes unsettled, so the uplink is congested: this datagram
        /// was stale before it left and is dropped instead of queued.
        Shed,
        Failed,
    }

    /// Queue one datagram, unless `limit` writes are already in flight. Each write's promise is
    /// awaited, so a rejection is handled and the in-flight count stays exact.
    pub(super) fn send_datagram(
        writer: &Object,
        framed: &[u8],
        in_flight: &Rc<Cell<usize>>,
        limit: usize,
    ) -> DatagramSend {
        if in_flight.get() >= limit {
            return DatagramSend::Shed;
        }
        let chunk = Uint8Array::from(framed);
        match call(writer, "write", Some(&chunk)) {
            Ok(promise) => {
                in_flight.set(in_flight.get().saturating_add(1));
                let in_flight = Rc::clone(in_flight);
                spawn_local(async move {
                    let _ = settle(promise).await;
                    in_flight.set(in_flight.get().saturating_sub(1));
                });
                DatagramSend::Sent
            }
            Err(_) => DatagramSend::Failed,
        }
    }

    /// The sending side of the reliable lanes: one long-lived unidirectional stream per lane,
    /// written in order. Few streams also matter for browsers: when a session's stream credit is
    /// used up, Chromium rejects `createUnidirectionalStream` and Firefox never settles it.
    #[derive(Default)]
    pub(super) struct ReliableSender {
        lanes: [LaneSender; 2],
    }

    #[derive(Default)]
    struct LaneSender {
        queue: RefCell<std::collections::VecDeque<Vec<u8>>>,
        writer: RefCell<Option<JsValue>>,
        running: Cell<bool>,
    }

    /// Reliable messages waiting per lane before `send` reports `QueueFull`.
    pub(super) const MAX_QUEUED_RELIABLE: usize = 1024;
    /// Wait before retrying after the browser refused a new stream.
    const STREAM_RETRY_MS: i32 = 5;
    /// Refused stream opens in a row after which the lane, and so the session, has failed.
    const MAX_FAILED_STREAM_OPENS: u32 = 20;
    /// Why a session ends when one of its reliable lane streams fails while it is open.
    const RELIABLE_LANE_FAILED_REASON: &str = "reliable lane stream failed";

    /// Queue one framed reliable message on `lane`; `false` when that lane's queue is full.
    pub(super) fn send_reliable(
        wt: &Object,
        sender: &Rc<ReliableSender>,
        lane: Lane,
        shared: &Arc<Mutex<SharedWtQueues>>,
        framed: Vec<u8>,
    ) -> bool {
        let index = usize::from(lane == Lane::GameplayReliable);
        let lane_sender = &sender.lanes[index];
        if lane_sender.queue.borrow().len() >= MAX_QUEUED_RELIABLE {
            return false;
        }
        lane_sender.queue.borrow_mut().push_back(framed);
        if !lane_sender.running.get() {
            lane_sender.running.set(true);
            spawn_local(drive_lane(
                wt.clone().into(),
                Rc::clone(sender),
                index,
                Arc::clone(shared),
            ));
        }
        true
    }

    /// Write a lane's queued frames in order, opening its stream first if needed.
    async fn drive_lane(
        wt: JsValue,
        sender: Rc<ReliableSender>,
        index: usize,
        shared: Arc<Mutex<SharedWtQueues>>,
    ) {
        let lane = &sender.lanes[index];
        let mut failed_opens = 0u32;
        loop {
            if lock_or_recover(&shared).closed {
                lane.queue.borrow_mut().clear();
                lane.running.set(false);
                return;
            }
            let existing = lane.writer.borrow().clone();
            let writer = match existing {
                Some(writer) => writer,
                None => match open_writer(&wt).await {
                    Some(writer) => {
                        failed_opens = 0;
                        *lane.writer.borrow_mut() = Some(writer.clone());
                        writer
                    }
                    None => {
                        failed_opens += 1;
                        if failed_opens >= MAX_FAILED_STREAM_OPENS {
                            // The browser keeps refusing streams on a session it has not closed;
                            // end it rather than retry forever.
                            lane.queue.borrow_mut().clear();
                            lane.running.set(false);
                            report_closed(&shared, RELIABLE_LANE_FAILED_REASON.to_owned());
                            close_with_reason(&wt, RELIABLE_LANE_FAILED_REASON);
                            return;
                        }
                        sleep_ms(STREAM_RETRY_MS).await;
                        continue;
                    }
                },
            };
            let Some(frame) = lane.queue.borrow_mut().pop_front() else {
                lane.running.set(false);
                return;
            };
            let chunk = Uint8Array::from(frame.as_slice());
            let written = match call(&writer, "write", Some(&chunk)) {
                Ok(promise) => settle(promise).await.is_ok(),
                Err(_) => false,
            };
            if !written {
                // The lane can deliver nothing more, so the session ends here: queued and later
                // messages fail visibly instead of vanishing. A stream that broke because the
                // session was already closing reports nothing new.
                lane.queue.borrow_mut().clear();
                *lane.writer.borrow_mut() = None;
                lane.running.set(false);
                report_closed(&shared, RELIABLE_LANE_FAILED_REASON.to_owned());
                close_with_reason(&wt, RELIABLE_LANE_FAILED_REASON);
                return;
            }
        }
    }

    /// `wt.close({closeCode: 0, reason})`, so the server hears why.
    /// Close the session with `reason`, cut to the 1024 bytes WebTransport allows at a
    /// character boundary.
    pub(super) fn close_with_reason(wt: &JsValue, reason: &str) {
        let mut end = reason.len().min(1024);
        while !reason.is_char_boundary(end) {
            end -= 1;
        }
        let reason = &reason[..end];
        let info = Object::new();
        let _ = Reflect::set(
            &info,
            &JsValue::from_str("closeCode"),
            &JsValue::from_f64(0.0),
        );
        let _ = Reflect::set(
            &info,
            &JsValue::from_str("reason"),
            &JsValue::from_str(reason),
        );
        let _ = call(wt, "close", Some(&info));
    }

    async fn open_writer(wt: &JsValue) -> Option<JsValue> {
        let created = call(wt, "createUnidirectionalStream", None).ok()?;
        let stream = settle(created).await.ok()?;
        call(&stream, "getWriter", None).ok()
    }

    async fn sleep_ms(ms: i32) {
        let timer = Promise::new(&mut |resolve, _reject| {
            let global = js_sys::global();
            if let Ok(set_timeout) =
                get(&global, "setTimeout").and_then(|f| f.dyn_into::<Function>())
            {
                let _ = set_timeout.call2(&global, &resolve, &JsValue::from(ms));
            }
        });
        let _ = JsFuture::from(timer).await;
    }
}

/// Browser WebTransport adapter implementing Patina's synchronous `Send + Sync` [`TransportAdapter`].
pub struct WebTransportAdapter {
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    handle_id: u64,
    config: WebTransportConfig,
    peer_id: PeerId,
    shared: Arc<Mutex<SharedWtQueues>>,
    stats: TransportStats,
}

impl WebTransportAdapter {
    /// Returns `true` when running in a browser context that exposes `globalThis.WebTransport`.
    ///
    /// Note: treat `is_browser_supported()` as a quick pre-check only; real support is confirmed
    /// only when an actual session becomes ready (otherwise fall back visibly to `WsFallbackAdapter`).
    #[must_use]
    pub fn is_browser_supported() -> bool {
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        {
            let global = js_sys::global();
            js_sys::Reflect::get(&global, &wasm_bindgen::JsValue::from_str("WebTransport"))
                .map(|v| v.is_function())
                .unwrap_or(false)
        }
        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        {
            false
        }
    }

    /// Validates `config` and opens a browser WebTransport session (browser Wasm only).
    ///
    /// On native desktop / WASI targets, fails closed with `NetError::Rejected` so callers never
    /// receive a silent no-op transport.
    pub fn connect(config: WebTransportConfig) -> Result<Self, NetError> {
        config.validate()?;
        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        {
            let _ = config;
            Err(NetError::Rejected {
                code: "webtransport_browser_only",
                detail: "WebTransportAdapter is browser-only; use native QUIC or WsFallbackAdapter"
                    .into(),
            })
        }
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        {
            Self::connect_browser(config)
        }
    }

    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    fn connect_browser(config: WebTransportConfig) -> Result<Self, NetError> {
        use browser_handles::{BrowserWtHandle, HANDLES, NEXT_ID};
        use js_sys::{Array, Function, Object, Reflect, Uint8Array};
        use wasm_bindgen::{JsCast, JsValue};

        let global = js_sys::global();
        let ctor = Reflect::get(&global, &JsValue::from_str("WebTransport"))
            .ok()
            .and_then(|v| v.dyn_into::<Function>().ok())
            .ok_or_else(|| NetError::Rejected {
                code: "webtransport_unavailable",
                detail: "Browser does not expose WebTransport (fall back to wss://)".into(),
            })?;

        let args = Array::new();
        args.push(&JsValue::from_str(&config.url));
        if !config.cert_pins.is_empty() {
            let opts = Object::new();
            let hashes = Array::new();
            for pin in &config.cert_pins {
                let entry = Object::new();
                let _ = Reflect::set(
                    &entry,
                    &JsValue::from_str("algorithm"),
                    &JsValue::from_str("sha-256"),
                );
                let arr = Uint8Array::from(pin.0.as_slice());
                let _ = Reflect::set(&entry, &JsValue::from_str("value"), &arr);
                hashes.push(&entry);
            }
            let _ = Reflect::set(
                &opts,
                &JsValue::from_str("serverCertificateHashes"),
                &hashes,
            );
            args.push(&opts);
        }

        let wt_obj = Reflect::construct(&ctor, &args)
            .map_err(|e| NetError::Rejected {
                code: "webtransport_construct_failed",
                detail: format!("new WebTransport() failed: {e:?}"),
            })?
            .dyn_into::<Object>()
            .map_err(|_| NetError::Rejected {
                code: "webtransport_construct_failed",
                detail: "WebTransport constructor did not return an Object".into(),
            })?;

        let handle_id = NEXT_ID.with(|cell| {
            let mut id = cell.borrow_mut();
            let cur = *id;
            *id = id.saturating_add(1);
            cur
        });
        HANDLES.with(|map| {
            map.borrow_mut().insert(
                handle_id,
                BrowserWtHandle {
                    wt: wt_obj.clone(),
                    datagram_writer: None,
                    reliable: std::rc::Rc::default(),
                    datagrams_in_flight: std::rc::Rc::default(),
                    room: std::rc::Rc::default(),
                },
            );
        });

        let shared = Arc::new(Mutex::new(SharedWtQueues::default()));
        browser::spawn_session(
            handle_id,
            wt_obj,
            Arc::clone(&shared),
            config.url.clone(),
            config.max_datagram_bytes,
            web_time::Duration::from_millis(config.stream_read_timeout_ms.clamp(100, 60_000)),
        );

        Ok(Self {
            handle_id,
            config,
            peer_id: PeerId(1),
            shared,
            stats: TransportStats {
                degraded: false,
                ..TransportStats::default()
            },
        })
    }

    #[must_use]
    pub fn config(&self) -> &WebTransportConfig {
        &self.config
    }
}

impl TransportAdapter for WebTransportAdapter {
    fn poll(&mut self, _now_ms: u64, out: &mut Vec<TransportEvent>) {
        let mut g = lock_or_recover(&self.shared);
        while let Some(ev) = g.events.pop_front() {
            if let TransportEvent::Message { ref payload, .. } = ev {
                self.stats.packets_received = self.stats.packets_received.saturating_add(1);
                self.stats.bytes_received = self
                    .stats
                    .bytes_received
                    .saturating_add(u64::try_from(payload.len()).unwrap_or(u64::MAX));
            }
            out.push(ev);
        }
        g.datagrams = 0;
        let had_reliable = std::mem::take(&mut g.reliable_bytes) > 0;
        self.stats.packets_dropped_stale = self
            .stats
            .packets_dropped_stale
            .saturating_add(std::mem::take(&mut g.dropped_inbound));
        drop(g);
        // Stream readers waiting for room can go on at once.
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        if had_reliable {
            browser::wake_room(self.handle_id);
        }
        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        let _ = had_reliable;
    }

    fn send(&mut self, peer: PeerId, lane: Lane, payload: &[u8]) -> Result<(), NetError> {
        if peer != self.peer_id {
            return Err(NetError::Disconnected { peer });
        }
        let cap = if lane.is_reliable() {
            MAX_RELIABLE_MESSAGE_BYTES
        } else {
            self.config.max_datagram_bytes
        };
        if payload.len() > cap {
            return Err(NetError::PayloadTooLarge {
                lane,
                size: payload.len(),
                cap,
            });
        }

        let (ready, browser_cap) = {
            let g = lock_or_recover(&self.shared);
            (g.ready && !g.closed, g.max_datagram_payload)
        };
        if !ready {
            return Err(NetError::Disconnected { peer });
        }
        if !lane.is_reliable()
            && let Some(browser_cap) = browser_cap
            && payload.len() > browser_cap
        {
            return Err(NetError::PayloadTooLarge {
                lane,
                size: payload.len(),
                cap: browser_cap,
            });
        }

        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        {
            use browser_handles::HANDLES;

            let framed = if lane.is_reliable() {
                let len = u32::try_from(payload.len()).map_err(|_| NetError::PayloadTooLarge {
                    lane,
                    size: payload.len(),
                    cap: MAX_RELIABLE_MESSAGE_BYTES,
                })?;
                let mut framed = Vec::with_capacity(5 + payload.len());
                framed.push(lane.to_wire());
                framed.extend_from_slice(&len.to_le_bytes());
                framed.extend_from_slice(payload);
                framed
            } else {
                let mut framed = Vec::with_capacity(1 + payload.len());
                framed.push(lane.to_wire());
                framed.extend_from_slice(payload);
                framed
            };
            let sent = HANDLES.with(|map| {
                let borrow = map.borrow();
                let Some(handle) = borrow.get(&self.handle_id) else {
                    return Err(NetError::Disconnected { peer });
                };
                if lane.is_reliable() {
                    if browser::send_reliable(
                        &handle.wt,
                        &handle.reliable,
                        lane,
                        &self.shared,
                        framed.clone(),
                    ) {
                        Ok(())
                    } else {
                        Err(NetError::QueueFull {
                            lane,
                            capacity: browser::MAX_QUEUED_RELIABLE,
                        })
                    }
                } else {
                    let Some(writer) = handle.datagram_writer.as_ref() else {
                        return Err(NetError::Disconnected { peer });
                    };
                    match browser::send_datagram(
                        writer,
                        &framed,
                        &handle.datagrams_in_flight,
                        self.config.max_send_queue.max(4),
                    ) {
                        browser::DatagramSend::Sent => Ok(()),
                        browser::DatagramSend::Shed => Err(NetError::QueueFull {
                            lane,
                            capacity: self.config.max_send_queue.max(4),
                        }),
                        browser::DatagramSend::Failed => Err(NetError::Disconnected { peer }),
                    }
                }
            });
            let sent = match sent {
                // Unreliable lanes shed stale datagrams under congestion; that is not an error.
                Err(NetError::QueueFull { lane, .. }) if !lane.is_reliable() => {
                    self.stats.packets_dropped_stale =
                        self.stats.packets_dropped_stale.saturating_add(1);
                    return Ok(());
                }
                other => other,
            };
            sent?;
            self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
            // Payload bytes, as the native QUIC and WebSocket adapters count them.
            self.stats.bytes_sent = self
                .stats
                .bytes_sent
                .saturating_add(u64::try_from(payload.len()).unwrap_or(u64::MAX));
            Ok(())
        }
        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        {
            Err(NetError::Disconnected { peer })
        }
    }

    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        if peer != self.peer_id {
            return;
        }
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        {
            use browser_handles::HANDLES;

            // The server hears `reason` in the session close.
            let handle = HANDLES.with(|map| map.borrow_mut().remove(&self.handle_id));
            if let Some(handle) = handle {
                browser::close_with_reason(&handle.wt, reason);
                self.mark_closed(peer, reason);
                // Readers waiting for room wake, see the close and stop.
                handle.room.wake();
                return;
            }
        }
        self.mark_closed(peer, reason);
    }

    fn security(&self) -> TransportSecurity {
        TransportSecurity::EncryptedAuthenticated {
            protocol: "Browser WebTransport (HTTP/3 QUIC)".into(),
            cipher_note: "Browser-managed TLS 1.3 AEAD".into(),
        }
    }

    fn stats(&self) -> TransportStats {
        self.stats.clone()
    }
}

impl WebTransportAdapter {
    fn mark_closed(&self, peer: PeerId, reason: &str) {
        let mut g = lock_or_recover(&self.shared);
        let was_closed = g.closed;
        g.closed = true;
        g.ready = false;
        if !was_closed {
            g.events.push_back(TransportEvent::Disconnected {
                peer,
                reason: reason.to_owned(),
            });
        }
    }
}

impl Drop for WebTransportAdapter {
    /// Close the browser session and release its JavaScript objects.
    fn drop(&mut self) {
        self.disconnect(self.peer_id, "adapter dropped");
    }
}

/// Browser WebTransport sessions still holding JavaScript objects in this page. Every session
/// releases them when it closes, fails to open, or its adapter is dropped.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
#[must_use]
pub fn open_browser_sessions() -> usize {
    browser::open_handles()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_plaintext_http_and_ws_urls() {
        let mut cfg = WebTransportConfig {
            url: "http://127.0.0.1:4433/patina".into(),
            ..WebTransportConfig::default()
        };
        assert!(matches!(
            cfg.validate(),
            Err(NetError::UnencryptedRefused { .. })
        ));
        cfg.url = "ws://127.0.0.1:4433/patina".into();
        assert!(matches!(
            cfg.validate(),
            Err(NetError::UnencryptedRefused { .. })
        ));
    }

    #[test]
    fn parses_valid_sha256_pins_and_rejects_zero_or_short_pins() {
        let hex = "01:23:45:67:89:ab:cd:ef:01:23:45:67:89:ab:cd:ef:01:23:45:67:89:ab:cd:ef:01:23:45:67:89:ab:cd:ef";
        let pin = CertSha256Pin::from_hex(hex).expect("valid sha256 pin");
        assert_eq!(pin.0[0], 0x01);
        assert_eq!(pin.0[31], 0xef);

        assert!(CertSha256Pin::from_hex("deadbeef").is_err());
        assert!(CertSha256Pin::from_hex(&"00".repeat(32)).is_err());
    }

    #[test]
    fn non_browser_connect_fails_closed_explicitly() {
        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        {
            assert!(!WebTransportAdapter::is_browser_supported());
            let err = WebTransportAdapter::connect(WebTransportConfig::default());
            assert!(matches!(err, Err(NetError::Rejected { .. })));
        }
    }
}
