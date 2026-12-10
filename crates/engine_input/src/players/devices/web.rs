use super::*;
use wasm_bindgen::{JsCast, JsValue};

fn profile(name: &str) -> String {
    let hash = name.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("web-{hash:016x}")
}
pub(super) fn collect() -> Vec<PadState> {
    let Some(pads) = web_sys::window().and_then(|w| w.navigator().get_gamepads().ok()) else {
        return Vec::new();
    };
    pads.iter()
        .filter_map(|p| p.dyn_into::<web_sys::Gamepad>().ok())
        .filter(|p| p.connected())
        .map(|p| {
            let buttons = p.buttons();
            let axes = p.axes();
            let name = p.id();
            PadState {
                id: p.index(),
                fingerprint: profile(&name),
                family: ControllerFamily::classify(&name, None),
                buttons: crate::STANDARD_MAP
                    .iter()
                    .filter_map(|(i, k)| {
                        buttons
                            .get(*i)
                            .dyn_into::<web_sys::GamepadButton>()
                            .ok()
                            .filter(|b| b.pressed())
                            .map(|_| *k)
                    })
                    .collect(),
                stick: Vec2::new(
                    axes.get(0).as_f64().unwrap_or_default() as f32,
                    axes.get(1).as_f64().unwrap_or_default() as f32,
                ),
            }
        })
        .collect()
}
// Browser support varies independently of standard Gamepad input. A tab may lose permission
// between snapshot and output. A finite pulse also stops if a suspended tab cannot poll.
pub(super) fn send(id: u32, levels: [u16; 2]) {
    use js_sys::{Function, Object, Promise, Reflect};
    let Some(pads) = web_sys::window().and_then(|w| w.navigator().get_gamepads().ok()) else {
        return;
    };
    let pad = pads.get(id);
    let Ok(actuator) = Reflect::get(&pad, &"vibrationActuator".into()) else {
        return;
    };
    if actuator.is_null() || actuator.is_undefined() {
        return;
    }
    let method = if levels == [0, 0] {
        "reset"
    } else {
        "playEffect"
    };
    let Some(call) = Reflect::get(&actuator, &method.into())
        .ok()
        .and_then(|v| v.dyn_into::<Function>().ok())
    else {
        return;
    };
    let result = if method == "reset" {
        call.call0(&actuator)
    } else {
        let options = Object::new();
        for (name, value) in [
            ("duration", f64::from(WATCHDOG_MS)),
            ("strongMagnitude", f64::from(levels[0]) / 65535.),
            ("weakMagnitude", f64::from(levels[1]) / 65535.),
        ] {
            if Reflect::set(&options, &name.into(), &JsValue::from_f64(value)).is_err() {
                return;
            }
        }
        call.call2(&actuator, &"dual-rumble".into(), &options)
    };
    if let Ok(value) = result
        && let Ok(completion) = value.dyn_into::<Promise>()
    {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = wasm_bindgen_futures::JsFuture::from(completion).await;
        });
    }
}
