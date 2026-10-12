//! Runtime face-button swap; tick independently of HID report arrivals.
use crate::{
    gamepad::{Button, State},
    protocol::Input,
    remap::Profile,
};
const COMBO: u16 = Button::LeftStick.mask() | Button::RightStick.mask();

#[derive(Clone, Copy)]
enum Gesture {
    Idle,
    Holding { since_ms: u64 },
    Latched,
}

pub struct MappingToggle {
    base: Profile,
    state: State,
    swapped: bool,
    gesture: Gesture,
}
impl MappingToggle {
    pub const fn new(base: Profile) -> Self {
        Self {
            base,
            state: State::NEUTRAL,
            swapped: false,
            gesture: Gesture::Idle,
        }
    }
    pub fn restore(&mut self, swapped: bool) {
        self.swapped = swapped;
        self.disconnect();
    }
    pub fn disconnect(&mut self) {
        self.state = State::NEUTRAL;
        self.gesture = Gesture::Idle;
    }
    pub fn update(&mut self, state: State, now_ms: u64) -> (Input, Option<bool>) {
        self.state = state;
        self.tick(now_ms)
    }
    /// Returns a mode-change event once, even when the controller sends no new reports.
    pub fn tick(&mut self, now_ms: u64) -> (Input, Option<bool>) {
        let held = self.state.buttons & COMBO;
        let mut changed = None;
        self.gesture = match (held, self.gesture) {
            (0, _) => Gesture::Idle,
            (_, Gesture::Latched) => Gesture::Latched,
            (COMBO, Gesture::Holding { since_ms }) if now_ms.saturating_sub(since_ms) >= 2000 => {
                self.swapped = !self.swapped;
                changed = Some(self.swapped);
                Gesture::Latched
            }
            (COMBO, Gesture::Holding { since_ms }) => Gesture::Holding { since_ms },
            (COMBO, Gesture::Idle) => Gesture::Holding { since_ms: now_ms },
            _ => Gesture::Idle,
        };
        // Neutral while performing the shortcut, including partial release after activation.
        if held == COMBO || matches!(self.gesture, Gesture::Latched) {
            return (Input::NEUTRAL, changed);
        }
        let mut profile = self.base;
        if self.swapped {
            profile.buttons.swap(Button::A as usize, Button::B as usize);
            profile.buttons.swap(Button::X as usize, Button::Y as usize);
        }
        (profile.apply(self.state), changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::button;
    const HOLD: State = State {
        buttons: COMBO,
        ..State::NEUTRAL
    };
    #[test]
    fn timed_toggle_without_notifications_and_release_latch() {
        let mut mapping = MappingToggle::new(Profile::LABELS);
        assert_eq!(mapping.update(HOLD, 10), (Input::NEUTRAL, None));
        assert_eq!(mapping.tick(2009).1, None);
        assert_eq!(mapping.tick(2010).1, Some(true));
        assert_eq!(mapping.tick(10000).1, None);
        mapping.update(
            State {
                buttons: Button::LeftStick.mask(),
                ..HOLD
            },
            10001,
        );
        assert_eq!(mapping.update(HOLD, 10002).1, None);
        assert_eq!(mapping.tick(14000).1, None);
        mapping.update(State::NEUTRAL, 14001);
        for (source, target) in [
            (Button::A, button::B),
            (Button::B, button::A),
            (Button::X, button::Y),
            (Button::Y, button::X),
        ] {
            assert_eq!(
                mapping
                    .update(
                        State {
                            buttons: source.mask(),
                            ..State::NEUTRAL
                        },
                        14002
                    )
                    .0
                    .buttons,
                target
            );
        }
        mapping.update(HOLD, 15000);
        assert_eq!(mapping.tick(17000).1, Some(false));
    }
    #[test]
    fn short_press_and_disconnect_cancel_hold_but_preserve_mode() {
        let mut mapping = MappingToggle::new(Profile::LABELS);
        mapping.update(HOLD, 0);
        mapping.update(State::NEUTRAL, 1999);
        assert_eq!(mapping.tick(2000).1, None);
        mapping.update(HOLD, 3000);
        mapping.disconnect();
        assert_eq!(mapping.tick(6000), (Input::NEUTRAL, None));
        mapping.update(HOLD, 7000);
        assert_eq!(mapping.tick(9000).1, Some(true));
        mapping.disconnect();
        assert_eq!(
            mapping
                .update(
                    State {
                        buttons: Button::A.mask(),
                        ..State::NEUTRAL
                    },
                    10000
                )
                .0
                .buttons,
            button::B
        );
    }
    #[test]
    fn restore_mode_starts_with_neutral_and_no_pending_gesture() {
        let mut mapping = MappingToggle::new(Profile::LABELS);
        mapping.update(HOLD, 0);
        mapping.restore(true);
        assert_eq!(mapping.tick(3000), (Input::NEUTRAL, None));
        assert_eq!(
            mapping
                .update(
                    State {
                        buttons: Button::A.mask(),
                        ..State::NEUTRAL
                    },
                    3001
                )
                .0
                .buttons,
            button::B
        );
    }
}
