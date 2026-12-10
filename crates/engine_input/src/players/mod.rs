//! Four local player slots. Session device indices are ephemeral; only device family/profile
//! and player mappings are persisted. Two identical pads require explicit pairing if ambiguous.
use super::{ActionMap, ControllerFamily, GamepadButtonKind, InputBinding, InputState};
use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
mod devices;
pub mod haptics;
pub(crate) use devices::{Output, poll};
pub const MAX_PLAYERS: usize = 4;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Assignment {
    Keyboard,
    Controller(String),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerSettings {
    pub assignment: Option<Assignment>,
    pub actions: ActionMap,
    pub deadzone: f32,
    pub exponent: f32,
    pub rumble: f32,
}
impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            assignment: None,
            actions: ActionMap::default_navigation(),
            deadzone: 0.2,
            exponent: 1.,
            rumble: 1.,
        }
    }
}
/// Snapshot of a physical pad. Input collection and recorded/test devices use the same entry point.
#[derive(Clone, Debug)]
pub struct PadState {
    pub id: u32,
    pub fingerprint: String,
    pub family: ControllerFamily,
    pub buttons: Vec<GamepadButtonKind>,
    pub stick: Vec2,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerFrame {
    pub actions: BTreeSet<String>,
    pub movement: [i16; 2],
}
#[derive(Clone, Debug, Default)]
pub struct PlayerSlot {
    pub settings: PlayerSettings,
    pub frame: PlayerFrame,
    pub pressed: BTreeSet<String>,
    pub released: BTreeSet<String>,
    pub family: ControllerFamily,
    device: Option<u32>,
    keyboard: bool,
}
impl PlayerSlot {
    /// Show the assigned player's rebound binding using this controller's glyph family.
    pub fn prompt_for(&self, action: &str) -> Option<crate::ActionPrompt<'_>> {
        let device = if self.keyboard {
            crate::ActiveInputDevice::KeyboardMouse
        } else if self.device.is_some() {
            crate::ActiveInputDevice::Gamepad
        } else {
            return None;
        };
        self.settings
            .actions
            .prompt_for(action, device, self.family)
    }
    fn waiting_for(&self, fingerprint: &str) -> bool {
        self.device.is_none()
            && matches!(&self.settings.assignment,Some(Assignment::Controller(id)) if id==fingerprint)
    }
    pub fn connected(&self) -> bool {
        self.device.is_some() || self.keyboard
    }
    pub fn controller(&self) -> Option<u32> {
        self.device
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingEvent {
    Joined(usize),
    Disconnected(usize),
    Reconnected(usize),
    Left(usize),
}
#[derive(Default)]
pub struct LocalPlayers {
    pub slots: [PlayerSlot; MAX_PLAYERS],
    events: Vec<PairingEvent>,
    held_start: BTreeSet<u32>,
    pub haptics: haptics::Haptics,
}
fn axis(stick: Vec2, deadzone: f32, exp: f32) -> Vec2 {
    if !stick.is_finite() {
        return Vec2::ZERO;
    }
    let d = if deadzone.is_finite() {
        deadzone.clamp(0., 0.95)
    } else {
        0.2
    };
    let exp = if exp.is_finite() {
        exp.clamp(0.2, 5.)
    } else {
        1.
    };
    let len = stick.length().min(1.);
    if len <= d {
        return Vec2::ZERO;
    }
    stick.normalize_or_zero() * ((len - d) / (1. - d)).powf(exp)
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickWindow {
    latest: Option<u64>,
}
impl TickWindow {
    pub fn mark(&mut self, tick: u64) {
        self.latest = Some(tick)
    }
    /// Same exact inclusive window for jump buffering and coyote time.
    pub fn available(self, tick: u64, window: u32) -> bool {
        self.latest.is_some_and(|t| {
            tick.checked_sub(t)
                .is_some_and(|age| age <= u64::from(window))
        })
    }
    pub fn consume(&mut self, tick: u64, window: u32) -> bool {
        let active = self.available(tick, window);
        if active {
            self.latest = None
        }
        active
    }
}
impl LocalPlayers {
    pub fn drain_events(&mut self) -> impl Iterator<Item = PairingEvent> + '_ {
        self.events.drain(..)
    }
    fn publish(&mut self, event: PairingEvent) {
        if self.events.len() == 64 {
            self.events.remove(0);
        }
        self.events.push(event)
    }
    pub fn join_keyboard(&mut self) -> Option<usize> {
        if let Some(i) = self.slots.iter().position(|s| s.keyboard) {
            return Some(i);
        }
        let i = self
            .slots
            .iter()
            .position(|s| s.settings.assignment == Some(Assignment::Keyboard))
            .or_else(|| self.empty())?;
        self.slots[i].settings.assignment = Some(Assignment::Keyboard);
        self.slots[i].keyboard = true;
        self.publish(PairingEvent::Joined(i));
        Some(i)
    }
    pub fn leave(&mut self, i: usize) {
        if let Some(s) = self.slots.get_mut(i)
            && s.settings.assignment.take().is_some()
        {
            s.keyboard = false;
            s.device = None;
            s.released = std::mem::take(&mut s.frame.actions);
            s.frame.movement = [0; 2];
            s.pressed.clear();
            self.haptics.stop(i);
            self.publish(PairingEvent::Left(i));
        }
    }
    fn empty(&self) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.settings.assignment.is_none())
    }
    pub fn settings(&self) -> [PlayerSettings; MAX_PLAYERS] {
        std::array::from_fn(|i| self.slots[i].settings.clone())
    }
    /// Persist profile assignments and remaps across runs. Hardware session indices stay transient.
    pub fn save(
        &self,
        store: &mut engine_core::LocalStorage,
    ) -> Result<(), engine_core::StorageError> {
        store.set("local-players.v1", &self.settings())
    }
    pub fn load(&mut self, store: &engine_core::LocalStorage) -> Result<(), String> {
        if let Some(settings) = store.get("local-players.v1").map_err(|e| e.to_string())? {
            self.restore(settings)?
        }
        Ok(())
    }
    pub fn restore(&mut self, settings: [PlayerSettings; MAX_PLAYERS]) -> Result<(), String> {
        let mut keyboards = 0;
        for s in &settings {
            if s.assignment == Some(Assignment::Keyboard) {
                keyboards += 1
            }
            if matches!(&s.assignment,Some(Assignment::Controller(id)) if id.is_empty()||id.len()>128)
                || !s.deadzone.is_finite()
                || !(0.0..=0.95).contains(&s.deadzone)
                || !s.exponent.is_finite()
                || !(0.2..=5.).contains(&s.exponent)
                || keyboards > 1
                || !s.rumble.is_finite()
                || !(0.0..=1.0).contains(&s.rumble)
            {
                return Err("invalid saved device assignment or haptic intensity".into());
            }
        }
        *self = Self::default();
        for (slot, s) in self.slots.iter_mut().zip(settings) {
            slot.keyboard = s.assignment == Some(Assignment::Keyboard);
            slot.settings = s;
        }
        Ok(())
    }
    /// Sample each physical device once. Existing assignments win. Start pairs a new pad.
    pub fn sample(&mut self, keyboard: &InputState, pads: &[PadState]) {
        let mut available: BTreeMap<_, _> = pads
            .iter()
            .filter(|p| !p.fingerprint.is_empty() && p.fingerprint.len() <= 128)
            .map(|p| (p.id, p))
            .collect();
        for i in 0..MAX_PLAYERS {
            if let Some(id) = self.slots[i].device {
                let matches = available.get(&id).is_some_and(|p| {
                    self.slots[i].settings.assignment
                        == Some(Assignment::Controller(p.fingerprint.clone()))
                });
                if matches {
                    available.remove(&id);
                } else {
                    self.slots[i].device = None;
                    self.haptics.stop(i);
                    self.publish(PairingEvent::Disconnected(i));
                }
            }
        }
        let free = available.values().copied().collect::<Vec<_>>();
        let mut candidates = BTreeMap::<&str, usize>::new();
        for p in &free {
            *candidates.entry(&p.fingerprint).or_default() += 1;
        }
        for p in free {
            let saved: Vec<_> = self
                .slots
                .iter()
                .enumerate()
                .filter_map(|(index, slot)| slot.waiting_for(&p.fingerprint).then_some(index))
                .collect();
            let start =
                p.buttons.contains(&GamepadButtonKind::Start) && !self.held_start.contains(&p.id);
            let unique = candidates.get(p.fingerprint.as_str()) == Some(&1);
            let i = if saved.len() == 1 && unique {
                Some(saved[0])
            } else if start {
                saved.first().copied().or_else(|| self.empty())
            } else {
                None
            };
            if let Some(i) = i {
                let back = self.slots[i].settings.assignment.is_some();
                self.slots[i].settings.assignment =
                    Some(Assignment::Controller(p.fingerprint.clone()));
                self.slots[i].device = Some(p.id);
                self.publish(if back {
                    PairingEvent::Reconnected(i)
                } else {
                    PairingEvent::Joined(i)
                });
            }
        }
        self.held_start = pads
            .iter()
            .filter(|p| p.buttons.contains(&GamepadButtonKind::Start))
            .map(|p| p.id)
            .collect();
        for s in &mut self.slots {
            let pad = s.device.and_then(|id| pads.iter().find(|p| p.id == id));
            if let Some(p) = pad {
                s.family = p.family
            }
            let mut next = BTreeSet::new();
            for (name, binds) in &s.settings.actions.bindings {
                if binds.iter().any(|b| match b {
                    InputBinding::Gamepad(button) => {
                        pad.is_some_and(|p| p.buttons.contains(button))
                    }
                    _ => s.keyboard && keyboard.held_bindings.contains(b),
                }) {
                    next.insert(name.clone());
                }
            }
            s.pressed = next.difference(&s.frame.actions).cloned().collect();
            s.released = s.frame.actions.difference(&next).cloned().collect();
            let digital = Vec2::new(
                f32::from(next.contains("right")) - f32::from(next.contains("left")),
                f32::from(next.contains("down")) - f32::from(next.contains("up")),
            );
            let movement = if digital != Vec2::ZERO {
                digital.normalize()
            } else {
                pad.map_or(Vec2::ZERO, |p| {
                    axis(p.stick, s.settings.deadzone, s.settings.exponent)
                })
            };
            s.frame = PlayerFrame {
                actions: next,
                movement: movement.to_array().map(|v| (v * 32767.).round() as i16),
            };
        }
    }
}

#[cfg(test)]
mod tests;
