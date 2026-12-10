//! Player-local settings shared by game options, retained UI, and fixed-step game systems.
use super::{Input, Request};
use crate::{UiSettings, UiTree};
use engine_core::{EffectPreferences, LocalStorage, Resources, StorageError, Time, ViewportConfig};
use serde::{Deserialize, Serialize};

const KEY: &str = "accessibility.v1";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PressMode {
    #[default]
    Hold,
    Toggle,
}

/// For actions such as sprint or aim. Call `reset` on focus loss or when changing players.
#[derive(Default, Debug)]
pub struct HeldAction(bool);
impl HeldAction {
    pub fn update(&mut self, mode: PressMode, pressed: bool, just_pressed: bool) -> bool {
        self.0 = match mode {
            PressMode::Hold => pressed,
            PressMode::Toggle => self.0 ^ just_pressed,
        };
        self.0
    }
    pub fn reset(&mut self) {
        self.0 = false;
    }
}

/// The absence of a reduced-motion override follows the host preference.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct PlayerPreferences {
    pub text_scale: u8,
    pub reduced_motion: Option<bool>,
    pub effects: EffectPreferences,
    pub high_contrast: bool,
    pub press_mode: PressMode,
    pub repeat_delay_ms: u16,
    pub repeat_interval_ms: u16,
    /// Automatically move focus, so the player can use only their mapped Confirm control.
    pub scan_interval_ms: Option<u16>,
    /// Percent of real time accumulated by fixed game systems, preserving a constant step.
    pub game_speed_percent: u8,
    /// Maximum turn toward a game-supplied valid target as a fraction of angular error.
    pub aim_assist_percent: u8,
}
impl Default for PlayerPreferences {
    fn default() -> Self {
        Self {
            text_scale: 1,
            reduced_motion: None,
            effects: Default::default(),
            high_contrast: false,
            press_mode: PressMode::Hold,
            repeat_delay_ms: 350,
            repeat_interval_ms: 120,
            scan_interval_ms: None,
            game_speed_percent: 100,
            aim_assist_percent: 0,
        }
    }
}
impl PlayerPreferences {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=8).contains(&self.text_scale)
            || !(50..=4000).contains(&self.repeat_delay_ms)
            || !(50..=2000).contains(&self.repeat_interval_ms)
            || self
                .scan_interval_ms
                .is_some_and(|v| !(250..=10000).contains(&v))
            || !(25..=100).contains(&self.game_speed_percent)
            || self.aim_assist_percent > 100
        {
            return Err("accessibility preference outside its supported range".into());
        }
        Ok(())
    }
    pub fn load(store: &LocalStorage) -> Result<Option<Self>, String> {
        let prefs = store.get::<Self>(KEY).map_err(|e| e.to_string())?;
        if let Some(ref p) = prefs {
            p.validate()?
        }
        Ok(prefs)
    }
    pub fn store(&self, store: &mut LocalStorage) -> Result<(), StorageError> {
        self.validate().map_err(StorageError::Io)?;
        store.set(KEY, self)
    }
    pub fn apply(&self, res: &mut Resources) -> Result<(), String> {
        self.validate()?;
        let motion = self
            .reduced_motion
            .or_else(engine_platform::prefers_reduced_motion)
            .unwrap_or_default();
        let ui = res.get_or_insert_default::<UiSettings>();
        ui.high_contrast = self.high_contrast;
        ui.text_scale = u32::from(self.text_scale);
        ui.reduced_motion = motion;
        ui.flash = self.effects.flash;
        ui.pulse = self.effects.pulse;
        ui.repeat_delay = f32::from(self.repeat_delay_ms) / 1000.;
        ui.repeat_interval = f32::from(self.repeat_interval_ms) / 1000.;
        if let Some(v) = res.get_mut::<ViewportConfig>() {
            v.reduced_motion = motion;
        }
        if let Some(t) = res.get_mut::<Time>() {
            t.set_fixed_speed_percent(self.game_speed_percent)?;
        }
        if let Some(mut theme) = res.remove::<crate::UiTheme>() {
            if let Some(menu) = res.get::<super::menu::MenuSession>() {
                menu.apply_palette_for(&mut theme, self.high_contrast);
            }
            res.insert(theme);
        }
        res.insert(self.effects);
        res.insert(self.clone());
        Ok(())
    }
    /// Both directions are in game/world coordinates. The game selects a visible target.
    pub fn assisted_aim(&self, raw: glam::Vec2, target: glam::Vec2) -> glam::Vec2 {
        let (Some(raw), Some(target)) = (raw.try_normalize(), target.try_normalize()) else {
            return raw;
        };
        let amount = f32::from(self.aim_assist_percent.min(100)) / 100.;
        raw.rotate(glam::Vec2::from_angle(raw.angle_to(target) * amount))
    }
}

#[derive(Debug, Default)]
pub(crate) struct SwitchScan(f32);
impl SwitchScan {
    pub(crate) fn update(&mut self, interval: Option<u16>, dt: f32, tree: &mut UiTree) {
        let (Some(interval), Some(id)) = (interval, tree.focused()) else {
            self.0 = 0.;
            return;
        };
        let seconds = f32::from(interval.max(250)) / 1000.;
        self.0 += dt.max(0.);
        if self.0 >= seconds {
            self.0 %= seconds;
            tree.accessible_action(Request {
                id: id.access_id(),
                input: Input::FocusNext,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn settings_survive_reload_apply_to_a_real_clock_and_allow_one_press_to_toggle() {
        let mut store = LocalStorage::in_memory("prefs");
        let prefs = PlayerPreferences {
            text_scale: 2,
            reduced_motion: Some(true),
            game_speed_percent: 50,
            aim_assist_percent: 50,
            scan_interval_ms: Some(500),
            press_mode: PressMode::Toggle,
            ..Default::default()
        };
        prefs.store(&mut store).unwrap();
        let loaded = PlayerPreferences::load(&store).unwrap().unwrap();
        let mut res = Resources::default();
        res.insert(Time::new(10.));
        loaded.apply(&mut res).unwrap();
        assert!(res.get::<UiSettings>().unwrap().reduced_motion);
        let clock = res.get_mut::<Time>().unwrap();
        clock.advance_by(Duration::from_millis(200));
        assert!(clock.consume_fixed_step());
        assert!(!clock.consume_fixed_step());
        assert_eq!(clock.delta(), Duration::from_millis(200));
        let aim = loaded.assisted_aim(glam::Vec2::X, glam::Vec2::Y);
        assert!((aim.x - aim.y).abs() < 1e-6);
        let mut state = HeldAction::default();
        assert!(state.update(loaded.press_mode, true, true));
        assert!(state.update(loaded.press_mode, false, false));
        assert!(!state.update(loaded.press_mode, true, true));
        assert!(
            PlayerPreferences {
                text_scale: 0,
                ..loaded
            }
            .store(&mut store)
            .is_err()
        );
    }
}
