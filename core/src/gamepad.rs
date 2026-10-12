//! Controller state before any Nintendo mapping or dead zone.

/// Physical Xbox controls. These bit positions are internal, not HID usages
/// and not Nintendo button bits. Triggers stay analog in `State::triggers`.
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub enum Button {
    A,
    B,
    X,
    Y,
    Lb,
    Rb,
    View,
    Menu,
    Guide,
    Share,
    LeftStick,
    RightStick,
    Up,
    Down,
    Left,
    Right,
}
impl Button {
    pub const fn mask(self) -> u16 {
        1 << self as usize
    }
}

/// Sticks: -32767..32767, right/up positive. Triggers: 0..65535.
/// HID logical ranges are normalized, but no dead zone, threshold or shortcut
/// is applied here. Stick clicks and Share remain independent controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub buttons: u16,
    pub left: [i16; 2],
    pub right: [i16; 2],
    pub triggers: [u16; 2],
}
impl State {
    pub const NEUTRAL: Self = Self {
        buttons: 0,
        left: [0; 2],
        right: [0; 2],
        triggers: [0; 2],
    };
    pub fn pressed(&self, button: Button) -> bool {
        self.buttons & button.mask() != 0
    }
}
