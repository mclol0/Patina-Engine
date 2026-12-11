#![forbid(unsafe_code)]
//! Standalone headless Patina dedicated authoritative server example (`dedicated_server`).
//!
//! Runs a fixed-tick `DedicatedServerHost` over encrypted native **QUIC (TLS 1.3 / ALPN `patina-1`,
//! 0-RTT disabled)**, optionally serves a bounded read-only localhost HTTP Prometheus `/metrics`
//! and `/metrics.json` endpoint (zero phone-home, zero write/admin endpoints), and optionally
//! exports a privacy-redacted `NetReplayJournal` evidence bundle on clean shutdown.
//!
//! Example:
//! ```bash
//! cargo run --locked -p engine_net --features quic --bin patina-net-server -- \
//!     --bind 127.0.0.1:0 --metrics-bind 127.0.0.1:0 --preset coop \
//!     --dev-loopback-cert --max-ticks 120 --export-replay /tmp/match.replay.json
//! ```

#[cfg(target_family = "wasm")]
fn main() {
    eprintln!("dedicated_server requires a native desktop/server target with `--features quic`.");
}

#[cfg(not(target_family = "wasm"))]
fn main() -> std::process::ExitCode {
    match native::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("dedicated_server error: {msg}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_family = "wasm"))]
mod native {
    use engine_net::{
        CertSha256Pin, DedicatedServerHost, MAX_DATAGRAM_BYTES, MultiTransportAdapter, Net,
        PATINA_QUIC_ALPN, PinnedInviteCode, QuicServerAdapter, QuicServerConfig,
        ServerMetricsSnapshot, WsServerAdapter, WsServerConfig, loopback_test_credentials,
    };
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::path::PathBuf;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::{Duration, Instant};

    struct CliArgs {
        bind: String,
        ws_fallback_bind: Option<String>,
        allow_non_loopback_ws_fallback: bool,
        preset: String,
        metrics_bind: Option<String>,
        allow_non_loopback_metrics: bool,
        dev_loopback_cert: bool,
        cert_der: Option<PathBuf>,
        key_der: Option<PathBuf>,
        max_ticks: u64,
        export_replay: Option<PathBuf>,
    }

    fn parse_args() -> Result<CliArgs, String> {
        let mut out = CliArgs {
            bind: "127.0.0.1:0".into(),
            ws_fallback_bind: None,
            allow_non_loopback_ws_fallback: false,
            preset: "coop".into(),
            metrics_bind: None,
            allow_non_loopback_metrics: false,
            dev_loopback_cert: false,
            cert_der: None,
            key_der: None,
            max_ticks: 0,
            export_replay: None,
        };
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--bind" => {
                    i += 1;
                    out.bind = args.get(i).ok_or("missing value after --bind")?.clone();
                }
                "--ws-fallback-bind" => {
                    i += 1;
                    out.ws_fallback_bind = Some(
                        args.get(i)
                            .ok_or("missing value after --ws-fallback-bind")?
                            .clone(),
                    );
                }
                "--allow-non-loopback-ws-fallback" => {
                    out.allow_non_loopback_ws_fallback = true;
                }
                "--preset" => {
                    i += 1;
                    out.preset = args.get(i).ok_or("missing value after --preset")?.clone();
                }
                "--metrics-bind" => {
                    i += 1;
                    out.metrics_bind = Some(
                        args.get(i)
                            .ok_or("missing value after --metrics-bind")?
                            .clone(),
                    );
                }
                "--allow-non-loopback-metrics" => {
                    out.allow_non_loopback_metrics = true;
                }
                "--dev-loopback-cert" => {
                    out.dev_loopback_cert = true;
                }
                "--cert-der" => {
                    i += 1;
                    out.cert_der = Some(PathBuf::from(
                        args.get(i).ok_or("missing value after --cert-der")?,
                    ));
                }
                "--key-der" => {
                    i += 1;
                    out.key_der = Some(PathBuf::from(
                        args.get(i).ok_or("missing value after --key-der")?,
                    ));
                }
                "--max-ticks" => {
                    i += 1;
                    let raw = args.get(i).ok_or("missing value after --max-ticks")?;
                    out.max_ticks = raw
                        .parse::<u64>()
                        .map_err(|_| format!("invalid --max-ticks value `{raw}`"))?;
                }
                "--export-replay" => {
                    i += 1;
                    out.export_replay = Some(PathBuf::from(
                        args.get(i).ok_or("missing value after --export-replay")?,
                    ));
                }
                other => return Err(format!("unknown argument `{other}`")),
            }
            i += 1;
        }
        Ok(out)
    }

    fn spawn_metrics_http_server(
        bind: &str,
        allow_non_loopback: bool,
        snapshot: Arc<Mutex<ServerMetricsSnapshot>>,
        stop: Arc<AtomicBool>,
    ) -> Result<(SocketAddr, std::thread::JoinHandle<()>), String> {
        let addr: SocketAddr = bind
            .parse()
            .map_err(|e| format!("invalid --metrics-bind `{bind}`: {e}"))?;
        if !addr.ip().is_loopback() && !allow_non_loopback {
            return Err(
                "refusing non-loopback --metrics-bind without --allow-non-loopback-metrics".into(),
            );
        }
        let listener = TcpListener::bind(addr)
            .map_err(|e| format!("failed to bind metrics TCP socket: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("failed to configure nonblocking metrics listener: {e}"))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| format!("failed to read metrics local_addr: {e}"))?;

        let handle = std::thread::Builder::new()
            .name("patina-metrics-http".into())
            .spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                            let mut req = [0u8; 2048];
                            let n = stream.read(&mut req).unwrap_or(0);
                            let line = std::str::from_utf8(&req[..n])
                                .unwrap_or("")
                                .lines()
                                .next()
                                .unwrap_or("");
                            let snap = snapshot.lock().unwrap().clone();
                            let (status, ctype, body) = if line.starts_with("GET /metrics ") {
                                (
                                    "200 OK",
                                    "text/plain; version=0.0.4; charset=utf-8",
                                    snap.to_prometheus_text(),
                                )
                            } else if line.starts_with("GET /metrics.json ") {
                                (
                                    "200 OK",
                                    "application/json",
                                    serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into()),
                                )
                            } else {
                                ("404 Not Found", "text/plain; charset=utf-8", "not found\n".into())
                            };
                            let resp = format!(
                                "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("failed to spawn metrics thread: {e}"))?;
        Ok((local_addr, handle))
    }

    pub(super) fn run() -> Result<(), String> {
        let args = parse_args()?;
        let preset = Net::from_slug(&args.preset)
            .ok_or_else(|| format!("unknown preset `{}`", args.preset))?
            .dedicated();

        let (cert_der, key_der, pin) = if args.dev_loopback_cert {
            loopback_test_credentials()
        } else if let (Some(cp), Some(kp)) = (&args.cert_der, &args.key_der) {
            let c = std::fs::read(cp).map_err(|e| format!("failed reading --cert-der: {e}"))?;
            let k = std::fs::read(kp).map_err(|e| format!("failed reading --key-der: {e}"))?;
            let hex = engine_core::digest::sha256_hex(&c);
            let p = CertSha256Pin::from_hex(&hex).map_err(|e| e.to_string())?;
            (c, k, p)
        } else {
            return Err(
                "supply --cert-der & --key-der (or --dev-loopback-cert for localhost dev)".into(),
            );
        };

        let quic = QuicServerAdapter::bind(QuicServerConfig {
            bind_addr: args.bind.clone(),
            cert_der,
            key_der,
            max_peers: preset.max_players.max(2),
            max_datagram_bytes: MAX_DATAGRAM_BYTES,
        })
        .map_err(|e| format!("QUIC server bind failed: {e}"))?;

        let quic_addr = quic.local_addr().to_string();
        let (ws_fallback_opt, ws_fallback_addr_str) = if let Some(ws_bind) = &args.ws_fallback_bind
        {
            let ws = WsServerAdapter::bind(WsServerConfig {
                bind_addr: ws_bind.clone(),
                max_peers: preset.max_players.max(2),
                allow_non_loopback: args.allow_non_loopback_ws_fallback,
                behind_tls_proxy: args.allow_non_loopback_ws_fallback,
            })
            .map_err(|e| format!("WebSocket fallback bind failed: {e}"))?;
            let addr = ws.local_addr().to_string();
            (Some(ws), Some(addr))
        } else {
            (None, None)
        };
        let mut transport = MultiTransportAdapter::new(quic, ws_fallback_opt);

        let invite = PinnedInviteCode {
            addr: quic_addr.clone(),
            server_name: "localhost".into(),
            cert_pin: pin,
        };
        let mut host = DedicatedServerHost::new("patina-dedicated-server", preset);
        let shared_metrics = Arc::new(Mutex::new(host.metrics_snapshot(&transport)));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let mut metrics_addr_str: Option<String> = None;
        let mut metrics_handle = None;
        if let Some(mbind) = &args.metrics_bind {
            let (maddr, handle) = spawn_metrics_http_server(
                mbind,
                args.allow_non_loopback_metrics,
                Arc::clone(&shared_metrics),
                Arc::clone(&stop_flag),
            )?;
            metrics_addr_str = Some(maddr.to_string());
            metrics_handle = Some(handle);
        }

        // Emit structured machine-readable startup line and flush stdout immediately.
        let ready = json!({
            "event": "patina_dedicated_ready",
            "quic_addr": quic_addr,
            "ws_fallback_addr": ws_fallback_addr_str,
            "invite_uri": invite.format_uri(),
            "short_fingerprint": invite.short_fingerprint(),
            "metrics_addr": metrics_addr_str,
            "alpn": String::from_utf8_lossy(PATINA_QUIC_ALPN),
        });
        println!("{ready}");
        let _ = std::io::stdout().flush();

        // Wait up to 3 seconds for an initial peer in bounded `--max-ticks` runs so the exported
        // replay journal starts cleanly with connected players in `initial_entities`.
        if args.max_ticks > 0 {
            let wait_deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < wait_deadline {
                host.accept_pending_connections(&mut transport, 0);
                let snap = host.metrics_snapshot(&transport);
                let has_peer = snap.active_peers > 0;
                *shared_metrics.lock().unwrap() = snap;
                if has_peer {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        let tick_ms = 1000u64 / u64::from(host.preset.sim_tick_hz.max(1));
        let start = Instant::now();
        let mut tick = 0u64;
        loop {
            tick = tick.saturating_add(1);
            let now_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            host.step(&mut transport, now_ms);
            *shared_metrics.lock().unwrap() = host.metrics_snapshot(&transport);

            if args.max_ticks > 0 && tick >= args.max_ticks {
                break;
            }
            std::thread::sleep(Duration::from_millis(tick_ms));
        }

        if let Some(replay_path) = &args.export_replay {
            let json_str = host
                .journal
                .to_json_string()
                .map_err(|e| format!("failed serializing replay journal: {e}"))?;
            std::fs::write(replay_path, json_str)
                .map_err(|e| format!("failed writing replay journal: {e}"))?;
        }

        stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = metrics_handle {
            let _ = h.join();
        }
        Ok(())
    }
}
