//! Versioned settings journal. No Debug implementation: records contain BLE keys.
use embedded_storage::nor_flash::NorFlash;
pub const BASE: u32 = 0x3fe000;
pub const SECTOR: u32 = 4096;
const RECORD: usize = 128;
const COMMIT: [u8; 4] = *b"DONE";
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Settings {
    pub swapped: bool,
    pub bond: Option<Bond>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Bond {
    pub address: [u8; 6],
    pub random_address: bool,
    pub authenticated: bool,
    pub ltk: [u8; 16],
    pub irk: Option<[u8; 16]>,
}
fn encode(settings: Settings, sequence: u32) -> [u8; RECORD] {
    let mut out = [0; RECORD];
    out[..4].copy_from_slice(b"3DSB");
    out[4] = 1;
    out[5] = u8::from(settings.swapped);
    out[8..12].copy_from_slice(&sequence.to_le_bytes());
    if let Some(bond) = settings.bond {
        out[5] |= 2 | (u8::from(bond.irk.is_some()) << 2);
        out[6] = u8::from(bond.random_address);
        out[7] = u8::from(bond.authenticated);
        out[12..18].copy_from_slice(&bond.address);
        out[20..36].copy_from_slice(&bond.ltk);
        if let Some(irk) = bond.irk {
            out[36..52].copy_from_slice(&irk);
        }
    }
    let crc = crc32(&out[..120]);
    out[120..124].copy_from_slice(&crc.to_le_bytes());
    out[124..].copy_from_slice(&COMMIT);
    out
}
fn decode(bytes: &[u8; RECORD]) -> Option<(Settings, u32)> {
    if &bytes[..4] != b"3DSB"
        || bytes[4] != 1
        || bytes[5] & !7 != 0
        || bytes[6] > 1
        || bytes[7] > 1
        || bytes[124..] != COMMIT
    {
        return None;
    }
    if crc32(&bytes[..120]) != u32::from_le_bytes(bytes[120..124].try_into().ok()?) {
        return None;
    }
    let bond = if bytes[5] & 2 != 0 {
        Some(Bond {
            address: bytes[12..18].try_into().ok()?,
            random_address: bytes[6] != 0,
            authenticated: bytes[7] != 0,
            ltk: bytes[20..36].try_into().ok()?,
            irk: if bytes[5] & 4 != 0 {
                Some(bytes[36..52].try_into().ok()?)
            } else {
                None
            },
        })
    } else {
        None
    };
    Some((
        Settings {
            swapped: bytes[5] & 1 != 0,
            bond,
        },
        u32::from_le_bytes(bytes[8..12].try_into().ok()?),
    ))
}
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
#[derive(Debug, PartialEq, Eq)]
pub enum SaveStatus {
    Unchanged,
    Written,
    VerificationFailed,
}

/// The partition is verified by the firmware before constructing this journal.
pub struct Journal<F> {
    flash: F,
    latest: Option<(u32, u32)>,
    saved: Settings,
}
impl<F: NorFlash> Journal<F> {
    pub fn load(mut flash: F) -> Result<Self, F::Error> {
        let mut latest = None;
        let mut saved = Settings::default();
        for offset in (BASE..BASE + 2 * SECTOR).step_by(RECORD) {
            let mut data = [0; RECORD];
            flash.read(offset, &mut data)?;
            if let Some((settings, seq)) = decode(&data)
                && latest.is_none_or(|(_, current)| seq > current)
            {
                latest = Some((offset, seq));
                saved = settings;
            }
        }
        Ok(Self {
            flash,
            latest,
            saved,
        })
    }
    pub fn settings(&self) -> Settings {
        self.saved
    }
    /// Commit word is written last; readback failures are distinct from unchanged data.
    pub fn save(&mut self, settings: Settings) -> Result<SaveStatus, F::Error> {
        if self.latest.is_some() && settings == self.saved {
            return Ok(SaveStatus::Unchanged);
        }
        let (start, seq) = match self.latest {
            Some((offset, seq)) => (
                offset + RECORD as u32,
                seq.checked_add(1).expect("settings sequence exhausted"),
            ),
            None => (BASE, 1),
        };
        let active = self
            .latest
            .map_or(BASE, |(offset, _)| BASE + (offset - BASE) / SECTOR * SECTOR);
        let mut target = None;
        for offset in (start..active + SECTOR).step_by(RECORD) {
            let mut data = [0; RECORD];
            self.flash.read(offset, &mut data)?;
            if data == [255; RECORD] {
                target = Some(offset);
                break;
            }
        }
        let target = match target {
            Some(offset) => offset,
            None => {
                let next = if active == BASE { BASE + SECTOR } else { BASE };
                self.flash.erase(next, next + SECTOR)?;
                next
            }
        };
        let data = encode(settings, seq);
        self.flash.write(target, &data[..124])?;
        self.flash.write(target + 124, &data[124..])?;
        // Readback makes a successful save meaningful before updating in-RAM state.
        let mut check = [0; RECORD];
        self.flash.read(target, &mut check)?;
        if decode(&check) == Some((settings, seq)) {
            self.latest = Some((target, seq));
            self.saved = settings;
            Ok(SaveStatus::Written)
        } else {
            Ok(SaveStatus::VerificationFailed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_storage::nor_flash::ReadNorFlash;
    #[derive(Debug)]
    struct Error;
    impl embedded_storage::nor_flash::NorFlashError for Error {
        fn kind(&self) -> embedded_storage::nor_flash::NorFlashErrorKind {
            embedded_storage::nor_flash::NorFlashErrorKind::Other
        }
    }
    struct Flash {
        data: [u8; 8192],
        writes: usize,
        fail_commit: bool,
    }
    impl embedded_storage::nor_flash::ErrorType for Flash {
        type Error = Error;
    }
    impl ReadNorFlash for Flash {
        const READ_SIZE: usize = 1;
        fn read(&mut self, offset: u32, data: &mut [u8]) -> Result<(), Error> {
            let start = (offset - BASE) as usize;
            data.copy_from_slice(&self.data[start..start + data.len()]);
            Ok(())
        }
        fn capacity(&self) -> usize {
            (BASE + 8192) as usize
        }
    }
    impl NorFlash for Flash {
        const WRITE_SIZE: usize = 4;
        const ERASE_SIZE: usize = 4096;
        fn erase(&mut self, from: u32, to: u32) -> Result<(), Error> {
            self.data[(from - BASE) as usize..(to - BASE) as usize].fill(255);
            Ok(())
        }
        fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
            if self.fail_commit && bytes.len() == 4 {
                return Err(Error);
            }
            let start = (offset - BASE) as usize;
            for (a, b) in self.data[start..start + bytes.len()].iter_mut().zip(bytes) {
                assert_eq!(*a & b, *b);
                *a &= b;
            }
            self.writes += 1;
            Ok(())
        }
    }
    fn flash() -> Flash {
        Flash {
            data: [255; 8192],
            writes: 0,
            fail_commit: false,
        }
    }
    #[test]
    fn journal_reboots_rotates_and_deduplicates() {
        let mut journal = Journal::load(flash()).unwrap();
        for i in 0..100 {
            let s = Settings {
                swapped: i % 2 == 0,
                bond: Some(Bond {
                    address: [1; 6],
                    random_address: false,
                    authenticated: false,
                    ltk: [2; 16],
                    irk: Some([3; 16]),
                }),
            };
            assert_eq!(journal.save(s).unwrap(), SaveStatus::Written);
            assert_eq!(journal.save(s).unwrap(), SaveStatus::Unchanged);
            journal = Journal::load(journal.flash).unwrap();
            assert!(journal.settings() == s);
        }
    }
    #[test]
    fn interrupted_commit_and_corruption_keep_previous() {
        let mut journal = Journal::load(flash()).unwrap();
        journal.save(Settings::default()).unwrap();
        journal.flash.fail_commit = true;
        assert!(
            journal
                .save(Settings {
                    swapped: true,
                    bond: None
                })
                .is_err()
        );
        journal.flash.fail_commit = false;
        let mut journal = Journal::load(journal.flash).unwrap();
        assert!(!journal.settings().swapped);
        journal
            .save(Settings {
                swapped: true,
                bond: None,
            })
            .unwrap();
        let (offset, _) = journal.latest.unwrap();
        journal.flash.data[(offset - BASE) as usize + 20] ^= 1;
        assert!(!Journal::load(journal.flash).unwrap().settings().swapped);
    }
    #[test]
    fn interrupted_sector_rollover_preserves_old_sector() {
        let mut journal = Journal::load(flash()).unwrap();
        for i in 0..32 {
            journal
                .save(Settings {
                    swapped: i % 2 == 0,
                    bond: None,
                })
                .unwrap();
        }
        let previous = journal.settings();
        journal.flash.fail_commit = true;
        assert!(
            journal
                .save(Settings {
                    swapped: !previous.swapped,
                    bond: None
                })
                .is_err()
        );
        let journal = Journal::load(journal.flash).unwrap();
        assert!(journal.settings() == previous);
    }
}
