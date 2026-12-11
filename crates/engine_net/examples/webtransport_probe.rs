#![forbid(unsafe_code)]
//! The browser half of the WebTransport check: exposes Patina's real [`WebTransportAdapter`] to
//! page JavaScript so `tools/net_verify/webtransport_live.mjs` can drive it in each browser.
//!
//! Built as a `cdylib` for `wasm32-unknown-unknown` and passed through `wasm-bindgen --target web`.
//! On other targets it is empty.

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod probe {
    use engine_net::{
        CertSha256Pin, Lane, PeerId, TransportAdapter, TransportEvent, WebTransportAdapter,
        WebTransportConfig,
    };
    use js_sys::{Array, Object, Reflect, Uint8Array};
    use wasm_bindgen::prelude::*;

    fn set(target: &Object, key: &str, value: &JsValue) {
        let _ = Reflect::set(target, &JsValue::from_str(key), value);
    }

    /// One adapter, driven by page JavaScript.
    #[wasm_bindgen]
    pub struct WtProbe {
        adapter: WebTransportAdapter,
    }

    #[wasm_bindgen]
    impl WtProbe {
        /// Open a session to `url`, trusting the certificate with SHA-256 `pin_hex`.
        #[wasm_bindgen(constructor)]
        pub fn new(url: String, pin_hex: String) -> Result<WtProbe, JsValue> {
            let pin =
                CertSha256Pin::from_hex(&pin_hex).map_err(|e| JsValue::from_str(&e.to_string()))?;
            let adapter = WebTransportAdapter::connect(WebTransportConfig {
                url,
                cert_pins: vec![pin],
                ..WebTransportConfig::default()
            })
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
            Ok(WtProbe { adapter })
        }

        /// Send `payload` on lane `lane` (0..=3) to the server.
        pub fn send(&mut self, lane: u8, payload: &[u8]) -> Result<(), JsValue> {
            let lane = Lane::from_wire(lane).ok_or_else(|| JsValue::from_str("unknown lane"))?;
            self.adapter
                .send(PeerId(1), lane, payload)
                .map_err(|e| JsValue::from_str(&e.to_string()))
        }

        /// Drain transport events as `{kind, lane?, payload?, detail?}` objects.
        pub fn poll(&mut self) -> Array {
            let mut events = Vec::new();
            self.adapter.poll(0, &mut events);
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

        /// Close the session from the browser side.
        pub fn disconnect(&mut self) {
            self.adapter.disconnect(PeerId(1), "closed by the page");
        }

        /// Transport statistics as JSON.
        pub fn stats(&self) -> String {
            let s = self.adapter.stats();
            format!(
                "{{\"packets_sent\":{},\"packets_received\":{},\"bytes_sent\":{},\"bytes_received\":{}}}",
                s.packets_sent, s.packets_received, s.bytes_sent, s.bytes_received
            )
        }
    }
}
