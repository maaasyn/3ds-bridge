# Validation record

Environment: macOS aarch64; rustc/cargo 1.97.1; espflash 4.3.0.
Board: Seeed XIAO ESP32-C3, `/dev/cu.usbmodem1101`, chip revision v0.4, 4 MB
flash, MAC `d4:f9:8d:04:42:dc`.
Controller: Xbox Wireless Controller, Model 1914, `14:CB:65:B5:9F:03`.

## Current state

| Check | Result |
|---|---|
| Root `cargo fmt --all --check` | Passed |
| Firmware `cargo fmt --all --check` | Passed |
| Root `cargo clippy --offline --all-targets -- -D warnings` | Passed |
| Firmware `cargo clippy --locked --all-targets` | Passed, no warnings |
| Root `cargo test --offline` | 19 passed |
| Firmware `cargo build --release --locked --offline` from `cargo clean` | Passed, 32 s |
| Firmware `--no-default-features --features simulate` build | Passed |
| `espflash board-info` | ESP32-C3 rev v0.4, 4 MB, Wi-Fi + BLE |
| `espflash flash` | Completed |
| Cold boot on device | Reaches `main`; AP started; TrouBLE host initialized |
| Flash image size | 860,656 B, 20.85 % of the 4 MB `factory` partition |
| BLE pairing (Just Works, encrypted) | **Verified on hardware** |
| Report Map discovery and parsing | **Verified** — 283 B, report ID 1, 16-byte input report |
| HID notification subscription | **Verified** — 8,563 notifications received in one run |
| Input decode | **Verified** — 2,046 decoded state changes, 0 decode failures |
| Rumble via output Report | **Verified** by touch (Write Request returns OK) |
| Wi-Fi association from a client | **Not performed** |
| 3DS console connection / InputRedirection / latency | **Not performed** |

## Hardware requirements (both are hard blockers)

These were discovered the hard way. Either one alone produces "connects, then
sends nothing".

### 1. The external antenna is mandatory

The XIAO ESP32-C3 ships the antenna as a separate part. Without it fitted:

| | RSSI | Result |
|---|---|---|
| No antenna | −90 to −102 dBm | Connect attempts fail with `Connection Failed to be Established / Synchronization Timeout`; a perfect link still delivers no notifications |
| Antenna fitted | −29 dBm | Connects on the first attempt, stable |

A 63 dB difference. **RSSI near −90 dBm means the link is effectively dead.**
Check this before debugging any software.

### 2. Controller firmware must be updated

Model 1914 will advertise BLE HID `0x1812`, accept a connection, complete
encryption, serve GATT reads and execute output writes — and still never send a
single input notification. That is the signature of the known-bad firmware
`5.13.3143.0`.

Update via a **Windows PC** (Xbox Accessories app, connected over USB) or an
Xbox console. There is no Mac path. `wallem89/esp-xbox-controller-rs` states the
same requirement and warns specifically against installing `5.13.3143.0`.

## Root causes found

### `bt-hci` panics on an oversized command response

```
PANIC at bt-hci-0.6.0/src/controller.rs:330:
range end index 2 out of range for slice of length 0
```

Model 1914 sends a connection parameter update request shortly after pairing.
Handling it makes TrouBLE issue `LeConnUpdate`, which declares a **zero-length**
response buffer, while the ESP32-C3 controller returns 2 bytes. `bt-hci` slices
the caller's buffer to the response length and aborts. With `panic = "abort"`
the MCU dies and the board stops responding.

Fixed by vendoring `bt-hci` and clamping the copy to the buffer the caller
allocated. See `vendor/bt-hci/` and the patch note in `docs/research.md`.

### HID notifications carry a Report ID prefix

Under HOGP, a Report characteristic with a Report Reference descriptor
prepends the Report ID to **notification** values but not to **Read Response**
values. `ReportMap::decode` required an exact length match, so every
notification would have been rejected as `ShortReport`. Both shapes are now
accepted, with the leading byte checked against the parsed Report ID.

This was a latent bug: it did not cause the original silence, but it would have
dropped every report once notifications started arriving.

## Controller layout as observed on hardware

Decoded from the live Report Map (283 bytes):

| Field | Usage | Encoding |
|---|---|---|
| Circle pad X / Y | `0x30` / `0x31` | 2 × 16-bit signed, bits 0–31 |
| C-stick Z / Rz | `0x32` / `0x35` | 2 × 16-bit signed, bits 32–63 |
| Brake (LT analog) | Simulation `0xC5` | 10-bit, 0..1023, bits 64–79 |
| Throttle (RT analog) | Simulation `0xC4` | 10-bit, 0..1023, bits 80–95 |
| Hat | Generic Desktop `0x39` | 4-bit, null state 0, bits 96–99 |
| Buttons | Button page, usages 1–15 | 15 × 1-bit, bits 104–118 |
| Consumer | Consumer `0xB2` `0x00` | 1-bit, bit 120 |

Attributes agree: input Report 30 (CCCD 31), output Report 34. The independent
`esp-xbox-controller-rs` reference selected the identical handles on the same
controller, which is what confirmed our GATT discovery was correct.

**Rumble payload.** The output Report must use actuator mask `0x0f` with all
four magnitude bytes set. A partial mask (`0x03`, triggers zeroed) is accepted
by the characteristic and returns `Ok` but produces **no vibration at all**.

### Button usage order

This controller does **not** follow the conventional HID order. Usages 3, 6, 9
and 10 are unassigned, which shifts every later button. The first alpha shipped a
table assuming `1 B, 2 A, 3 Y, 4 X, 5 L`, so the Y button (usage 5) rendered as
`L` — visible in the log as `raw=0x0010 -> L`. The verified order is:

| Usage | Bit | Controller | 3DS |
|---|---|---|---|
| 1 | 104 | A | A |
| 2 | 105 | B | B |
| 4 | 107 | X | X |
| 5 | 108 | Y | Y |
| 7 | 110 | LB (L1) | L |
| 8 | 111 | RB (R1) | R |
| 11 | 114 | View | SELECT |
| 12 | 115 | Menu | START |
| 13 | 116 | Guide | — |
| 14 | 117 | LSB click | — |
| 15 | 118 | RSB click | — |

Confirmed two ways: by decoding the device's own 283-byte Report Map, and
against the independent `esp-xbox-controller-rs` decoder, which agrees byte for
byte. The map is now a test fixture, so this cannot silently regress.

### Analog triggers

LT/RT are **not** on the Button page. They arrive on the Simulation page as
10-bit axes (Brake `0xC5`, Throttle `0xC4`) and are thresholded at 25% of full
scale into ZL/ZR. L1/R1 are the digital bumper buttons and map to L/R.

Two separate defects made triggers do nothing:

1. The parser only retained fields on the Button and Generic Desktop pages and
   **silently discarded** the Simulation page, so no trigger field ever reached
   the decoder.
2. The unipolar 0..1023 axis must not go through `normalize()`, which is built
   for signed bipolar sticks: it rebases to centre at 0 and applies a dead zone,
   mapping a resting trigger to the opposite extreme so only a full press
   registered.

## Open issues

1. **Periodic disconnects — fix applied, awaiting hardware confirmation.** The
   controller sends an LE Connection Parameter Update request shortly after
   pairing; the ESP32-C3 answers `LeConnUpdate` with `Command Disallowed`, and
   upstream trouble-host returned before replying at all. An unanswered request
   makes the controller drop the link about a minute later — 18 consecutive
   failures were logged, matching the observed symptom. Patched in
   `vendor/trouble-host` to fall back to replying over L2CAP signalling, which
   every controller accepts. Not yet re-tested on the board.
4. **The AP has never had a client associate**, so the UDP transmit path has not
   been observed draining. `queued=1` with a rising timeout count is the expected
   result while nothing is on the subnet: `embassy_net` cannot resolve
   `192.168.4.2` over ARP, so the socket buffer never drains.
5. `Signal::signal` replaces the pending value, so the selected peer is the
   **last** qualifying advertisement in a 15 s window, not the first.
6. The image carries `esp_app_desc` version `0.0.0`.

## Static memory layout

From the linked ELF (`debug = 2`, hence the large on-disk size; the flash image
is 841 KB).

| Region | Used | Available |
|---|---|---|
| DRAM (`.data` + `.data.wifi` + `.bss` + `.stack`) | 258,396 B | 319,488 B |
| IRAM (`.trap` + `.rwtext` + `.rwtext.wifi`) | 60,756 B | 304,128 B |
| Flash `.text` | 665,632 B | 4 MB |
| Flash `.rodata*` | 96,416 B | 4 MB |
| `.dram2_uninit` (reclaimed heap) | 66,352 B | 65,536 B requested |

DRAM ends exactly at the region boundary, so there is no headroom for a second
heap or a larger stack.

## Method notes

Several wrong conclusions were reached this session by inferring from partial
evidence rather than measuring. Recorded so they are not repeated:

- **RSSI was available and unexamined.** −90 dBm was in the reference
  implementation's log early on. The missing antenna was the largest single
  cause of failure and was not noticed until many code changes had been made.
- **Two independent implementations failing identically was the signal worth
  trusting.** When our firmware and `esp-xbox-controller-rs` both received zero
  notifications with identical handles, the fault was below our code. Flashing
  the reference cost one build and settled a question that a dozen code changes
  had not.
- **A third-party analysis recommended lowering the supervision timeout**, which
  would have reduced link tolerance and made matters worse. Recommendations
  should be checked against the logs rather than applied on authority.

The most useful diagnostic additions were cheap and should have come first: a
report counter, a raw-bit log, and an ATT-layer notification probe.