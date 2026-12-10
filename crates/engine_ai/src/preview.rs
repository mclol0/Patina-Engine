//! Deterministic Town Day sampling shared by Studio's Inspector and headless authoring clients.
use crate::{
    Brain, Fact, InspectorFrame,
    town::{GUARD, RESIDENT, TownDay},
};
use engine_nav::Cell;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A full 120-second simulated day at the fixture's 30 Hz fixed step.
pub const MAX_TOWN_TICKS: u32 = 3600;
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TownRole {
    #[default]
    Guard,
    Resident,
}
impl TownRole {
    pub fn actor(self) -> u64 {
        match self {
            Self::Guard => GUARD,
            Self::Resident => RESIDENT,
        }
    }
}
#[derive(Debug, Serialize)]
pub struct TownInspection {
    pub tick: u32,
    pub minute: u16,
    pub raining: bool,
    pub position: Cell,
    pub frame: InspectorFrame,
}
#[derive(Clone, Default, Debug, Serialize)]
pub struct TownActivity {
    pub action_ticks: BTreeMap<String, u32>,
    pub action_changes: u32,
    pub moving_ticks: u32,
    pub rain_ticks: u32,
    /// All schedule durations, including time spent pursuing higher-priority weather or perception tasks.
    pub schedule_ticks: BTreeMap<String, u32>,
    /// First 128 action transitions, including transitions to or from no action.
    pub events: Vec<ActionEvent>,
    pub events_omitted: u32,
    pub stuck: MovementStalls,
}
#[derive(Debug, Clone, Serialize)]
pub struct ActionEvent {
    pub tick: u32,
    pub minute: u16,
    pub action: Option<String>,
    pub position: Cell,
}
#[derive(Clone, Default, Debug, Serialize)]
pub struct MovementStalls {
    pub episodes: u32,
    pub first_start_tick: Option<u32>,
    pub longest_wait_ticks: u32,
    #[serde(skip)]
    waiting: u32,
}
impl MovementStalls {
    /// One second with an outstanding destination and no translation is a stuck episode.
    fn sample(&mut self, tick: u32, moved: bool, arrived_or_idle: bool) {
        if moved || arrived_or_idle {
            self.waiting = 0;
            return;
        }
        self.waiting += 1;
        self.longest_wait_ticks = self.longest_wait_ticks.max(self.waiting);
        if self.waiting == 30 {
            self.episodes += 1;
            self.first_start_tick.get_or_insert(tick - 29);
        }
    }
}

/// Retains the compiled simulation while playing forward. Rewinding replays the same authored
/// input from tick zero, including its clock, obstruction geometry, weather and RNG seeds.
pub struct TownReplay {
    role: TownRole,
    brain: Option<Brain>,
    town: TownDay,
    activity: TownActivity,
    last_action: Option<String>,
}
impl TownReplay {
    pub fn new(role: TownRole, brain: Option<Brain>) -> Result<Self, String> {
        let town = Self::start(role, brain.as_ref())?;
        Ok(Self {
            role,
            brain,
            town,
            activity: Default::default(),
            last_action: None,
        })
    }
    fn start(role: TownRole, brain: Option<&Brain>) -> Result<TownDay, String> {
        match brain {
            Some(brain) => TownDay::with_brain(role.actor(), brain.clone()),
            None => TownDay::new(),
        }
    }
    pub fn activity(&self) -> &TownActivity {
        &self.activity
    }
    pub fn seek(&mut self, tick: u32) -> Result<TownInspection, String> {
        if !(1..=MAX_TOWN_TICKS).contains(&tick) {
            return Err(format!("tick must be in 1..={MAX_TOWN_TICKS}"));
        }
        if u64::from(tick) < self.town.tick() {
            self.town = Self::start(self.role, self.brain.as_ref())?;
            self.activity = Default::default();
            self.last_action = None;
        }
        let actor = self.role.actor();
        while self.town.tick() < u64::from(tick) {
            let previous = self.town.pixel(actor);
            self.town.step()?;
            let at = self.town.tick() as u32; // bounded by MAX_TOWN_TICKS
            let position = self.town.pixel(actor).ok_or("missing town actor")?;
            let moved = previous != Some(position);
            self.activity.rain_ticks += u32::from(self.town.raining());
            self.activity.moving_ticks += u32::from(moved);
            self.activity.stuck.sample(
                at,
                moved,
                self.town
                    .movement_destination(actor)
                    .is_none_or(|p| p == position),
            );
            let state = self.town.brain_state(actor).ok_or("missing town brain")?;
            if let Some(Fact::Text(schedule)) = state.board().get("schedule")
                && !schedule.is_empty()
            {
                *self
                    .activity
                    .schedule_ticks
                    .entry(schedule.clone())
                    .or_default() += 1;
            }
            let decision = state.last_decision().ok_or("missing town decision")?;
            let action = decision.last_action.as_deref();
            if let Some(action) = action {
                *self.activity.action_ticks.entry(action.into()).or_default() += 1;
            }
            if action != self.last_action.as_deref() {
                self.activity.action_changes += 1;
                self.last_action = action.map(str::to_owned);
                if self.activity.events.len() < 128 {
                    self.activity.events.push(ActionEvent {
                        tick: at,
                        minute: self.town.minute(),
                        action: self.last_action.clone(),
                        position,
                    });
                } else {
                    self.activity.events_omitted += 1;
                }
            }
        }
        Ok(TownInspection {
            tick,
            minute: self.town.minute(),
            raining: self.town.raining(),
            position: self.town.pixel(actor).ok_or("missing town actor")?,
            frame: self.town.inspect(actor).ok_or("missing town decision")?,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stalled_motion_requires_an_unreached_destination_for_one_second() {
        let mut stalls = MovementStalls::default();
        for tick in 1..=60 {
            stalls.sample(tick, false, true);
        }
        for tick in 61..=94 {
            stalls.sample(tick, false, false);
        }
        assert_eq!(stalls.episodes, 1);
        assert_eq!(stalls.longest_wait_ticks, 34);
        assert_eq!(stalls.first_start_tick, Some(61));
        stalls.sample(95, true, false);
        for tick in 96..=125 {
            stalls.sample(tick, false, false);
        }
        assert_eq!(stalls.episodes, 2);
    }
    #[test]
    fn inspector_rewind_replays_exact_decisions_and_movement() {
        let mut replay = TownReplay::new(TownRole::Guard, None).unwrap();
        let a = serde_json::to_value(replay.seek(90).unwrap()).unwrap();
        assert_eq!(
            a["frame"]["recent"].as_array().unwrap().last().unwrap()["last_action"],
            "search"
        );
        replay.seek(225).unwrap();
        let back = serde_json::to_value(replay.seek(90).unwrap()).unwrap();
        assert_eq!(back, a);
        assert!(replay.seek(MAX_TOWN_TICKS + 1).is_err());
    }
}
