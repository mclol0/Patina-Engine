use super::*;
use crate::GamepadButtonKind as K;
use gilrs::{
    Axis, Button, Gilrs,
    ff::{BaseEffect, BaseEffectType, Effect, EffectBuilder, Repeat, Replay, Ticks},
};

const BUTTONS: [(Button, K); 12] = [
    (Button::South, K::South),
    (Button::East, K::East),
    (Button::West, K::West),
    (Button::North, K::North),
    (Button::LeftTrigger, K::LeftShoulder),
    (Button::RightTrigger, K::RightShoulder),
    (Button::Select, K::Select),
    (Button::Start, K::Start),
    (Button::DPadUp, K::DPadUp),
    (Button::DPadDown, K::DPadDown),
    (Button::DPadLeft, K::DPadLeft),
    (Button::DPadRight, K::DPadRight),
];
pub(super) fn collect(g: &Gilrs) -> Vec<PadState> {
    g.gamepads()
        .filter_map(|(id, p)| {
            Some(PadState {
                id: usize::from(id).try_into().ok()?,
                fingerprint: format!(
                    "native-{:04x}-{:04x}-{:02x?}",
                    p.vendor_id().unwrap_or(0),
                    p.product_id().unwrap_or(0),
                    p.uuid()
                ),
                family: ControllerFamily::classify(p.name(), p.vendor_id()),
                buttons: BUTTONS
                    .iter()
                    .filter_map(|(b, k)| p.is_pressed(*b).then_some(*k))
                    .collect(),
                stick: Vec2::new(p.value(Axis::LeftStickX), -p.value(Axis::LeftStickY)),
            })
        })
        .collect()
}
pub(super) fn send(g: &mut Gilrs, effects: &mut BTreeMap<u32, Effect>, id: u32, levels: [u16; 2]) {
    if let Some(effect) = effects.remove(&id) {
        let _ = effect.stop();
    }
    if levels == [0, 0] {
        return;
    }
    let Some(device) = g
        .gamepads()
        .find(|(i, p)| usize::from(*i) == id as usize && p.is_ff_supported())
        .map(|(i, _)| i)
    else {
        return;
    };
    let duration = Ticks::from_ms(WATCHDOG_MS);
    let mut builder = EffectBuilder::new();
    for kind in [
        BaseEffectType::Strong {
            magnitude: levels[0],
        },
        BaseEffectType::Weak {
            magnitude: levels[1],
        },
    ] {
        builder.add_effect(BaseEffect {
            kind,
            scheduling: Replay {
                play_for: duration,
                ..Default::default()
            },
            ..Default::default()
        });
    }
    if let Ok(e) = builder
        .gamepads(&[device])
        .repeat(Repeat::For(duration))
        .finish(g)
        && e.play().is_ok()
    {
        effects.insert(id, e);
    }
}
