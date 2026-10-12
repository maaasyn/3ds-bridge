//! Bounded HID short-item parser for one gamepad input report (HOGP payloads have
//! no leading report ID). Arrays, relative controls and multiple input IDs are
//! rejected. Unknown vendor fields are skipped while preserving bit offsets.
use crate::gamepad::{Button, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Truncated,
    Unsupported,
    Capacity,
    InvalidRange,
    NotGamepad,
    ShortReport,
}

#[derive(Clone, Copy, Default, Debug)]
struct Globals {
    page: u32,
    min: i32,
    max: i32,
    size: u32,
    count: u32,
    id: u8,
}

#[derive(Clone, Copy, Default, Debug)]
struct Field {
    bit: u16,
    size: u8,
    page: u16,
    usage: u16,
    min: i32,
    max: i32,
}

#[derive(Debug)]
pub struct ReportMap {
    fields: [Field; 48],
    count: usize,
    bits: u16,
    pub report_id: u8,
}

/// Xbox HID Button usages, decoded to physical controls only.
const BUTTONS: [u16; 16] = [
    Button::A.mask(),
    Button::B.mask(),
    0,
    Button::X.mask(),
    Button::Y.mask(),
    0,
    Button::Lb.mask(),
    Button::Rb.mask(),
    0,
    0,
    Button::View.mask(),
    Button::Menu.mask(),
    Button::Guide.mask(),
    Button::LeftStick.mask(),
    Button::RightStick.mask(),
    0,
];

impl ReportMap {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let mut out = Self {
            fields: [Field::default(); 48],
            count: 0,
            bits: 0,
            report_id: 0,
        };
        let mut g = Globals::default();
        let mut saved = [g; 4];
        let mut sp = 0;
        let mut usages = [0u32; 48];
        let mut nusage = 0;
        let mut usage_min = None;
        let mut usage_max = None;
        let mut cursor = 0;
        let mut depth = 0usize;
        let mut gamepad_depth = None;
        let mut saw_gamepad = false;
        let mut input_id = None;
        while cursor < bytes.len() {
            let prefix = bytes[cursor];
            cursor += 1;
            if prefix == 0xfe {
                return Err(Error::Unsupported);
            }
            let n = match prefix & 3 {
                3 => 4,
                v => v as usize,
            };
            let data = bytes.get(cursor..cursor + n).ok_or(Error::Truncated)?;
            cursor += n;
            let mut raw = 0u32;
            for (i, b) in data.iter().enumerate() {
                raw |= u32::from(*b) << (i * 8);
            }
            let signed = if n == 0 {
                0
            } else {
                ((raw << (32 - n * 8)) as i32) >> (32 - n * 8)
            };
            let kind = (prefix >> 2) & 3;
            let tag = prefix >> 4;
            match (kind, tag) {
                (1, 0) => g.page = raw,
                (1, 1) => g.min = signed,
                (1, 2) => {
                    g.max = if g.min < 0 {
                        signed
                    } else {
                        i32::try_from(raw).map_err(|_| Error::InvalidRange)?
                    }
                }
                (1, 7) => g.size = raw,
                (1, 8) => {
                    if raw == 0 || raw > 255 {
                        return Err(Error::Unsupported);
                    }
                    g.id = raw as u8;
                }
                (1, 9) => g.count = raw,
                (1, 10) => {
                    *saved.get_mut(sp).ok_or(Error::Capacity)? = g;
                    sp += 1;
                }
                (1, 11) => {
                    sp = sp.checked_sub(1).ok_or(Error::Truncated)?;
                    g = saved[sp];
                }
                (2, 0) => {
                    *usages.get_mut(nusage).ok_or(Error::Capacity)? =
                        if n == 4 { raw } else { (g.page << 16) | raw };
                    nusage += 1;
                }
                (2, 1) => usage_min = Some(if n == 4 { raw } else { (g.page << 16) | raw }),
                (2, 2) => usage_max = Some(if n == 4 { raw } else { (g.page << 16) | raw }),
                (2, 10) => return Err(Error::Unsupported), // Delimiter sets.
                (0, 10) => {
                    depth += 1;
                    if raw == 1 && nusage > 0 && matches!(usages[0], 0x10004 | 0x10005) {
                        if saw_gamepad {
                            return Err(Error::Unsupported);
                        }
                        gamepad_depth = Some(depth);
                        saw_gamepad = true;
                    }
                }
                (0, 12) => {
                    if gamepad_depth == Some(depth) {
                        gamepad_depth = None;
                    }
                    depth = depth.checked_sub(1).ok_or(Error::Truncated)?;
                }
                (0, 8) => {
                    if input_id.is_some_and(|id| id != g.id) {
                        return Err(Error::Unsupported);
                    }
                    input_id = Some(g.id);
                    out.report_id = g.id;
                    if g.size == 0 || g.size > 32 || g.count > 512 {
                        return Err(Error::Capacity);
                    }
                    let end = u32::from(out.bits)
                        .checked_add(g.size * g.count)
                        .ok_or(Error::Capacity)?;
                    if end > 512 {
                        return Err(Error::Capacity);
                    }
                    if raw & 1 == 0 && gamepad_depth.is_some() {
                        if raw & 6 != 2 {
                            return Err(Error::Unsupported);
                        } // Absolute variable only.
                        for i in 0..g.count as usize {
                            let usage = if let Some(usage) = usages[..nusage].get(i) {
                                *usage
                            } else if let (Some(lo), Some(hi)) = (usage_min, usage_max) {
                                let v = lo.checked_add(i as u32).ok_or(Error::Capacity)?;
                                if v > hi {
                                    return Err(Error::Unsupported);
                                }
                                v
                            } else {
                                return Err(Error::Unsupported);
                            };
                            let page = (usage >> 16) as u16;
                            let usage = usage as u16;
                            // Retain the Button page (digital buttons), Generic
                            // Desktop (sticks, hat) and Simulation (analog
                            // triggers Brake/Throttle). Fields on other pages are
                            // skipped but still advance the bit offset.
                            if page == 9
                                || page == 2
                                || (page == 0x0c && usage == 0x00b2)
                                || (page == 1 && matches!(usage,0x30..=0x35|0x39|0x90..=0x93))
                            {
                                if g.min >= g.max || g.size > 16 {
                                    return Err(Error::InvalidRange);
                                }
                                *out.fields.get_mut(out.count).ok_or(Error::Capacity)? = Field {
                                    bit: out.bits + i as u16 * g.size as u16,
                                    size: g.size as u8,
                                    page,
                                    usage,
                                    min: g.min,
                                    max: g.max,
                                };
                                out.count += 1;
                            }
                        }
                    }
                    out.bits = end as u16;
                }
                _ => {}
            }
            if kind == 0 {
                nusage = 0;
                usage_min = None;
                usage_max = None;
            }
        }
        if depth != 0 || sp != 0 {
            return Err(Error::Truncated);
        }
        if !saw_gamepad || out.count == 0 {
            return Err(Error::NotGamepad);
        }
        // Require both sticks and buttons for this initial profile. Accept either
        // X/Y + Rx/Ry or X/Y + Z/Rz as the two-stick convention.
        let has = |usage| {
            out.fields[..out.count]
                .iter()
                .any(|f| f.page == 1 && f.usage == usage)
        };
        if !(has(0x30) && has(0x31) && ((has(0x33) && has(0x34)) || (has(0x32) && has(0x35)))) {
            return Err(Error::Unsupported);
        }
        Ok(out)
    }

    pub fn report_len(&self) -> usize {
        usize::from(self.bits).div_ceil(8)
    }

    /// Raw Button-page bits, indexed by `(usage - 1)`.
    ///
    /// This is the untranslated signal the device actually sent. Logging it
    /// alongside [`Self::decode`] lets the physical button layout be observed
    /// rather than assumed, since HID usage numbering is not standardised
    /// across controllers.
    pub fn raw_buttons(&self, payload: &[u8]) -> u16 {
        let Ok(payload) = self.payload(payload) else {
            return 0;
        };
        let mut mask = 0u16;
        for f in &self.fields[..self.count] {
            if f.page != 9 || f.size != 1 || !(1..=16).contains(&f.usage) {
                continue;
            }
            let byte = usize::from(f.bit) / 8;
            let shift = usize::from(f.bit) % 8;
            if let Some(&byte_value) = payload.get(byte) {
                let bit = (byte_value >> shift) & 1;
                mask |= u16::from(bit) << (f.usage - 1);
            }
        }
        mask
    }

    // HOGP normally omits the ID. Accept the observed extra-ID form only
    // when length and ID both match; use the same framing for diagnostics.
    fn payload<'a>(&self, payload: &'a [u8]) -> Result<&'a [u8], Error> {
        match payload.len() {
            n if n == self.report_len() => Ok(payload),
            n if self.report_id != 0
                && n == self.report_len() + 1
                && payload[0] == self.report_id =>
            {
                Ok(&payload[1..])
            }
            _ => Err(Error::ShortReport),
        }
    }

    pub fn decode(&self, payload: &[u8]) -> Result<State, Error> {
        let payload = self.payload(payload)?;
        let mut out = State::NEUTRAL;
        let rx_ry = self.fields[..self.count]
            .iter()
            .any(|f| f.page == 1 && f.usage == 0x33)
            && self.fields[..self.count]
                .iter()
                .any(|f| f.page == 1 && f.usage == 0x34);
        for f in &self.fields[..self.count] {
            let mut raw = 0u32;
            for b in 0..u16::from(f.size) {
                let bit = usize::from(f.bit + b);
                raw |= u32::from((payload[bit / 8] >> (bit % 8)) & 1) << b;
            }
            let value = if f.min < 0 {
                ((raw << (32 - f.size)) as i32) >> (32 - f.size)
            } else {
                raw as i32
            };
            if f.page == 9 {
                if value != 0 && (1..=16).contains(&f.usage) {
                    out.buttons |= BUTTONS[usize::from(f.usage - 1)];
                }
                continue;
            }
            if f.page == 2 {
                let span = i64::from(f.max) - i64::from(f.min);
                let value = i64::from(value.clamp(f.min, f.max)) - i64::from(f.min);
                let travel = (value * 65535 / span) as u16;
                match f.usage {
                    0xc5 => out.triggers[0] = travel,
                    0xc4 => out.triggers[1] = travel,
                    _ => {}
                }
                continue;
            }
            if f.page == 0x0c {
                if f.usage == 0x00b2 && value != 0 {
                    out.buttons |= Button::Share.mask();
                }
                continue;
            }
            let axis = normalize(value, f.min, f.max);
            match f.usage {
                0x30 => out.left[0] = axis,
                0x31 => out.left[1] = -axis,
                0x33 if rx_ry => out.right[0] = axis,
                0x34 if rx_ry => out.right[1] = -axis,
                0x32 if !rx_ry => out.right[0] = axis,
                0x35 if !rx_ry => out.right[1] = -axis,
                0x39 => {
                    const HATS: [u16; 8] = [
                        Button::Up.mask(),
                        Button::Up.mask() | Button::Right.mask(),
                        Button::Right.mask(),
                        Button::Right.mask() | Button::Down.mask(),
                        Button::Down.mask(),
                        Button::Down.mask() | Button::Left.mask(),
                        Button::Left.mask(),
                        Button::Left.mask() | Button::Up.mask(),
                    ];
                    // The device declares LogicalMin 1, so the null/centre state
                    // is reported as 0 and falls outside the declared range.
                    // Subtracting f.min maps 1..8 onto the 8 directions and
                    // leaves centre (0) rejected, which is the intended
                    // behaviour. Indexing on the raw value would treat the
                    // centre as UP.
                    if value >= f.min && value <= f.max && f.max - f.min == 7 {
                        out.buttons |= HATS[(value - f.min) as usize];
                    }
                }
                0x90 if value != 0 => out.buttons |= Button::Up.mask(),
                0x91 if value != 0 => out.buttons |= Button::Down.mask(),
                0x92 if value != 0 => out.buttons |= Button::Right.mask(),
                0x93 if value != 0 => out.buttons |= Button::Left.mask(),
                _ => {}
            }
        }
        Ok(out)
    }
}

fn normalize(value: i32, min: i32, max: i32) -> i16 {
    let span = i64::from(max) - i64::from(min);
    let v = ((i64::from(value.clamp(min, max)) - i64::from(min)) * 65534 / span - 32767) as i32;
    v as i16
}

/// Recognize HOGP service UUID 0x1812 or HID Gamepad appearance 0x03c4.
pub fn advertises_gamepad(mut data: &[u8]) -> bool {
    while let Some((&n, rest)) = data.split_first() {
        if n == 0 {
            break;
        }
        let Some(field) = rest.get(..n as usize) else {
            return false;
        };
        if (matches!(field[0], 2 | 3) && field[1..].chunks_exact(2).any(|v| v == [0x12, 0x18]))
            || (field[0] == 0x19 && field.get(1..3) == Some(&[0xc4, 0x03]))
        {
            return true;
        }
        data = &rest[n as usize..];
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        protocol::{Input, button},
        remap::Profile,
    };
    // Existing captured-report regressions exercise the complete default path.
    impl ReportMap {
        fn mapped(&self, bytes: &[u8]) -> Result<Input, Error> {
            self.decode(bytes).map(|state| Profile::LABELS.apply(state))
        }
    }
    // Standard HID gamepad: 4 unsigned axes, 8-way hat + padding, 16 buttons.
    const MAP: &[u8] = &[
        0x05, 1, 0x09, 5, 0xa1, 1, 0x85, 1, 0x15, 0, 0x26, 255, 0, 0x75, 8, 0x95, 4, 0x09, 0x30,
        0x09, 0x31, 0x09, 0x32, 0x09, 0x35, 0x81, 2, 0x15, 0, 0x25, 7, 0x75, 4, 0x95, 1, 0x09,
        0x39, 0x81, 0x42, 0x95, 1, 0x81, 1, 0x05, 9, 0x19, 1, 0x29, 16, 0x15, 0, 0x25, 1, 0x75, 1,
        0x95, 16, 0x81, 2, 0xc0,
    ];
    #[test]
    fn neutral_and_numbered_report() {
        let map = ReportMap::parse(MAP).unwrap();
        assert_eq!(map.report_id, 1);
        assert_eq!(map.report_len(), 7);
        assert_eq!(
            map.mapped(&[128, 128, 128, 128, 8, 0, 0]),
            Ok(Input::NEUTRAL)
        );
    }
    #[test]
    fn sticks_buttons_hat() {
        let p = ReportMap::parse(MAP)
            .unwrap()
            .mapped(&[255, 0, 0, 255, 1, 0xc3, 3])
            .unwrap();
        assert_eq!(p.circle, [32767, 32767]);
        assert_eq!(p.cstick, [-32767, -32767]);
        // 0xc3 sets usages 1,2,7,8 (A,B,L,R); byte 6 sets usages 9,10, which
        // are unassigned on this controller layout; hat 1 is up-right.
        assert_eq!(
            p.buttons,
            button::A | button::B | button::L | button::R | button::UP | button::RIGHT
        );
    }

    /// The Report Map of an Xbox Wireless Controller (Model 1914), captured
    /// from the device. 283 bytes, input report 16 bytes.
    const XBOX_MAP: &[u8] = &[
        0x05, 0x01, 0x09, 0x05, 0xa1, 0x01, 0x85, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x09, 0x30, 0x09,
        0x31, 0x15, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00, 0x95, 0x02, 0x75, 0x10, 0x81, 0x02, 0xc0,
        0x09, 0x01, 0xa1, 0x00, 0x09, 0x32, 0x09, 0x35, 0x15, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00,
        0x95, 0x02, 0x75, 0x10, 0x81, 0x02, 0xc0, 0x05, 0x02, 0x09, 0xc5, 0x15, 0x00, 0x26, 0xff,
        0x03, 0x95, 0x01, 0x75, 0x0a, 0x81, 0x02, 0x15, 0x00, 0x25, 0x00, 0x75, 0x06, 0x95, 0x01,
        0x81, 0x03, 0x05, 0x02, 0x09, 0xc4, 0x15, 0x00, 0x26, 0xff, 0x03, 0x95, 0x01, 0x75, 0x0a,
        0x81, 0x02, 0x15, 0x00, 0x25, 0x00, 0x75, 0x06, 0x95, 0x01, 0x81, 0x03, 0x05, 0x01, 0x09,
        0x39, 0x15, 0x01, 0x25, 0x08, 0x35, 0x00, 0x46, 0x3b, 0x01, 0x66, 0x14, 0x00, 0x75, 0x04,
        0x95, 0x01, 0x81, 0x42, 0x75, 0x04, 0x95, 0x01, 0x15, 0x00, 0x25, 0x00, 0x35, 0x00, 0x45,
        0x00, 0x65, 0x00, 0x81, 0x03, 0x05, 0x09, 0x19, 0x01, 0x29, 0x0f, 0x15, 0x00, 0x25, 0x01,
        0x75, 0x01, 0x95, 0x0f, 0x81, 0x02, 0x15, 0x00, 0x25, 0x00, 0x75, 0x01, 0x95, 0x01, 0x81,
        0x03, 0x05, 0x0c, 0x0a, 0xb2, 0x00, 0x15, 0x00, 0x25, 0x01, 0x95, 0x01, 0x75, 0x01, 0x81,
        0x02, 0x15, 0x00, 0x25, 0x00, 0x75, 0x07, 0x95, 0x01, 0x81, 0x03, 0x05, 0x0f, 0x09, 0x21,
        0x85, 0x03, 0xa1, 0x02, 0x09, 0x97, 0x15, 0x00, 0x25, 0x01, 0x75, 0x04, 0x95, 0x01, 0x91,
        0x02, 0x15, 0x00, 0x25, 0x00, 0x75, 0x04, 0x95, 0x01, 0x91, 0x03, 0x09, 0x70, 0x15, 0x00,
        0x25, 0x64, 0x75, 0x08, 0x95, 0x04, 0x91, 0x02, 0x09, 0x50, 0x66, 0x01, 0x10, 0x55, 0x0e,
        0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x01, 0x91, 0x02, 0x09, 0xa7, 0x15, 0x00,
        0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x01, 0x91, 0x02, 0x65, 0x00, 0x55, 0x00, 0x09, 0x7c,
        0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x01, 0x91, 0x02, 0xc0, 0xc0,
    ];

    fn xbox_map() -> ReportMap {
        ReportMap::parse(XBOX_MAP).expect("xbox report map parses")
    }

    /// A neutral 16-byte Model 1914 report, built from the parsed bit layout:
    /// circle 0-31, C-stick 32-63, brake 64-73, throttle 80-89, hat 96-99,
    /// buttons 104-118, consumer 120.
    fn xbox_neutral() -> [u8; 16] {
        let mut r = [0u8; 16];
        for bit in [0u16, 16, 32, 48] {
            // 16-bit unsigned axis resting at centre is 0x8000 in this map.
            r[usize::from(bit / 8) + 1] = 0x80;
        }
        r
    }

    fn put_bits(r: &mut [u8; 16], bit: u16, value: u16, size: u16) {
        for b in 0..size {
            let byte = usize::from((bit + b) / 8);
            r[byte] |= (((value >> b) & 1) as u8) << ((bit + b) % 8);
        }
    }

    /// Regression test for the bug this project shipped in its first alpha: the
    /// conventional usage table rendered the Y button as L, because usages 3 and
    /// 6 are unassigned on this controller and shift everything after them.
    #[test]
    fn xbox_y_is_not_l() {
        let map = xbox_map();
        assert_eq!(map.report_len(), 16);

        for (bit, expected, name) in [
            (0u16, button::A, "usage 1 A"),
            (1, button::B, "usage 2 B"),
            (3, button::X, "usage 4 X"),
            (4, button::Y, "usage 5 Y"),
            (6, button::L, "usage 7 LB/L1"),
            (7, button::R, "usage 8 RB/R1"),
        ] {
            let mut r = xbox_neutral();
            r[13] = 1 << bit; // usages 1-8 are bits 104-111 == byte 13
            let input = map.mapped(&r).unwrap();
            assert_eq!(input.buttons, expected, "{name}");
            if bit == 4 {
                assert_eq!(input.buttons & button::L, 0, "Y must not report as L");
            }
        }
    }

    #[test]
    fn xbox_view_and_menu_are_select_and_start() {
        let map = xbox_map();
        for (bit, expected, name) in [
            (2u8, button::SELECT, "usage 11 View"),
            (3, button::START, "usage 12 Menu"),
        ] {
            let mut r = xbox_neutral();
            r[14] = 1 << bit; // usages 9-15 are bits 112-118 == byte 14
            assert_eq!(map.mapped(&r).unwrap().buttons, expected, "{name}");
        }
    }

    /// L1/R1 are digital buttons (usages 7/8); LT/RT are analog on the
    /// Simulation page and must become ZL/ZR once past the threshold.
    #[test]
    fn xbox_analog_triggers_become_zl_zr() {
        let map = xbox_map();
        let with = |brake: u16, throttle: u16| {
            let mut r = xbox_neutral();
            put_bits(&mut r, 64, brake, 10); // Brake  (LT) 0xC5
            put_bits(&mut r, 80, throttle, 10); // Throttle (RT) 0xC4
            r
        };

        assert_eq!(map.mapped(&with(0, 0)).unwrap().buttons, 0, "released");
        assert_eq!(
            map.mapped(&with(100, 0)).unwrap().buttons,
            0,
            "~10% is below threshold"
        );
        assert_eq!(
            map.mapped(&with(300, 0)).unwrap().buttons,
            button::ZL,
            "brake at ~29% crosses threshold and is ZL"
        );
        assert_eq!(
            map.mapped(&with(0, 300)).unwrap().buttons,
            button::ZR,
            "throttle at ~29% crosses threshold and is ZR"
        );
        assert_eq!(
            map.mapped(&with(1023, 1023)).unwrap().buttons,
            button::ZL | button::ZR,
            "both fully pressed"
        );
    }

    #[test]
    fn xbox_hat_directions_and_centre() {
        let map = xbox_map();
        for (value, expected) in [
            (0u8, 0u16),
            (1, button::UP),
            (2, button::UP | button::RIGHT),
            (3, button::RIGHT),
            (4, button::RIGHT | button::DOWN),
            (5, button::DOWN),
            (6, button::DOWN | button::LEFT),
            (7, button::LEFT),
        ] {
            let mut r = xbox_neutral();
            r[12] = value; // hat is bits 96-99 == low nibble of byte 12
            assert_eq!(map.mapped(&r).unwrap().buttons, expected, "hat {value}");
        }
    }

    #[test]
    fn raw_buttons_track_usage_bits() {
        // MAP is 4 eight-bit axes (32 bits), then a 4-bit hat padded to 8, then
        // 16 one-bit buttons: 56 bits total. So usage N sits at bit 40 + (N-1).
        const BUTTON_BASE: usize = 40;
        let m = ReportMap::parse(MAP).unwrap();
        for usage in 1..=16u16 {
            let mut payload = [0u8; 7];
            let bit = BUTTON_BASE + (usage - 1) as usize;
            payload[bit / 8] |= 1 << (bit % 8);
            assert_eq!(
                m.raw_buttons(&payload),
                1u16 << (usage - 1),
                "usage {usage} should appear at bit {}",
                usage - 1
            );
        }
        assert_eq!(m.raw_buttons(&[0; 7]), 0);
    }
    #[test]
    fn xbox_prefixed_and_bare_buttons_agree() {
        let map = xbox_map();
        for usage in 1..=15 {
            let mut bare = xbox_neutral();
            put_bits(&mut bare, 104 + usage - 1, 1, 1);
            let mut prefixed = [1; 17];
            prefixed[1..].copy_from_slice(&bare);
            assert_eq!(map.mapped(&bare), map.mapped(&prefixed));
            assert_eq!(map.raw_buttons(&prefixed), 1 << (usage - 1));
        }
        let m = ReportMap::parse(MAP).unwrap();
        assert_eq!(
            m.mapped(&[128, 128, 128, 128, 8, 0, 128]),
            Ok(Input::NEUTRAL)
        );
    }

    #[test]
    fn xbox_guide_and_share_shortcuts_release_cleanly() {
        let map = xbox_map();
        for (bit, expected) in [(116, button::HOME), (120, button::ROSALINA)] {
            let mut bare = xbox_neutral();
            put_bits(&mut bare, bit, 1, 1);
            let mut prefixed = [1; 17];
            prefixed[1..].copy_from_slice(&bare);
            assert_eq!(map.mapped(&bare).unwrap().buttons, expected);
            assert_eq!(map.mapped(&bare), map.mapped(&prefixed));
            assert_eq!(map.mapped(&xbox_neutral()).unwrap(), Input::NEUTRAL);
        }
        let mut both = xbox_neutral();
        put_bits(&mut both, 116, 1, 1);
        put_bits(&mut both, 120, 1, 1);
        put_bits(&mut both, 104, 1, 1); // Retain an independently held A.
        assert_eq!(
            map.mapped(&both).unwrap().buttons,
            button::HOME | button::ROSALINA | button::A
        );
    }

    #[test]
    fn xbox_decode_preserves_controls_before_remapping() {
        let map = xbox_map();
        let mut report = xbox_neutral();
        report[0..2].copy_from_slice(&33768u16.to_le_bytes()); // Small movement below default dead zone.
        put_bits(&mut report, 64, 100, 10); // Preserve light analog trigger travel.
        put_bits(&mut report, 116, 1, 1);
        put_bits(&mut report, 117, 1, 1);
        put_bits(&mut report, 118, 1, 1);
        put_bits(&mut report, 120, 1, 1);
        let source = map.decode(&report).unwrap();
        assert_eq!(
            source.buttons,
            Button::Guide.mask()
                | Button::Share.mask()
                | Button::LeftStick.mask()
                | Button::RightStick.mask()
        );
        assert_eq!(source.triggers, [6406, 0]);
        assert!(source.left[0] > 0);
        let output = Profile::LABELS.apply(source);
        assert_eq!(output.circle, [0; 2]);
        assert_eq!(output.buttons, button::HOME | button::ROSALINA);
    }

    #[test]
    fn xbox_trigger_threshold_boundaries_and_prefix() {
        let map = xbox_map();
        for (value, expected) in [
            (0, 0),
            (255, 0),
            (256, button::ZL | button::ZR),
            (1023, button::ZL | button::ZR),
        ] {
            let mut bare = xbox_neutral();
            put_bits(&mut bare, 64, value, 10);
            put_bits(&mut bare, 80, value, 10);
            let mut prefixed = [1; 17];
            prefixed[1..].copy_from_slice(&bare);
            assert_eq!(map.mapped(&bare).unwrap().buttons, expected);
            assert_eq!(map.mapped(&bare), map.mapped(&prefixed));
        }
    }

    #[test]
    fn wrong_length_reports_rejected() {
        let m = ReportMap::parse(MAP).unwrap();
        assert_eq!(m.report_len(), 7);
        assert!(m.mapped(&[0; 6]).is_err());
        assert!(m.mapped(&[0; 9]).is_err());
    }
    #[test]
    fn malformed_descriptors_do_not_panic() {
        for n in 0..MAP.len() {
            assert!(ReportMap::parse(&MAP[..n]).is_err());
        }
        for prefix in 0..=255 {
            let _ = ReportMap::parse(&[prefix, 255, 255, 255, 255]);
        }
    }
    #[test]
    fn signed_axis_normalization_without_dead_zone() {
        assert_eq!(normalize(-128, -128, 127), -32767);
        assert_eq!(normalize(127, -128, 127), 32767);
        assert_eq!(normalize(0, -128, 127), 128);
    }
    #[test]
    fn advertisement_filter_is_bounded() {
        assert!(advertises_gamepad(&[3, 3, 0x12, 0x18]));
        assert!(advertises_gamepad(&[3, 0x19, 0xc4, 3]));
        assert!(!advertises_gamepad(&[255, 3]));
        assert!(!advertises_gamepad(&[3, 3, 0x0f, 0x18]));
    }
}
