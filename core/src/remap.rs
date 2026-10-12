//! Stateless controller-to-3DS mapping. Many inputs can share a destination;
//! releasing one never releases another input that still holds that destination.
use crate::{
    gamepad::{Button, State},
    protocol::{Input, button},
};

#[derive(Clone, Copy, Debug)]
pub enum Stick {
    Left,
    Right,
    Disabled,
}
#[derive(Clone, Copy, Debug)]
pub struct AxisMapping {
    pub source: Stick,
    pub invert_x: bool,
    pub invert_y: bool,
}
impl AxisMapping {
    pub const fn new(source: Stick) -> Self {
        Self {
            source,
            invert_x: false,
            invert_y: false,
        }
    }
    fn apply(self, state: State, dead_zone: u16) -> [i16; 2] {
        let axes = match self.source {
            Stick::Left => state.left,
            Stick::Right => state.right,
            Stick::Disabled => [0; 2],
        };
        let mut result = axes.map(|axis| {
            let value = i32::from(axis).clamp(-32767, 32767);
            let zone = i32::from(dead_zone.min(32766));
            if value.abs() <= zone {
                0
            } else {
                (value.signum() * ((value.abs() - zone) * 32767 / (32767 - zone))) as i16
            }
        });
        if self.invert_x {
            result[0] = -result[0];
        }
        if self.invert_y {
            result[1] = -result[1];
        }
        result
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Profile {
    /// Index by `gamepad::Button as usize`. Zero disables; OR bits form chords.
    pub buttons: [u16; 16],
    pub triggers: [u16; 2],
    /// Threshold on normalized 0..65535 trigger travel; zero still requires movement.
    pub trigger_threshold: u16,
    pub circle: AxisMapping,
    pub cstick: AxisMapping,
    pub dead_zone: u16,
}
impl Profile {
    /// Xbox letters match 3DS letters. Guide=HOME; Share=Rosalina.
    pub const LABELS: Self = Self {
        buttons: [
            button::A,
            button::B,
            button::X,
            button::Y,
            button::L,
            button::R,
            button::SELECT,
            button::START,
            button::HOME,
            button::ROSALINA,
            0,
            0,
            button::UP,
            button::DOWN,
            button::LEFT,
            button::RIGHT,
        ],
        triggers: [button::ZL, button::ZR],
        trigger_threshold: 16384,
        circle: AxisMapping::new(Stick::Left),
        cstick: AxisMapping::new(Stick::Right),
        dead_zone: 1966,
    };
    /// Match Nintendo face-button positions: Xbox A→B, B→A, X→Y, Y→X.
    pub const POSITIONS: Self = Self {
        buttons: {
            let mut b = Self::LABELS.buttons;
            b[Button::A as usize] = button::B;
            b[Button::B as usize] = button::A;
            b[Button::X as usize] = button::Y;
            b[Button::Y as usize] = button::X;
            b
        },
        ..Self::LABELS
    };
    pub fn apply(self, state: State) -> Input {
        let mut buttons = 0;
        for (index, destination) in self.buttons.iter().enumerate() {
            if state.buttons & (1 << index) != 0 {
                buttons |= destination;
            }
        }
        for (value, destination) in state.triggers.into_iter().zip(self.triggers) {
            if value >= self.trigger_threshold.max(1) {
                buttons |= destination;
            }
        }
        Input {
            buttons,
            circle: self.circle.apply(state, self.dead_zone),
            cstick: self.cstick.apply(state, self.dead_zone),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn label_and_position_profiles() {
        for (source, label, position) in [
            (Button::A, button::A, button::B),
            (Button::B, button::B, button::A),
            (Button::X, button::X, button::Y),
            (Button::Y, button::Y, button::X),
        ] {
            let state = State {
                buttons: source.mask(),
                ..State::NEUTRAL
            };
            assert_eq!(Profile::LABELS.apply(state).buttons, label);
            assert_eq!(Profile::POSITIONS.apply(state).buttons, position);
        }
    }
    #[test]
    fn chords_overlap_and_release_without_stuck_keys() {
        let state = State {
            buttons: Button::Share.mask() | Button::Lb.mask(),
            ..State::NEUTRAL
        };
        assert_eq!(Profile::LABELS.apply(state).buttons, button::ROSALINA);
        assert_eq!(
            Profile::LABELS
                .apply(State {
                    buttons: Button::Lb.mask(),
                    ..state
                })
                .buttons,
            button::L
        );
        assert_eq!(Profile::LABELS.apply(State::NEUTRAL), Input::NEUTRAL);
        let mut custom = Profile::LABELS;
        custom.buttons[Button::Share as usize] = 0;
        custom.buttons[Button::LeftStick as usize] = button::A | button::B;
        assert_eq!(
            custom
                .apply(State {
                    buttons: Button::Share.mask() | Button::LeftStick.mask(),
                    ..State::NEUTRAL
                })
                .buttons,
            button::A | button::B
        );
    }
    #[test]
    fn analog_routing_and_trigger_configuration() {
        let mut custom = Profile::LABELS;
        custom.circle = AxisMapping {
            source: Stick::Right,
            invert_x: true,
            invert_y: false,
        };
        custom.cstick = AxisMapping::new(Stick::Disabled);
        custom.triggers = [button::L, 0];
        custom.trigger_threshold = 32768;
        let state = State {
            left: [32767; 2],
            right: [-32768, 100],
            triggers: [32767, 65535],
            ..State::NEUTRAL
        };
        let output = custom.apply(state);
        assert_eq!(output.circle, [32767, 0]);
        assert_eq!(output.cstick, [0, 0]);
        assert_eq!(output.buttons, 0);
        assert_eq!(
            custom
                .apply(State {
                    triggers: [32768, 0],
                    ..state
                })
                .buttons,
            button::L
        );
    }
}
