//! Gamepad polling and mapping.

use gilrs::{Axis, Button, EventType, GamepadId, Gilrs};
use glam::Vec2;

use crate::window::Input;

const MOVE_CURVE: f32 = 1.0;
const LOOK_CURVE: f32 = 1.6;

pub struct Gamepad {
    gilrs: Option<Gilrs>,
    active: Option<GamepadId>,
}

#[derive(Default)]
pub struct Actions {
    pub switch_mode: bool,
    pub toggle_overlay: bool,
    pub toggle_mute: bool,
    pub speed: i32,
}

impl Gamepad {
    pub fn new() -> Self {
        let gilrs = match Gilrs::new() {
            Ok(gilrs) => Some(gilrs),
            Err(error) => {
                log::warn!("gamepad input is unavailable: {error}");
                None
            }
        };
        let active = gilrs
            .as_ref()
            .and_then(|gilrs| gilrs.gamepads().next().map(|(id, _)| id));
        Self { gilrs, active }
    }

    pub fn poll(&mut self, input: &mut Input, deadzone: f32, enabled: bool) -> Actions {
        input.pad = None;
        input.stick = Vec2::ZERO;
        input.look = Vec2::ZERO;
        input.lift = 0.0;
        input.roll = 0.0;
        input.day = 0.0;
        input.pad_jump = false;
        input.pad_focus = false;

        let mut actions = Actions::default();
        let Some(gilrs) = &mut self.gilrs else {
            return actions;
        };

        let mut active = self.active;
        while let Some(event) = gilrs.next_event() {
            match event.event {
                EventType::Connected => {
                    if active.is_none() {
                        active = Some(event.id);
                    }
                    if let Some(gamepad) = gilrs.connected_gamepad(event.id) {
                        log::info!("gamepad connected: {}", gamepad.name());
                    }
                }
                EventType::Disconnected => {
                    if active == Some(event.id) {
                        active = None;
                    }
                    log::info!("gamepad disconnected: {}", event.id);
                }
                EventType::ButtonPressed(button, _) => {
                    active = Some(event.id);
                    if enabled {
                        match button {
                            Button::East => actions.switch_mode = true,
                            Button::Start => actions.toggle_overlay = true,
                            Button::Select => actions.toggle_mute = true,
                            Button::DPadUp => actions.speed += 1,
                            Button::DPadDown => actions.speed -= 1,
                            _ => {}
                        }
                    }
                }
                EventType::ButtonReleased(_, _)
                | EventType::ButtonChanged(..)
                | EventType::AxisChanged(..) => active = Some(event.id),
                _ => {}
            }
        }

        if active.is_none() {
            active = gilrs.gamepads().next().map(|(id, _)| id);
        }
        self.active = active;
        let Some(gamepad) = active.and_then(|id| gilrs.connected_gamepad(id)) else {
            return actions;
        };
        input.pad = Some((gamepad.name().to_owned(), gamepad.power_info()));
        if !enabled {
            return actions;
        }

        let left = Vec2::new(
            gamepad.value(Axis::LeftStickX),
            gamepad.value(Axis::LeftStickY),
        );
        let right = Vec2::new(
            gamepad.value(Axis::RightStickX),
            gamepad.value(Axis::RightStickY),
        );
        input.stick = shape(left, deadzone, MOVE_CURVE);
        input.look = shape(right, deadzone, LOOK_CURVE);
        input.lift = value(&gamepad, Button::RightTrigger2) - value(&gamepad, Button::LeftTrigger2);
        input.roll = scalar(gamepad.is_pressed(Button::DPadLeft))
            - scalar(gamepad.is_pressed(Button::DPadRight));
        input.day = scalar(gamepad.is_pressed(Button::DPadRight))
            - scalar(gamepad.is_pressed(Button::DPadLeft));
        input.pad_jump = gamepad.is_pressed(Button::RightTrigger);
        input.pad_focus = gamepad.is_pressed(Button::RightThumb);

        actions
    }
}

fn shape(value: Vec2, deadzone: f32, curve: f32) -> Vec2 {
    let value = value.clamp_length_max(1.0);
    let length = value.length();
    let deadzone = deadzone.clamp(0.0, 0.9);
    if length <= deadzone {
        return Vec2::ZERO;
    }
    let magnitude = ((length - deadzone) / (1.0 - deadzone))
        .min(1.0)
        .powf(curve);
    value / length * magnitude
}

fn value(gamepad: &gilrs::Gamepad<'_>, button: Button) -> f32 {
    gamepad
        .button_data(button)
        .map(|x| x.value())
        .unwrap_or(0.0)
}

fn scalar(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_respects_deadzone() {
        assert_eq!(shape(Vec2::new(0.1, 0.0), 0.15, 1.0), Vec2::ZERO);
        assert!(shape(Vec2::new(0.2, 0.0), 0.15, 1.0).x > 0.0);
    }

    #[test]
    fn shape_reaches_full_deflection() {
        let value = shape(Vec2::new(1.0, 0.0), 0.15, 1.6);
        assert!((value - Vec2::X).length() < 1e-6);
    }
}
