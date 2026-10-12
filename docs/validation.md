# Validation

Updated 2026-10-12. Detailed earlier work is preserved in
[bring-up](history/2026-10-12-bringup.md) and
[development history](history/2026-10-12-development.md).

## Current evidence

- XIAO ESP32-C3 rev 0.4, 4 MiB flash, external antenna, USB `/dev/cu.usbmodem1101`.
- Rust stable 1.97.1, target riscv32imc-unknown-none-elf, espflash 4.3.0.
- esp-hal 1.0.0, esp-radio 0.17.0 with coexistence, esp-storage 0.8.1,
  Embassy net 0.7.1, vendored TrouBLE 0.5.0 and bt-hci 0.6.0.
- Xbox Model 1914: user updated controller firmware; exact version not recorded.
- User confirmed ordinary buttons work and subsequently controller movement
  works on the 3DS. This is user-observed console behavior, not an assistant
  screen observation. Guide/Share console actions are not individually verified.
- Captured BLE session exceeded ten minutes, but not ten minutes of continuous
  input. Sustained input/coexistence stress testing remains open.
- DHCP DISCOVER/OFFER/REQUEST/ACK exchanges captured from cc:fb:65:72:b1:10.
  Earlier captures also showed repeated requests and disconnects. The later
  user report confirms a usable end-to-end input path.

## Fixed issues and remaining limits

The Xbox face-button table uses HID usages 1/2/4/5 for A/B/X/Y; the earlier generic
usage table caused Y→L. Simulation Brake/Throttle trigger parsing was a separate
missing-field issue. Bare/prefixed framing is shared by input and raw-mask decode.

BLE parameter requests now preserve HCI versus L2CAP origin, echo L2CAP request
IDs and retain both interval bounds. bt-hci remote-reply commands use the correct
Command Complete return type. See both vendor patch records. The defensive
response-copy clamp remains. The original UDP-starvation hypothesis was not
supported: queue waits yield, and measured lateness was milliseconds, not seconds.

DHCP uses edge-dhcp 0.6.0 without default features. The wrapper corrects its
broadcast flag from bit 7 to RFC 2131 bit 15, covered by a wire-level regression.
The AP is offline; Internet checks can fail. One client and one lease are supported.

## Persistence and cleanup

Working baseline pushed to origin/main as `db504ee` before persistence changes.
New settings use a reserved 8 KiB partition, 128-byte versioned/CRC records,
commit-last writes and alternating sectors. Tests cover reboot/rotation,
deduplication, corrupted records and interrupted commits including sector rollover.
The previous valid record remains available until a new record commits.

Bond conversion stores identity address, address kind, LTK, optional IRK and
security level explicitly, without struct-layout serialization. Startup restores
TrouBLE's bond before connecting. The local BLE address remains derived from the
chip MAC. Settings are plaintext flash data; keys are not printed in bond logs.
`mise run forget` clears stored preferences/bond for pairing recovery.

L3+R3 hold uses an explicit Idle/Holding/Latched state machine. Restoring a mode
starts neutral. Disconnect cancels the gesture but retains the mode. A 60 Hz tick
handles controllers that only notify on changes. Save work is signalled to one
flash owner, delayed 500 ms and skipped for unchanged state. Flash operations
are synchronous and briefly mask interrupts; duration is logged. Power removal
before `Settings saved` can leave the previous choice in effect.

Cleanup separates AP lifecycle from startup, isolates bond conversion/storage,
removes obsolete comments, centralizes the console IP through DHCP constants,
and replaces accumulated README updates with current setup instructions. Vendor
patch documentation includes removal of key-bearing identity/bond log messages.

## Verification for this change

Build/test and hardware results are appended below. Persistent bond reconnection
and swap restoration must be distinguished from the previously working input path.

- `mise run test`: passed 37 core tests, 70 bt-hci tests, logger rotation test,
  host/firmware formatting and clippy with warnings denied.
- Firmware check, Wi-Fi-only simulation check and locked/offline release build:
  passed. esp-storage 0.8.1 uses the existing esp-hal 1.0.0.
- espflash 4.3 panicked parsing a custom data subtype; switched the reserved
  partition to the recognized data/nvs subtype. Its payload is our journal,
  not an NVS SDK database. Flashing with this table succeeded.
- Hardware boot at 16:03:29 Warsaw: `Settings loaded: swap=false bonded=false`,
  followed by AP, DHCP and BLE scanning. This verifies partition recognition and
  loading the initially empty journal. A prior capture showed UDP queue progress
  of 601 packets/window with a Wi-Fi client associated.
- Controller was not connected during that capture. Actual durable bond write,
  encrypted reconnection after reboot and persisted swap restoration are still
  pending physical pairing/shortcut input. Do not mistake host flash-emulation
  tests for power-cycle tests on the actual board.
- Final image flashed at 14:05:10 UTC (890,672 bytes). Temporary captures stopped
  and USB released. No persistent bond was present in the observed boot record.
