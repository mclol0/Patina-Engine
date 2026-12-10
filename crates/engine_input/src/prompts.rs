//! Presentation of remappable actions across keyboard, touch and different controllers.
use crate::{ActionMap, ActiveInputDevice, GamepadButtonKind, InputBinding, InputState};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ControllerFamily {
    SteamDeck,
    Xbox,
    PlayStation,
    #[default]
    Generic,
}
impl ControllerFamily {
    /// Uses the native driver name or Web Gamepad ID. Unknown controllers keep neutral labels.
    pub fn classify(name: &str, vendor: Option<u16>) -> Self {
        let name = name.to_ascii_lowercase();
        if name.contains("steam deck")
            || name.contains("steamdeck")
            || name.contains("steam virtual gamepad") && name.contains("deck")
        {
            Self::SteamDeck
        } else if vendor == Some(0x054c)
            || [
                "dualsense",
                "dualshock",
                "dual shock",
                "playstation",
                "vendor: 054c",
            ]
            .iter()
            .any(|s| name.contains(s))
            || name.starts_with("054c-")
        {
            Self::PlayStation
        } else if vendor == Some(0x045e)
            || ["xbox", "x-box", "xinput", "vendor: 045e"]
                .iter()
                .any(|s| name.contains(s))
            || name.starts_with("045e-")
        {
            Self::Xbox
        } else {
            Self::Generic
        }
    }

    /// Display text for a standard-layout binding. Games can key their icon atlas by this
    /// family and the original button independent of system language.
    pub fn label(self, button: GamepadButtonKind) -> &'static str {
        use GamepadButtonKind::*;
        let index = match button {
            South => 0,
            East => 1,
            West => 2,
            North => 3,
            LeftShoulder => 4,
            RightShoulder => 5,
            Select => 6,
            Start => 7,
            DPadUp => return "D-pad Up",
            DPadDown => return "D-pad Down",
            DPadLeft => return "D-pad Left",
            DPadRight => return "D-pad Right",
        };
        (match self {
            Self::Xbox => ["A", "B", "X", "Y", "LB", "RB", "View", "Menu"],
            Self::SteamDeck => ["A", "B", "X", "Y", "L1", "R1", "View", "Menu"],
            Self::PlayStation => [
                "Cross", "Circle", "Square", "Triangle", "L1", "R1", "Share", "Options",
            ],
            Self::Generic => [
                "South",
                "East",
                "West",
                "North",
                "Left shoulder",
                "Right shoulder",
                "Select",
                "Start",
            ],
        })[index]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionPrompt<'a> {
    Key(&'a str),
    Mouse(&'a str),
    Touch(&'a str),
    Controller(ControllerFamily, GamepadButtonKind),
}

impl InputState {
    /// Set a presentation-only lock for a handheld or kiosk and clear it with `None`.
    /// Touch and mouse input still reach gameplay and the UI while prompts stay on the controller.
    pub fn lock_controller_prompts(&mut self, family: Option<ControllerFamily>) {
        self.prompt_lock = family;
    }
    pub fn controller_family(&self) -> ControllerFamily {
        self.controller_family
    }
    pub fn prompt_for<'a>(&self, map: &'a ActionMap, action: &str) -> Option<ActionPrompt<'a>> {
        let device = if self.prompt_lock.is_some() {
            ActiveInputDevice::Gamepad
        } else {
            self.active_device
        };
        let family = self.prompt_lock.unwrap_or(self.controller_family);
        map.prompt_for(action, device, family)
    }
}
impl ActionMap {
    pub(crate) fn prompt_for(
        &self,
        action: &str,
        device: ActiveInputDevice,
        family: ControllerFamily,
    ) -> Option<ActionPrompt<'_>> {
        self.bindings_for(action)
            .iter()
            .find_map(|b| match (b, device) {
                (InputBinding::Key(k), ActiveInputDevice::KeyboardMouse) => {
                    Some(ActionPrompt::Key(k))
                }
                (InputBinding::Mouse(k), ActiveInputDevice::KeyboardMouse) => {
                    Some(ActionPrompt::Mouse(k))
                }
                (InputBinding::TouchButton(k), ActiveInputDevice::Touch) => {
                    Some(ActionPrompt::Touch(k))
                }
                (InputBinding::Gamepad(b), ActiveInputDevice::Gamepad) => {
                    Some(ActionPrompt::Controller(family, *b))
                }
                _ => None,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controller_classification_lock_and_rebound_button_follow_real_input() {
        use ControllerFamily::*;
        assert_eq!(
            ControllerFamily::classify("Valve Steam Deck", None),
            SteamDeck
        );
        assert_eq!(
            ControllerFamily::classify("Wireless Controller", Some(0x054c)),
            PlayStation
        );
        assert_eq!(
            ControllerFamily::classify(
                "Wireless (STANDARD GAMEPAD Vendor: 045e Product: 028e)",
                None
            ),
            Xbox
        );
        assert_eq!(
            ControllerFamily::classify("Standard Gamepad", None),
            Generic
        );
        let mut state = InputState::default();
        let mut actions = ActionMap::default_navigation();
        actions.rebind(
            "pick",
            vec![
                InputBinding::Gamepad(GamepadButtonKind::West),
                InputBinding::Mouse("Left".into()),
            ],
        );
        state.lock_controller_prompts(Some(SteamDeck));
        for device in [ActiveInputDevice::Touch, ActiveInputDevice::KeyboardMouse] {
            state.set_binding_state(InputBinding::Mouse("Left".into()), true, device);
            assert_eq!(state.active_device(), device);
            assert_eq!(
                state.prompt_for(&actions, "pick"),
                Some(ActionPrompt::Controller(SteamDeck, GamepadButtonKind::West))
            );
        }
        state.lock_controller_prompts(None);
        assert_eq!(
            state.prompt_for(&actions, "pick"),
            Some(ActionPrompt::Mouse("Left"))
        );
        assert_eq!(PlayStation.label(GamepadButtonKind::West), "Square");
        assert_eq!(SteamDeck.label(GamepadButtonKind::West), "X");
    }
}
