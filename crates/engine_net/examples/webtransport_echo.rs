#![forbid(unsafe_code)]
//! Echo server for the browser WebTransport check (`tools/net_verify/webtransport_live.mjs`).
//!
//! Binds the shared QUIC endpoint with WebTransport on `/patina`, using a fresh 7-day ECDSA
//! development certificate. It prints one JSON `ready` line with the port and certificate pin,
//! then one JSON line per transport event. Every message is echoed on the lane it arrived on, a
//! reliable `close` message makes the server disconnect that peer, and the server exits when
//! stdin closes.
//!
//! ```bash
//! cargo run -p engine_net --features quic --example webtransport_echo -- http://127.0.0.1:7316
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
        MAX_DATAGRAM_BYTES, QuicServerAdapter, QuicServerConfig, TransportAdapter, TransportEvent,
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
                allowed_origins: origins,
            }),
        )
        .map_err(|e| e.to_string())?;
        emit(&json!({
            "event": "ready",
            "port": server.local_addr().port(),
            "cert_sha256": pin,
            "not_after_unix": cert.not_after_unix,
        }));

        let stdin_open = Arc::new(AtomicBool::new(true));
        let watcher = Arc::clone(&stdin_open);
        std::thread::spawn(move || {
            for _ in std::io::stdin().lock().lines() {}
            watcher.store(false, Ordering::Release);
        });

        let mut events = Vec::new();
        while stdin_open.load(Ordering::Acquire) {
            server.poll(0, &mut events);
            for event in events.drain(..) {
                match event {
                    TransportEvent::Connected { peer, remote_label } => emit(&json!({
                        "event": "connected", "peer": peer.0, "remote": remote_label,
                    })),
                    TransportEvent::Disconnected { peer, reason } => emit(&json!({
                        "event": "disconnected", "peer": peer.0, "reason": reason,
                    })),
                    TransportEvent::Message {
                        peer,
                        lane,
                        payload,
                    } => {
                        emit(&json!({
                            "event": "message", "peer": peer.0, "lane": lane.to_wire(),
                            "len": payload.len(),
                        }));
                        if lane.is_reliable() && payload == b"close" {
                            server.disconnect(peer, "closed by the echo server");
                        } else if let Err(e) = server.send(peer, lane, &payload) {
                            emit(&json!({ "event": "send_failed", "error": e.to_string() }));
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn emit(value: &serde_json::Value) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    }
}
