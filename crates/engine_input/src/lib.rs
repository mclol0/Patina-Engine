#![forbid(unsafe_code)]
//! Cross-device input state, action mapping with JSON rebinding, active-device detection
//! (`KeyboardMouse`, `Gamepad`, `Touch`), and mobile virtual D-pad / touch button helpers.

use std::collections::{HashMap, HashSet};

use engine_core::{App, EventReader, Events, Plugin, Resources, Stage};
pub use engine_platform::gesture::{
    FirstUserGestureEvent, UserGestureUnlock, register_gesture_unlock_callback,
};
use engine_platform::{RawInputEvent, TouchPhaseKind};
use glam::Vec2;
use serde::{Deserialize, Serialize};
pub use winit::event::MouseButton;
pub use winit::keyboard::KeyCode;

/// Last-used physical input device category so UI prompts can dynamically swap icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ActiveInputDevice {
    /// Keyboard or mouse was used most recently.
    #[default]
    KeyboardMouse,
    /// Hardware controller / Steam Deck controls were used most recently.
    Gamepad,
    /// Touchscreen was used most recently.
    Touch,
}

/// Abstract cross-platform gamepad buttons (mapped from `gilrs` on native and Standard Gamepad layout on web).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GamepadButtonKind {
    /// Bottom face button (A / Cross).
    South,
    /// Right face button (B / Circle).
    East,
    /// Left face button (X / Square).
    West,
    /// Top face button (Y / Triangle).
    North,
    /// Left shoulder bumper (L1 / LB).
    LeftShoulder,
    /// Right shoulder bumper (R1 / RB).
    RightShoulder,
    /// Back / Select / View.
    Select,
    /// Start / Options / Menu.
    Start,
    /// D-Pad Up.
    DPadUp,
    /// D-Pad Down.
    DPadDown,
    /// D-Pad Left.
    DPadLeft,
    /// D-Pad Right.
    DPadRight,
}

/// Serializable binding source mapped to a named game action (e.g. `"move_up"`, `"confirm"`, `"cancel"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InputBinding {
    /// Physical keyboard key name (using `Debug` representation of `KeyCode`, e.g. `"KeyW"`, `"ArrowUp"`).
    Key(String),
    /// Standard gamepad button.
    Gamepad(GamepadButtonKind),
    /// Mouse button (`"Left"`, `"Right"`, `"Middle"`).
    Mouse(String),
    /// Virtual on-screen touch button identifier (e.g. `"dpad_up"`, `"btn_a"`).
    TouchButton(String),
}

impl InputBinding {
    /// Creates a key binding from `winit::keyboard::KeyCode`.
    pub fn key(code: KeyCode) -> Self {
        Self::Key(format!("{code:?}"))
    }
}

/// Action mapping table binding game-defined string action names to one or more `InputBinding`s.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ActionMap {
    bindings: HashMap<String, Vec<InputBinding>>,
}

impl ActionMap {
    /// Creates an empty `ActionMap`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a sensible default handheld/RPG navigation map (`up`, `down`, `left`, `right`, `confirm`, `cancel`, `menu`).
    pub fn default_navigation() -> Self {
        let mut map = Self::new();
        map.bind_all(
            "up",
            [
                InputBinding::key(KeyCode::KeyW),
                InputBinding::key(KeyCode::ArrowUp),
                InputBinding::Gamepad(GamepadButtonKind::DPadUp),
                InputBinding::TouchButton("dpad_up".into()),
            ],
        );
        map.bind_all(
            "down",
            [
                InputBinding::key(KeyCode::KeyS),
                InputBinding::key(KeyCode::ArrowDown),
                InputBinding::Gamepad(GamepadButtonKind::DPadDown),
                InputBinding::TouchButton("dpad_down".into()),
            ],
        );
        map.bind_all(
            "left",
            [
                InputBinding::key(KeyCode::KeyA),
                InputBinding::key(KeyCode::ArrowLeft),
                InputBinding::Gamepad(GamepadButtonKind::DPadLeft),
                InputBinding::TouchButton("dpad_left".into()),
            ],
        );
        map.bind_all(
            "right",
            [
                InputBinding::key(KeyCode::KeyD),
                InputBinding::key(KeyCode::ArrowRight),
                InputBinding::Gamepad(GamepadButtonKind::DPadRight),
                InputBinding::TouchButton("dpad_right".into()),
            ],
        );
        map.bind_all(
            "confirm",
            [
                InputBinding::key(KeyCode::KeyZ),
                InputBinding::key(KeyCode::Enter),
                InputBinding::key(KeyCode::Space),
                InputBinding::Gamepad(GamepadButtonKind::South),
                InputBinding::TouchButton("btn_confirm".into()),
            ],
        );
        map.bind_all(
            "cancel",
            [
                InputBinding::key(KeyCode::KeyX),
                InputBinding::key(KeyCode::Escape),
                InputBinding::key(KeyCode::Backspace),
                InputBinding::Gamepad(GamepadButtonKind::East),
                InputBinding::TouchButton("btn_cancel".into()),
            ],
        );
        map.bind_all(
            "menu",
            [
                InputBinding::key(KeyCode::Tab),
                InputBinding::Gamepad(GamepadButtonKind::Start),
                InputBinding::TouchButton("btn_menu".into()),
            ],
        );
        map
    }

    /// Replaces all bindings for `action`.
    pub fn bind_all(
        &mut self,
        action: impl Into<String>,
        bindings: impl IntoIterator<Item = InputBinding>,
    ) {
        self.bindings
            .insert(action.into(), bindings.into_iter().collect());
    }

    /// Adds a single binding to `action` without removing existing bindings.
    pub fn add_binding(&mut self, action: impl Into<String>, binding: InputBinding) {
        let list = self.bindings.entry(action.into()).or_default();
        if !list.contains(&binding) {
            list.push(binding);
        }
    }

    /// Replaces a specific slot or rebinds `action` at runtime.
    pub fn rebind(&mut self, action: &str, new_bindings: Vec<InputBinding>) {
        self.bindings.insert(action.to_owned(), new_bindings);
    }

    /// Serializes this `ActionMap` to JSON for saving in `LocalStorage`.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Restores an `ActionMap` from JSON.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Returns the bindings registered for `action`.
    pub fn bindings_for(&self, action: &str) -> &[InputBinding] {
        self.bindings.get(action).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// Configurable virtual touch D-pad and touch action regions for mobile browsers.
#[derive(Debug, Clone, Default)]
pub struct VirtualTouchControls {
    /// Whether virtual touch controls are enabled.
    pub enabled: bool,
    /// Center of the virtual D-pad in physical pixels, if active.
    pub dpad_center: Vec2,
    /// Dead-zone radius in physical pixels.
    pub dpad_deadzone: f32,
    /// Outer radius of the virtual D-pad in physical pixels.
    pub dpad_radius: f32,
    /// Named circular touch buttons `(button_id, center_px, radius_px)`.
    pub buttons: Vec<(String, Vec2, f32)>,
    /// Optional tap-to-move destination recorded when touching outside virtual controls.
    pub last_world_tap_px: Option<Vec2>,
}

/// Per-frame aggregated input state stored in `Resources`.
#[derive(Debug, Default)]
pub struct InputState {
    held_bindings: HashSet<InputBinding>,
    just_pressed_bindings: HashSet<InputBinding>,
    just_released_bindings: HashSet<InputBinding>,
    cursor_position: Vec2,
    scroll_delta: Vec2,
    left_stick: Vec2,
    active_touches: HashMap<u64, Vec2>,
    active_device: ActiveInputDevice,
}

impl InputState {
    /// Returns `true` while any binding for `action` is held down.
    pub fn action_pressed(&self, map: &ActionMap, action: &str) -> bool {
        map.bindings_for(action)
            .iter()
            .any(|b| self.held_bindings.contains(b))
    }

    /// Returns `true` on the exact frame an action transitions from released to pressed.
    pub fn action_just_pressed(&self, map: &ActionMap, action: &str) -> bool {
        map.bindings_for(action)
            .iter()
            .any(|b| self.just_pressed_bindings.contains(b))
    }

    /// Returns `true` on the exact frame an action transitions from pressed to released.
    pub fn action_just_released(&self, map: &ActionMap, action: &str) -> bool {
        map.bindings_for(action)
            .iter()
            .any(|b| self.just_released_bindings.contains(b))
    }

    /// Computes a digital/analog 2D movement vector in `[-1.0, 1.0]^2` from `"left"`, `"right"`, `"up"`, `"down"`
    /// combined with the gamepad left stick.
    pub fn movement_axis(&self, map: &ActionMap) -> Vec2 {
        let mut v = Vec2::ZERO;
        if self.action_pressed(map, "left") {
            v.x -= 1.0;
        }
        if self.action_pressed(map, "right") {
            v.x += 1.0;
        }
        if self.action_pressed(map, "up") {
            v.y -= 1.0;
        }
        if self.action_pressed(map, "down") {
            v.y += 1.0;
        }
        if v == Vec2::ZERO && self.left_stick.length_squared() > 0.04 {
            v = self.left_stick;
        }
        v.clamp_length_max(1.0)
    }

    /// Returns `true` if physical `key` is currently held.
    pub fn key_pressed(&self, key: KeyCode) -> bool {
        self.held_bindings.contains(&InputBinding::key(key))
    }

    /// Returns `true` if physical `key` was pressed this frame.
    pub fn key_just_pressed(&self, key: KeyCode) -> bool {
        self.just_pressed_bindings.contains(&InputBinding::key(key))
    }

    /// Current cursor position in physical window pixels.
    pub fn cursor_position(&self) -> Vec2 {
        self.cursor_position
    }

    /// Mouse wheel delta accumulated this frame.
    pub fn scroll_delta(&self) -> Vec2 {
        self.scroll_delta
    }

    /// Most recently used input device (`KeyboardMouse`, `Gamepad`, or `Touch`).
    pub fn active_device(&self) -> ActiveInputDevice {
        self.active_device
    }

    /// Programmatically injects a binding state transition (used by `@codex` headless bot tests and virtual touch buttons).
    pub fn set_binding_state(
        &mut self,
        binding: InputBinding,
        pressed: bool,
        device: ActiveInputDevice,
    ) {
        self.active_device = device;
        if pressed {
            if self.held_bindings.insert(binding.clone()) {
                self.just_pressed_bindings.insert(binding);
            }
        } else if self.held_bindings.remove(&binding) {
            self.just_released_bindings.insert(binding);
        }
    }

    /// Clears single-frame edge sets at the start of `PreUpdate`.
    pub fn begin_frame(&mut self) {
        self.just_pressed_bindings.clear();
        self.just_released_bindings.clear();
        self.scroll_delta = Vec2::ZERO;
    }
}

/// Plugin registering `InputState`, `ActionMap`, `VirtualTouchControls`, and native/web gamepad polling.
#[derive(Debug, Default)]
pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(InputState::default());
        app.insert_resource(ActionMap::default_navigation());
        app.insert_resource(VirtualTouchControls::default());

        let mut reader = EventReader::<RawInputEvent>::default();
        #[cfg(not(target_arch = "wasm32"))]
        let mut gilrs_opt = gilrs::Gilrs::new().ok();

        app.add_system(Stage::PreUpdate, move |_world, res: &mut Resources| {
            let raw_events: Vec<RawInputEvent> = res
                .events::<Events<RawInputEvent>>()
                .into_iter()
                .flat_map(|_| std::iter::empty::<RawInputEvent>())
                .collect();
            let _ = raw_events;

            let collected: Vec<RawInputEvent> =
                if let Some(bus) = res.get::<Events<RawInputEvent>>() {
                    reader.read(bus).cloned().collect()
                } else {
                    Vec::new()
                };

            let touch_cfg = res
                .get::<VirtualTouchControls>()
                .cloned()
                .unwrap_or_default();
            let mut world_tap: Option<Vec2> = None;

            if let Some(input) = res.get_mut::<InputState>() {
                input.begin_frame();

                for ev in collected {
                    match ev {
                        RawInputEvent::Key {
                            key,
                            pressed,
                            repeat,
                        } => {
                            if !repeat {
                                input.set_binding_state(
                                    InputBinding::key(key),
                                    pressed,
                                    ActiveInputDevice::KeyboardMouse,
                                );
                            }
                        }
                        RawInputEvent::MouseButton { button, pressed } => {
                            let name = format!("{button:?}");
                            input.set_binding_state(
                                InputBinding::Mouse(name),
                                pressed,
                                ActiveInputDevice::KeyboardMouse,
                            );
                        }
                        RawInputEvent::CursorMoved { position } => {
                            input.cursor_position = position;
                        }
                        RawInputEvent::MouseWheel { delta } => {
                            input.scroll_delta += delta;
                        }
                        RawInputEvent::Touch {
                            id,
                            phase,
                            position,
                        } => {
                            input.active_device = ActiveInputDevice::Touch;
                            input.cursor_position = position;
                            match phase {
                                TouchPhaseKind::Started | TouchPhaseKind::Moved => {
                                    input.active_touches.insert(id, position);
                                    if matches!(phase, TouchPhaseKind::Started)
                                        && !hit_virtual_controls(&touch_cfg, position)
                                    {
                                        world_tap = Some(position);
                                    }
                                }
                                TouchPhaseKind::Ended | TouchPhaseKind::Cancelled => {
                                    input.active_touches.remove(&id);
                                }
                            }
                        }
                    }
                }

                if touch_cfg.enabled {
                    evaluate_virtual_touch_controls(input, &touch_cfg);
                }

                #[cfg(not(target_arch = "wasm32"))]
                if let Some(gilrs) = gilrs_opt.as_mut() {
                    poll_native_gamepads(input, gilrs);
                }

                #[cfg(target_arch = "wasm32")]
                poll_web_gamepads(input);
            }

            if let Some(tap) = world_tap
                && let Some(vc) = res.get_mut::<VirtualTouchControls>()
            {
                vc.last_world_tap_px = Some(tap);
            }
        });
    }
}

fn hit_virtual_controls(cfg: &VirtualTouchControls, pos: Vec2) -> bool {
    if !cfg.enabled {
        return false;
    }
    if cfg.dpad_radius > 0.0 && pos.distance(cfg.dpad_center) <= cfg.dpad_radius {
        return true;
    }
    cfg.buttons
        .iter()
        .any(|(_id, center, r)| pos.distance(*center) <= *r)
}

fn evaluate_virtual_touch_controls(input: &mut InputState, cfg: &VirtualTouchControls) {
    let mut dpad_up = false;
    let mut dpad_down = false;
    let mut dpad_left = false;
    let mut dpad_right = false;

    for &pos in input.active_touches.values() {
        if cfg.dpad_radius > 0.0 {
            let delta = pos - cfg.dpad_center;
            let dist = delta.length();
            if dist >= cfg.dpad_deadzone.max(6.0) && dist <= cfg.dpad_radius * 1.35 {
                if delta.x.abs() > delta.y.abs() * 0.5 {
                    if delta.x < 0.0 {
                        dpad_left = true;
                    } else {
                        dpad_right = true;
                    }
                }
                if delta.y.abs() > delta.x.abs() * 0.5 {
                    if delta.y < 0.0 {
                        dpad_up = true;
                    } else {
                        dpad_down = true;
                    }
                }
            }
        }
    }

    for (name, active) in [
        ("dpad_up", dpad_up),
        ("dpad_down", dpad_down),
        ("dpad_left", dpad_left),
        ("dpad_right", dpad_right),
    ] {
        let b = InputBinding::TouchButton(name.to_owned());
        if active {
            if input.held_bindings.insert(b.clone()) {
                input.just_pressed_bindings.insert(b);
            }
        } else if input.held_bindings.remove(&b) {
            input.just_released_bindings.insert(b);
        }
    }

    for (btn_id, center, radius) in &cfg.buttons {
        let hit = input
            .active_touches
            .values()
            .any(|p| p.distance(*center) <= *radius);
        let b = InputBinding::TouchButton(btn_id.clone());
        if hit {
            if input.held_bindings.insert(b.clone()) {
                input.just_pressed_bindings.insert(b);
            }
        } else if input.held_bindings.remove(&b) {
            input.just_released_bindings.insert(b);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn poll_native_gamepads(input: &mut InputState, gilrs: &mut gilrs::Gilrs) {
    use gilrs::{Axis, Button, EventType};

    while let Some(gilrs::Event { event, .. }) = gilrs.next_event() {
        let map_btn = |b: Button| -> Option<GamepadButtonKind> {
            match b {
                Button::South => Some(GamepadButtonKind::South),
                Button::East => Some(GamepadButtonKind::East),
                Button::West => Some(GamepadButtonKind::West),
                Button::North => Some(GamepadButtonKind::North),
                Button::LeftTrigger => Some(GamepadButtonKind::LeftShoulder),
                Button::RightTrigger => Some(GamepadButtonKind::RightShoulder),
                Button::Select => Some(GamepadButtonKind::Select),
                Button::Start => Some(GamepadButtonKind::Start),
                Button::DPadUp => Some(GamepadButtonKind::DPadUp),
                Button::DPadDown => Some(GamepadButtonKind::DPadDown),
                Button::DPadLeft => Some(GamepadButtonKind::DPadLeft),
                Button::DPadRight => Some(GamepadButtonKind::DPadRight),
                _ => None,
            }
        };

        match event {
            EventType::ButtonPressed(btn, _) => {
                if let Some(kind) = map_btn(btn) {
                    input.set_binding_state(
                        InputBinding::Gamepad(kind),
                        true,
                        ActiveInputDevice::Gamepad,
                    );
                }
            }
            EventType::ButtonReleased(btn, _) => {
                if let Some(kind) = map_btn(btn) {
                    input.set_binding_state(
                        InputBinding::Gamepad(kind),
                        false,
                        ActiveInputDevice::Gamepad,
                    );
                }
            }
            EventType::AxisChanged(Axis::LeftStickX, val, _) => {
                if val.abs() > 0.2 {
                    input.active_device = ActiveInputDevice::Gamepad;
                }
                input.left_stick.x = val;
            }
            EventType::AxisChanged(Axis::LeftStickY, val, _) => {
                if val.abs() > 0.2 {
                    input.active_device = ActiveInputDevice::Gamepad;
                }
                // Invert Y so up is negative screen-Y matching 2D top-down pixel coordinates.
                input.left_stick.y = -val;
            }
            _ => {}
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn poll_web_gamepads(input: &mut InputState) {
    use wasm_bindgen::JsCast;

    let Some(win) = web_sys::window() else {
        return;
    };
    let Ok(pads) = win.navigator().get_gamepads() else {
        return;
    };

    const STANDARD_MAP: [(u32, GamepadButtonKind); 12] = [
        (0, GamepadButtonKind::South),
        (1, GamepadButtonKind::East),
        (2, GamepadButtonKind::West),
        (3, GamepadButtonKind::North),
        (4, GamepadButtonKind::LeftShoulder),
        (5, GamepadButtonKind::RightShoulder),
        (8, GamepadButtonKind::Select),
        (9, GamepadButtonKind::Start),
        (12, GamepadButtonKind::DPadUp),
        (13, GamepadButtonKind::DPadDown),
        (14, GamepadButtonKind::DPadLeft),
        (15, GamepadButtonKind::DPadRight),
    ];

    for idx in 0..pads.length() {
        let val = pads.get(idx);
        if val.is_null() || val.is_undefined() {
            continue;
        }
        let Ok(pad) = val.dyn_into::<web_sys::Gamepad>() else {
            continue;
        };
        if !pad.connected() {
            continue;
        }

        let buttons = pad.buttons();
        for (btn_idx, kind) in STANDARD_MAP {
            if btn_idx < buttons.length()
                && let Ok(btn) = buttons.get(btn_idx).dyn_into::<web_sys::GamepadButton>()
            {
                let pressed = btn.pressed();
                let binding = InputBinding::Gamepad(kind);
                let was_held = input.held_bindings.contains(&binding);
                if pressed != was_held {
                    input.set_binding_state(binding, pressed, ActiveInputDevice::Gamepad);
                }
            }
        }

        let axes = pad.axes();
        if axes.length() >= 2 {
            let ax = axes.get(0).as_f64().unwrap_or(0.0) as f32;
            let ay = axes.get(1).as_f64().unwrap_or(0.0) as f32;
            if ax.abs() > 0.2 || ay.abs() > 0.2 {
                input.active_device = ActiveInputDevice::Gamepad;
            }
            input.left_stick = Vec2::new(ax, ay);
        }
        break;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_map_rebind_and_device_tracking_work() {
        let mut map = ActionMap::default_navigation();
        let mut state = InputState::default();

        state.set_binding_state(
            InputBinding::key(KeyCode::KeyW),
            true,
            ActiveInputDevice::KeyboardMouse,
        );
        assert!(state.action_pressed(&map, "up"));
        assert!(state.action_just_pressed(&map, "up"));
        assert_eq!(state.movement_axis(&map), Vec2::new(0.0, -1.0));

        state.begin_frame();
        assert!(state.action_pressed(&map, "up"));
        assert!(!state.action_just_pressed(&map, "up"));

        // Rebind "confirm" to Gamepad North and verify JSON roundtrip
        map.rebind(
            "confirm",
            vec![InputBinding::Gamepad(GamepadButtonKind::North)],
        );
        let json = map.to_json().unwrap();
        let restored = ActionMap::from_json(&json).unwrap();

        state.set_binding_state(
            InputBinding::Gamepad(GamepadButtonKind::North),
            true,
            ActiveInputDevice::Gamepad,
        );
        assert!(state.action_just_pressed(&restored, "confirm"));
        assert_eq!(state.active_device(), ActiveInputDevice::Gamepad);
    }
}
