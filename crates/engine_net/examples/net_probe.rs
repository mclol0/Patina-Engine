#![forbid(unsafe_code)]
//! The browser half of the transport check: exposes Patina's real [`WebTransportAdapter`] and
//! [`WsFallbackAdapter`] to page JavaScript so `tools/net_verify/browser_transports.mjs` can drive
//! them in each browser.
//!
//! Built as a `cdylib` for `wasm32-unknown-unknown` and passed through `wasm-bindgen --target web`.
//! On other targets it is empty.

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod probe {
    use engine_net::{
        CertSha256Pin, Lane, PeerId, TransportAdapter, TransportEvent, WebTransportAdapter,
        WebTransportConfig, WsConfig, WsFallbackAdapter,
    };
    use js_sys::{Array, Object, Reflect, Uint8Array};
    use wasm_bindgen::prelude::*;

    fn set(target: &Object, key: &str, value: &JsValue) {
        let _ = Reflect::set(target, &JsValue::from_str(key), value);
    }

    fn to_js(error: impl std::fmt::Display) -> JsValue {
        JsValue::from_str(&error.to_string())
    }

    fn send(adapter: &mut dyn TransportAdapter, lane: u8, payload: &[u8]) -> Result<(), JsValue> {
        let lane = Lane::from_wire(lane).ok_or_else(|| to_js("unknown lane"))?;
        adapter.send(PeerId(1), lane, payload).map_err(to_js)
    }

    /// Drain transport events as `{kind, lane?, payload?, detail?}` objects.
    fn poll(adapter: &mut dyn TransportAdapter) -> Array {
        let mut events = Vec::new();
        adapter.poll(0, &mut events);
        let out = Array::new();
        for event in events {
            let entry = Object::new();
            match event {
                TransportEvent::Connected { remote_label, .. } => {
                    set(&entry, "kind", &"connected".into());
                    set(&entry, "detail", &remote_label.into());
                }
                TransportEvent::Disconnected { reason, .. } => {
                    set(&entry, "kind", &"disconnected".into());
                    set(&entry, "detail", &reason.into());
                }
                TransportEvent::Message { lane, payload, .. } => {
                    set(&entry, "kind", &"message".into());
                    set(&entry, "lane", &JsValue::from(lane.to_wire()));
                    set(
                        &entry,
                        "payload",
                        &Uint8Array::from(payload.as_slice()).into(),
                    );
                }
            }
            out.push(&entry);
        }
        out
    }

    fn stats(adapter: &dyn TransportAdapter) -> String {
        let s = adapter.stats();
        format!(
            "{{\"packets_sent\":{},\"packets_received\":{},\"bytes_sent\":{},\"bytes_received\":{},\"degraded\":{}}}",
            s.packets_sent, s.packets_received, s.bytes_sent, s.bytes_received, s.degraded
        )
    }

    /// Browser sessions and sockets still holding JavaScript objects; 0 once all are closed.
    #[wasm_bindgen]
    pub fn open_handles() -> u32 {
        let open = engine_net::webtransport_adapter::open_browser_sessions()
            .saturating_add(engine_net::open_browser_websockets());
        u32::try_from(open).unwrap_or(u32::MAX)
    }

    /// A WebTransport session, driven by page JavaScript.
    #[wasm_bindgen]
    pub struct WtProbe {
        adapter: WebTransportAdapter,
    }

    #[wasm_bindgen]
    impl WtProbe {
        /// Open a session to `url`, trusting the certificate with SHA-256 `pin_hex`.
        #[wasm_bindgen(constructor)]
        pub fn new(url: String, pin_hex: String) -> Result<WtProbe, JsValue> {
            let pin = CertSha256Pin::from_hex(&pin_hex).map_err(to_js)?;
            let adapter = WebTransportAdapter::connect(WebTransportConfig {
                url,
                cert_pins: vec![pin],
                ..WebTransportConfig::default()
            })
            .map_err(to_js)?;
            Ok(WtProbe { adapter })
        }

        /// Send `payload` on lane `lane` (0..=3) to the server.
        pub fn send(&mut self, lane: u8, payload: &[u8]) -> Result<(), JsValue> {
            send(&mut self.adapter, lane, payload)
        }

        pub fn poll(&mut self) -> Array {
            poll(&mut self.adapter)
        }

        /// Close the session from the page.
        pub fn disconnect(&mut self) {
            self.adapter.disconnect(PeerId(1), "closed by the page");
        }

        /// Transport statistics as JSON.
        pub fn stats(&self) -> String {
            stats(&self.adapter)
        }
    }

    /// A WebSocket fallback connection, driven by page JavaScript.
    #[wasm_bindgen]
    pub struct WsProbe {
        adapter: WsFallbackAdapter,
    }

    #[wasm_bindgen]
    impl WsProbe {
        /// Connect to `url` (`ws://` on loopback, `wss://` elsewhere) without reconnecting.
        #[wasm_bindgen(constructor)]
        pub fn new(url: String) -> WsProbe {
            WsProbe {
                adapter: WsFallbackAdapter::connect(
                    PeerId(1),
                    WsConfig {
                        url,
                        auto_reconnect: false,
                        ..WsConfig::default()
                    },
                ),
            }
        }

        pub fn send(&mut self, lane: u8, payload: &[u8]) -> Result<(), JsValue> {
            send(&mut self.adapter, lane, payload)
        }

        pub fn poll(&mut self) -> Array {
            poll(&mut self.adapter)
        }

        pub fn disconnect(&mut self) {
            self.adapter.disconnect(PeerId(1), "closed by the page");
        }

        pub fn stats(&self) -> String {
            stats(&self.adapter)
        }
    }
}
