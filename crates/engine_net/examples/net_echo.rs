#![forbid(unsafe_code)]
//! Echo server for the browser transport check (`tools/net_verify/browser_transports.mjs`).
//!
//! Binds the shared QUIC endpoint with WebTransport on `/patina`, using a fresh 7-day ECDSA
//! development certificate, and a loopback WebSocket fallback listener. It prints one JSON `ready`
//! line with both ports and the certificate pin, then one JSON line per transport event. Every
//! message is echoed on the lane it arrived on, a reliable `close` message makes the server
//! disconnect that peer, and the server exits when stdin closes.
//!
//! A reliable `stall` message over WebTransport makes the server open a stream that stops
//! partway through a message (feature `test-hooks`); a `stalled_stream_stopped` line reports
//! each one the browser gives up on.
//!
//! ```bash
//! cargo run -p engine_net --features test-hooks --example net_echo -- http://127.0.0.1:7316
//! ```

#[cfg(target_family = "wasm")]
fn main() {}

#[cfg(not(target_family = "wasm"))]
fn main() -> std::process::ExitCode {
    match native::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("webtransport_echo: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_family = "wasm"))]
mod native {
    use engine_net::dev_cert::generate_browser_dev_certificate;
    use engine_net::webtransport_server::WebTransportServerConfig;
    use engine_net::{
        Lane, MAX_DATAGRAM_BYTES, NetError, PeerId, QuicServerAdapter, QuicServerConfig,
        TransportAdapter, TransportEvent, WsServerAdapter, WsServerConfig,
    };
    use serde_json::json;
    use std::io::{BufRead, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    const DEV_CERT_VALIDITY_SECS: u64 = 7 * 24 * 60 * 60;

    pub(super) fn run() -> Result<(), String> {
        let origins: Vec<String> = std::env::args().skip(1).collect();
        if origins.is_empty() {
            return Err("pass at least one allowed page origin".into());
        }
        let cert =
            generate_browser_dev_certificate(DEV_CERT_VALIDITY_SECS).map_err(|e| e.to_string())?;
        let pin: String = cert.pin.0.iter().map(|b| format!("{b:02x}")).collect();
        let mut server = QuicServerAdapter::bind_with_webtransport(
            QuicServerConfig {
                bind_addr: "127.0.0.1:0".into(),
                cert_der: cert.cert_der,
                key_der: cert.key_pkcs8_der,
                max_peers: 4,
                max_datagram_bytes: MAX_DATAGRAM_BYTES,
            },
            Some(WebTransportServerConfig {
                path: "/patina".into(),
                allowed_origins: origins.clone(),
            }),
        )
        .map_err(|e| e.to_string())?;
        let mut fallback = WsServerAdapter::bind(WsServerConfig {
            bind_addr: "127.0.0.1:0".into(),
            max_peers: 4,
            allow_non_loopback: false,
            behind_tls_proxy: false,
            // Only browser probes connect, from the same pages as WebTransport.
            allowed_origins: origins,
            require_origin: true,
        })
        .map_err(|e| e.to_string())?;
        emit(&json!({
            "event": "ready",
            "port": server.local_addr().port(),
            "ws_port": fallback.local_addr().port(),
            "cert_sha256": pin,
            "not_after_unix": cert.not_after_unix,
        }));

        let stdin_open = Arc::new(AtomicBool::new(true));
        let watcher = Arc::clone(&stdin_open);
        std::thread::spawn(move || {
            for _ in std::io::stdin().lock().lines() {}
            watcher.store(false, Ordering::Release);
        });

        let mut refused_origins = 0;
        let mut stalled_stopped = 0;
        while stdin_open.load(Ordering::Acquire) {
            for peer in pump(&mut server, "webtransport") {
                server.open_stalled_stream(peer);
            }
            pump(&mut fallback, "websocket");
            if server.stalled_streams_stopped() > stalled_stopped {
                stalled_stopped = server.stalled_streams_stopped();
                emit(&json!({
                    "event": "stalled_stream_stopped", "transport": "webtransport",
                    "total": stalled_stopped,
                }));
            }
            if fallback.refused_origins() > refused_origins {
                refused_origins = fallback.refused_origins();
                emit(&json!({
                    "event": "origin_refused", "transport": "websocket", "total": refused_origins,
                }));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    /// Report and echo everything one transport has received. Returns the peers that asked for
    /// a stalled stream.
    fn pump(transport: &mut dyn TransportAdapter, name: &str) -> Vec<PeerId> {
        let mut stall = Vec::new();
        let mut events = Vec::new();
        transport.poll(0, &mut events);
        for event in events {
            match event {
                TransportEvent::Connected { peer, remote_label } => emit(&json!({
                    "event": "connected", "transport": name, "peer": peer.0, "remote": remote_label,
                })),
                TransportEvent::Disconnected { peer, reason } => emit(&json!({
                    "event": "disconnected", "transport": name, "peer": peer.0, "reason": reason,
                })),
                TransportEvent::Message {
                    peer,
                    lane,
                    payload,
                } => {
                    emit(&json!({
                        "event": "message", "transport": name, "peer": peer.0,
                        "lane": lane.to_wire(), "len": payload.len(),
                    }));
                    if lane.is_reliable() && payload == b"close" {
                        transport.disconnect(peer, "closed by the echo server");
                    } else if lane.is_reliable() && payload == b"stall" {
                        stall.push(peer);
                    } else if lane.is_reliable() && payload == b"flood-in" {
                        flood(transport, peer, name);
                    } else if lane.is_reliable() && payload == b"flood-big" {
                        flood_big(transport, peer, name);
                    } else if let Err(e) = transport.send(peer, lane, &payload) {
                        emit(
                            &json!({ "event": "send_failed", "transport": name, "error": e.to_string() }),
                        );
                    }
                }
            }
        }
        stall
    }

    /// Send `peer` 3000 datagrams and eight 48 KiB reliable messages at once, then
    /// "flood-done" on the control lane. Message `i` is 48 KiB of byte `i`.
    fn flood(transport: &mut dyn TransportAdapter, peer: PeerId, name: &str) {
        let (mut datagrams_sent, mut datagrams_failed) = (0u32, 0u32);
        for i in 0..3000u32 {
            match transport.send(peer, Lane::StateUnreliable, &i.to_le_bytes()) {
                Ok(()) => datagrams_sent += 1,
                Err(_) => datagrams_failed += 1,
            }
        }
        let mut reliable_failed = 0u32;
        for i in 0..8u8 {
            if transport
                .send(peer, Lane::GameplayReliable, &vec![i; 48 * 1024])
                .is_err()
            {
                reliable_failed += 1;
            }
        }
        if transport
            .send(peer, Lane::ControlReliable, b"flood-done")
            .is_err()
        {
            reliable_failed += 1;
        }
        emit(&json!({
            "event": "flood_sent", "transport": name, "datagrams_sent": datagrams_sent,
            "datagrams_failed": datagrams_failed, "reliable_failed": reliable_failed,
        }));
    }

    /// Send `peer` eighty 60 KiB reliable messages (4.7 MiB, past a client's 4 MiB inbound
    /// queue), waiting out the bounded write buffer, until it is sent or the peer is gone.
    fn flood_big(transport: &mut dyn TransportAdapter, peer: PeerId, name: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut sent = 0u32;
        let mut stopped = None;
        'messages: for i in 0..80u8 {
            loop {
                match transport.send(peer, Lane::GameplayReliable, &vec![i; 60 * 1024]) {
                    Ok(()) => {
                        sent += 1;
                        break;
                    }
                    Err(NetError::QueueFull { .. }) if std::time::Instant::now() < deadline => {
                        // Polling flushes the write buffer; report lifecycle events as usual.
                        let mut events = Vec::new();
                        transport.poll(0, &mut events);
                        for event in events {
                            if let TransportEvent::Disconnected { peer, reason } = event {
                                emit(&json!({
                                    "event": "disconnected", "transport": name,
                                    "peer": peer.0, "reason": reason,
                                }));
                            }
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(e) => {
                        stopped = Some(e.to_string());
                        break 'messages;
                    }
                }
            }
        }
        emit(&json!({
            "event": "flood_big_sent", "transport": name, "sent": sent, "stopped": stopped,
        }));
    }

    fn emit(value: &serde_json::Value) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    }
}
