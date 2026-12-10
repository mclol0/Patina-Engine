//! Physical input collection and finite-duration motor output. Unsupported actuators are silent.
use super::{LocalPlayers, PadState, PlayerFrame};
use crate::{ControllerFamily, InputState};
use engine_core::{Resources, Time};
use glam::Vec2;
use std::collections::BTreeMap;
use web_time::{Duration, Instant};

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

const WATCHDOG_MS: u32 = 160;
const REFRESH: Duration = Duration::from_millis(90);
#[derive(Default)]
pub(crate) struct Output {
    sent: BTreeMap<u32, ([u16; 2], Instant)>,
    #[cfg(not(target_arch = "wasm32"))]
    effects: BTreeMap<u32, gilrs::ff::Effect>,
}
impl Output {
    // Quantize each motor to its physical range. Only send changes or renew an active watchdog.
    fn commands(&mut self, now: Instant, wanted: BTreeMap<u32, [u16; 2]>) -> Vec<(u32, [u16; 2])> {
        let mut changes = Vec::new();
        self.sent.retain(|id, _| {
            if wanted.contains_key(id) {
                true
            } else {
                changes.push((*id, [0; 2]));
                false
            }
        });
        for (id, v) in wanted {
            if self
                .sent
                .get(&id)
                .is_none_or(|(last, time)| *last != v || now.duration_since(*time) >= REFRESH)
            {
                self.sent.insert(id, (v, now));
                changes.push((id, v));
            }
        }
        changes
    }
}

pub(crate) fn poll(
    res: &mut Resources,
    out: &mut Output,
    suspended: bool,
    #[cfg(not(target_arch = "wasm32"))] mut gilrs: Option<&mut gilrs::Gilrs>,
) {
    let Some(mut players) = res.remove::<LocalPlayers>() else {
        return;
    };
    let tick = res.get::<Time>().map_or(0, Time::fixed_tick_count);
    #[cfg(not(target_arch = "wasm32"))]
    let pads = gilrs.as_deref().map(native::collect).unwrap_or_default();
    #[cfg(target_arch = "wasm32")]
    let pads = web::collect();
    let mut wanted = BTreeMap::new();
    if suspended {
        players.held_start = pads
            .iter()
            .filter(|p| p.buttons.contains(&crate::GamepadButtonKind::Start))
            .map(|p| p.id)
            .collect();
        for (i, s) in players.slots.iter_mut().enumerate() {
            s.frame = PlayerFrame::default();
            s.pressed.clear();
            s.released.clear();
            players.haptics.stop(i);
        }
    } else if let Some(input) = res.get::<InputState>() {
        players.sample(input, &pads);
        let levels = players.haptics.levels(
            tick,
            std::array::from_fn(|i| players.slots[i].settings.rumble),
        );
        for (slot, v) in players.slots.iter().zip(levels) {
            let q = v.map(|v| (v * f32::from(u16::MAX)).round() as u16);
            if let Some(id) = slot.controller()
                && q != [0, 0]
            {
                wanted.insert(id, q);
            }
        }
    }
    for (id, levels) in out.commands(Instant::now(), wanted) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(g) = gilrs.as_deref_mut() {
            native::send(g, &mut out.effects, id, levels);
        }
        #[cfg(target_arch = "wasm32")]
        web::send(id, levels);
    }
    res.insert(players);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actuator_deduplicates_refreshes_and_stops_once() {
        let mut output = Output::default();
        let now = Instant::now();
        assert!(output.commands(now, BTreeMap::new()).is_empty());
        let motor = BTreeMap::from([(2, [400, 900])]);
        assert_eq!(output.commands(now, motor.clone()), [(2, [400, 900])]);
        assert!(output.commands(now + REFRESH / 2, motor.clone()).is_empty());
        assert_eq!(output.commands(now + REFRESH, motor), [(2, [400, 900])]);
        assert_eq!(
            output.commands(now + REFRESH, BTreeMap::new()),
            [(2, [0, 0])]
        );
        assert!(output.commands(now + REFRESH, BTreeMap::new()).is_empty());
    }
}
