//! Single owner for flash writes; callers only update a RAM snapshot and signal.
#[cfg(feature = "ble")]
use bridge_core::settings::Bond;
use bridge_core::settings::{BASE, Journal, SECTOR, SaveStatus, Settings};
use core::cell::Cell;
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};
use embassy_time::{Instant, Timer};
use embedded_storage::nor_flash::ReadNorFlash;
use esp_storage::FlashStorage;
static CURRENT: Mutex<CriticalSectionRawMutex, Cell<Settings>> = Mutex::new(Cell::new(Settings {
    swapped: false,
    bond: None,
}));
static CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
pub fn settings() -> Settings {
    CURRENT.lock(Cell::get)
}
#[cfg(feature = "ble")]
pub fn set_swap(swapped: bool) {
    CURRENT.lock(|value| {
        let mut s = value.get();
        s.swapped = swapped;
        value.set(s);
    });
    CHANGED.signal(());
}
#[cfg(feature = "ble")]
pub fn set_bond(bond: Bond) {
    CURRENT.lock(|value| {
        let mut s = value.get();
        s.bond = Some(bond);
        value.set(s);
    });
    CHANGED.signal(());
}

pub fn load(mut flash: FlashStorage<'static>) -> Option<Journal<FlashStorage<'static>>> {
    // Refuse writes if someone flashed with the default full-size app partition.
    let mut table = [0; 3072];
    if flash.read(0x8000, &mut table).is_err() {
        log::error!("Settings: partition table read failed");
        return None;
    }
    let reserved = table.chunks_exact(32).any(|p| {
        p[..2] == [0xaa, 0x50]
            && p[2] == 1
            && p[3] == 0x02
            && p[4..8] == BASE.to_le_bytes()
            && p[8..12] == (2 * SECTOR).to_le_bytes()
            && &p[12..24] == b"bridge-store"
    });
    if !reserved {
        log::error!("Settings disabled: missing bridge-store partition; use mise run flash");
        return None;
    }
    match Journal::load(flash) {
        Ok(journal) => {
            let settings = journal.settings();
            CURRENT.lock(|v| v.set(settings));
            log::info!(
                "Settings loaded: swap={} bonded={}",
                settings.swapped,
                settings.bond.is_some()
            );
            Some(journal)
        }
        Err(error) => {
            log::error!("Settings read failed: {:?}", error);
            None
        }
    }
}
#[embassy_executor::task]
pub async fn task(mut journal: Journal<FlashStorage<'static>>) {
    loop {
        CHANGED.wait().await;
        Timer::after_millis(500).await;
        let desired = settings();
        let started = Instant::now();
        match journal.save(desired) {
            Ok(SaveStatus::Unchanged) => {}
            Ok(SaveStatus::Written) => log::info!(
                "Settings saved: swap={} bonded={} flash_us={}",
                desired.swapped,
                desired.bond.is_some(),
                started.elapsed().as_micros()
            ),
            result => {
                log::error!("Settings save failed: {:?}; retrying", result);
                Timer::after_secs(2).await;
                CHANGED.signal(());
            }
        }
    }
}
