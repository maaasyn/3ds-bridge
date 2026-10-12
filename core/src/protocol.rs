//! Luma InputRedirection wire format. See docs/research.md for protocol sources.
pub const PORT: u16 = 4950;

pub mod button {
    pub const A: u16 = 1;
    pub const B: u16 = 1 << 1;
    pub const SELECT: u16 = 1 << 2;
    pub const START: u16 = 1 << 3;
    pub const RIGHT: u16 = 1 << 4;
    pub const LEFT: u16 = 1 << 5;
    pub const UP: u16 = 1 << 6;
    pub const DOWN: u16 = 1 << 7;
    pub const R: u16 = 1 << 8;
    pub const L: u16 = 1 << 9;
    pub const X: u16 = 1 << 10;
    pub const Y: u16 = 1 << 11;
    // Internal representation only: these do not belong in the HID wire word.
    pub const ZL: u16 = 1 << 12;
    pub const ZR: u16 = 1 << 13;
    pub const HOME: u16 = 1 << 14;
    pub const ROSALINA: u16 = L | DOWN | SELECT;

    /// Every name in wire-word bit order, for readable logging.
    const NAMES: [(u16, &str); 15] = [
        (A, "A"),
        (B, "B"),
        (SELECT, "Select"),
        (START, "Start"),
        (RIGHT, "Right"),
        (LEFT, "Left"),
        (UP, "Up"),
        (DOWN, "Down"),
        (R, "R"),
        (L, "L"),
        (X, "X"),
        (Y, "Y"),
        (ZL, "ZL"),
        (ZR, "ZR"),
        (HOME, "Home"),
    ];

    /// Write pressed button names into `f`, joined by `+`, or `"none"`.
    ///
    /// Takes a formatter rather than returning a `String` so this stays
    /// allocation-free and usable from `no_std` logging.
    pub fn write_names(buttons: u16, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut any = false;
        for (bit, name) in NAMES {
            if buttons & bit != 0 {
                if any {
                    f.write_str("+")?;
                }
                f.write_str(name)?;
                any = true;
            }
        }
        if !any {
            f.write_str("none")?;
        }
        Ok(())
    }
}

/// Signed stick axes: -32767..32767; positive X = right, positive Y = up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Input {
    pub buttons: u16,
    pub circle: [i16; 2],
    pub cstick: [i16; 2],
}

impl Input {
    pub const NEUTRAL: Self = Self {
        buttons: 0,
        circle: [0; 2],
        cstick: [0; 2],
    };

    /// Human-readable state for serial logs: button names plus stick axes.
    ///
    /// Allocation-free so it works in the `no_std` firmware.
    pub fn describe(&self) -> Describe<'_> {
        Describe(self)
    }

    pub fn encode(self) -> [u8; 20] {
        let axis = |v: i16| i64::from(v).clamp(-32767, 32767);
        let circle = if self.circle == [0; 2] {
            0x007f_f7ff
        } else {
            // Euclidean division reproduces truncation of the positive biased coordinate.
            let x = 2048 + (axis(self.circle[0]) * 1488).div_euclid(32767);
            let y = 2048 + (axis(self.circle[1]) * 1488).div_euclid(32767);
            (x as u32) | ((y as u32) << 12)
        };
        let [x, y] = self.cstick.map(axis);
        // 23170/32768 approximates 1/sqrt(2); bounded intermediates, no float runtime.
        let rotate =
            |v: i64| (128 + (v * 127 * 23170).div_euclid(32767 * 32768)).clamp(0, 255) as u32;
        let ir = (u32::from(self.buttons & button::ZR != 0) << 9)
            | (u32::from(self.buttons & button::ZL != 0) << 10);
        let words = [
            u32::from(!self.buttons & 0x0fff),
            0x0200_0000, // Touch released.
            circle,
            0x81 | ir | (rotate(x + y) << 16) | (rotate(y - x) << 24),
            u32::from(self.buttons & button::HOME != 0), // HOME only; never POWER.
        ];
        let mut packet = [0; 20];
        for (chunk, word) in packet.chunks_exact_mut(4).zip(words) {
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        packet
    }
}

/// Borrowed view of an [`Input`] that formats as readable text. See
/// [`Input::describe`].
pub struct Describe<'a>(&'a Input);

impl core::fmt::Display for Describe<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "buttons={} circle=({}, {}) cstick=({}, {})",
            DescribeButtons(self.0.buttons),
            self.0.circle[0],
            self.0.circle[1],
            self.0.cstick[0],
            self.0.cstick[1]
        )
    }
}

/// Adapter that renders a button mask through `button::write_names`.
struct DescribeButtons(u16);

impl core::fmt::Display for DescribeButtons {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        button::write_names(self.0, f)
    }
}

impl core::fmt::Debug for Describe<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;
    fn word(input: Input, n: usize) -> u32 {
        u32::from_le_bytes(input.encode()[n * 4..n * 4 + 4].try_into().unwrap())
    }
    /// Render into a fixed buffer; the crate stays allocation-free so
    /// `ToString` is unavailable here.
    fn render(value: &impl core::fmt::Display) -> String {
        use core::fmt::Write;
        let mut out = String::new();
        write!(out, "{value}").unwrap();
        out
    }
    #[test]
    fn neutral_golden_packet() {
        assert_eq!(
            Input::NEUTRAL.encode(),
            [
                255, 15, 0, 0, 0, 0, 0, 2, 255, 247, 127, 0, 129, 0, 128, 128, 0, 0, 0, 0
            ]
        );
    }
    #[test]
    fn every_hid_button_is_active_low() {
        for bit in 0..12 {
            let input = Input {
                buttons: 1 << bit,
                ..Input::NEUTRAL
            };
            assert_eq!(word(input, 0), 0xfff ^ (1 << bit));
            assert_eq!(word(input, 3), 0x80800081);
        }
    }
    #[test]
    fn extended_triggers_are_in_cpp_word() {
        for (buttons, expected) in [
            (button::ZL, 0x80800481),
            (button::ZR, 0x80800281),
            (button::ZL | button::ZR, 0x80800681),
        ] {
            let input = Input {
                buttons,
                ..Input::NEUTRAL
            };
            assert_eq!(word(input, 0), 0xfff);
            assert_eq!(word(input, 3), expected);
        }
    }
    #[test]
    fn home_press_hold_release_is_only_in_special_word() {
        let home = Input {
            buttons: button::HOME,
            ..Input::NEUTRAL
        };
        let mut expected = Input::NEUTRAL.encode();
        expected[16] = 1;
        assert_eq!(home.encode(), expected);
        assert_eq!(word(Input::NEUTRAL, 4), 0); // Release/disconnect.
        assert_eq!(
            render(&home.describe()),
            "buttons=Home circle=(0, 0) cstick=(0, 0)"
        );
    }

    #[test]
    fn rosalina_chord_is_active_low_without_system_actions() {
        let share = Input {
            buttons: button::ROSALINA,
            ..Input::NEUTRAL
        };
        assert_eq!(word(share, 0), 0x0d7b); // L + Down + Select pressed.
        assert_eq!(word(share, 4), 0);
    }

    #[test]
    fn circle_endpoints() {
        assert_eq!(
            word(
                Input {
                    circle: [32767, -32767],
                    ..Input::NEUTRAL
                },
                2
            ),
            0x00230dd0
        );
        assert_eq!(
            word(
                Input {
                    circle: [-32768, 32767],
                    ..Input::NEUTRAL
                },
                2
            ),
            0x00dd0230
        );
    }
    #[test]
    fn cstick_rotation_cardinals_and_clipping() {
        for (cstick, expected) in [
            ([32767, 0], 0x26d90081),
            ([0, 32767], 0xd9d90081),
            ([-32767, 0], 0xd9260081),
            ([0, -32767], 0x26260081),
            ([32767, 32767], 0x80ff0081),
            ([-32767, -32767], 0x80000081),
        ] {
            assert_eq!(
                word(
                    Input {
                        cstick,
                        ..Input::NEUTRAL
                    },
                    3
                ),
                expected
            );
        }
    }
    #[test]
    fn reserved_bits_never_leak() {
        let p = Input {
            buttons: u16::MAX,
            ..Input::NEUTRAL
        };
        assert_eq!(word(p, 0), 0);
        assert_eq!(word(p, 4), 1);
    }
    #[test]
    fn describe_reports_names_and_axes() {
        assert_eq!(
            render(&Input::NEUTRAL.describe()),
            "buttons=none circle=(0, 0) cstick=(0, 0)"
        );
        let held = Input {
            buttons: button::A | button::ZR | button::SELECT,
            circle: [-16384, 16384],
            cstick: [1, -2],
        };
        assert_eq!(
            render(&held.describe()),
            "buttons=A+Select+ZR circle=(-16384, 16384) cstick=(1, -2)"
        );
    }
    #[test]
    fn describe_covers_every_named_button() {
        let all = button::A
            | button::B
            | button::SELECT
            | button::START
            | button::RIGHT
            | button::LEFT
            | button::UP
            | button::DOWN
            | button::R
            | button::L
            | button::X
            | button::Y
            | button::ZL
            | button::ZR;
        assert_eq!(
            render(
                &Input {
                    buttons: all,
                    ..Input::NEUTRAL
                }
                .describe()
            ),
            "buttons=A+B+Select+Start+Right+Left+Up+Down+R+L+X+Y+ZL+ZR \
             circle=(0, 0) cstick=(0, 0)"
        );
    }
}
