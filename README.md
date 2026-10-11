# 3DS Bridge

**Status: `0.1.0-alpha.1`.** Alpha, not a release. Controller input is verified
on hardware; the 3DS half is not yet exercised. See
[validation](docs/validation.md) for exactly what has and has not been tested.

Bare-metal `no_std` Rust firmware for Seeed XIAO ESP32-C3. BLE HID gamepad →
Wi-Fi SoftAP → Luma3DS InputRedirection. No ESP-IDF application runtime,
Arduino, or C application code. Uses esp-hal, esp-radio with coexistence,
esp-rtos/Embassy and TrouBLE.

The combined firmware compiles and links for `riscv32imc-unknown-none-elf` and
has been flashed to an XIAO ESP32-C3 that boots to the AP and BLE scanner.

## Daily commands

[mise](https://mise.jdx.dev) drives the common tasks. Run `mise tasks` to list
them.

| Command | Does |
|---|---|
| `mise run build` | Build the firmware (release, locked, offline) |
| `mise run flash` | Build, then flash to the board |
| `mise run log` | Capture serial output to `logs/latest.log` |
| `mise run log-follow` | Capture and stream to the terminal at once |
| `mise run log-clear` | Start a fresh `logs/latest.log` |
| `mise run test` | fmt check, clippy with `-D warnings`, and the test suite |

The log path is always `logs/latest.log`, so `tail -f logs/latest.log` keeps
working across sessions. Each run appends a timestamped session header rather
than truncating. Override the port with `PORT=/dev/cu.usbmodemXXXX mise run log`;
the script tells you the right value if the device is missing.

`log` and `log-follow` need `pyserial` (`python3 -m pip install --user pyserial`)
and reset the board, so the capture starts at boot.

## Build and flash

```sh
rustup target add --toolchain stable riscv32imc-unknown-none-elf
cargo install espflash --locked
cd firmware
cargo +stable fmt --all --check
cargo +stable check --locked
cargo +stable build --release --locked
espflash flash --port /dev/cu.usbmodem1101 --monitor target/riscv32imc-unknown-none-elf/release/three-ds-bridge
```

Use stable Rust 1.88 or newer (validated with 1.97.1). Run firmware commands
**inside `firmware/`** so Cargo loads its target and linker configuration.
On other systems select the appropriate serial port. If auto-reset fails, hold
BOOT, tap RESET, release BOOT, retry.

## Before anything works: two hardware requirements

Both fail the same misleading way — the bridge connects, pairs, reads GATT and
then delivers **no input at all**. Check these before debugging software.

1. **Fit the XIAO external antenna.** The board ships it separately. Without it
   the radio sits near the noise floor (measured −90 to −102 dBm versus −29 dBm
   with it) and connections fail or carry nothing.
2. **Update the controller firmware.** Xbox Model 1914 on `5.13.3143.0`
   advertises BLE HID and accepts connections but never sends input
   notifications. Update with the **Xbox Accessories app on a Windows PC**
   (connect over USB) or an Xbox console; there is no Mac path.

`espflash monitor` needs a real terminal and fails with `Failed to initialize
input reader` when piped, which is why `mise run log` exists: it reads the port
directly and toggles DTR/RTS to reset the board.

Until a client has associated with the AP, the periodic log reads
`UDP queued=1, queue errors/timeouts=N` with N growing. That is expected:
`embassy_net` cannot resolve `192.168.4.2` over ARP until something answers, so
the socket transmit buffer never drains. Treat a rising `queued` counter with a
client attached as the real signal.

Once a controller is connected, watch pressed buttons with:

```sh
tail -f <logfile> | grep --line-buffered "INFO - input:"
```

`raw=0x....` is the untranslated bit the device sent; the names beside it are
the bridge's interpretation. Both are logged because HID usage numbering is not
standardised across controllers.

The `esp-bootloader-esp-idf` dependency is a Rust image-metadata crate, not an
ESP-IDF SDK/runtime dependency. Standard espflash supplies an Espressif binary
second-stage bootloader. If the prohibition on ESP-IDF includes that bootloader,
this remains a limitation: a Rust replacement bootloader has not been validated.
Espressif radio binary blobs are linked by esp-radio.

For Phase 1 simulation without BLE:

```sh
cargo build --release --locked --no-default-features --features simulate
```

This waits 10 seconds and presses A for 100 ms every four seconds. Normal builds
have BLE enabled and simulation disabled. Do not flash simulation into a console
context where automatic A presses could confirm unwanted actions.

## Pair the gamepad

1. Start the bridge and put a **BLE HID** controller in pairing mode.
2. The bridge scans for HID service 0x1812 or gamepad appearance 0x03c4, connects,
   requests Just Works encryption, reads the Report Map, finds the Input Report
   by its Report Reference descriptor, then enables notifications.
3. Look for `paired` and `HID ready` in serial logs. Once subscribed, controls
   update the latest-input snapshot; UDP transmits it at a target of 60 Hz.
4. On disconnect/error the snapshot becomes neutral. The last peer is retried
   directly after disconnect, then scanning resumes if reconnection fails.

Pairing is NoInputNoOutput. Controllers requiring passkey entry, Bluetooth
Classic, vendor-specific handshakes or unsupported HID layouts are not supported.
Bonds are held in RAM for this boot; after bridge power loss, clear its bond on
the controller/re-enter pairing mode if needed. No flash persistence is claimed.
Pairing is deliberately **non-bondable**: a RAM-only LTK diverges from the
controller's copy after a reconnect and the link fails on a MIC error, so each
session runs a fresh Just Works pairing instead.
The **last** qualifying device advertising during a 15-second scan window wins
(`Signal::signal` overwrites the pending value). Turn other HID devices off
while pairing. BLE connection intervals request 15–30 ms with a 2 s supervision
timeout; the actual controller may negotiate other intervals.

Xbox notes: the Bluetooth-enabled Xbox Wireless Controller advertises a standard
HID gamepad descriptor (Report ID 1, button usages 1=B 2=A 3=Y 4=X, unsigned
8-bit sticks on `X/Y` and `Z/Rz`), so it parses unchanged. It has **no** usages
7/8, so `ZL`/`ZR` never fire from the controller; its `LT`/`RT` land on usages
5/6 as analog axes and are treated as digital `L`/`R` with a near-zero threshold.
To get real `ZL`/`ZR`, map `BUTTONS[4]`/`BUTTONS[5]` to `button::ZL`/`button::ZR`
in `core/src/hid.rs`. An Xbox controller also stays invisible to new hosts
while bonded elsewhere — clear its pairing or hold the wireless button.

## Connect the New 3DS

The firmware source configures WPA2-Personal, channel 6 (2.4 GHz), SSID
`3DS-Bridge`, password `12345678`, AP address `192.168.4.1/24`, one client.
There is no upstream Internet, DNS service, NAT, or DHCP server in this version.
DHCP is feasible in bare-metal Rust using `edge-dhcp` and `edge-nal-embassy`
(the upstream AP example demonstrates it); static addressing keeps the first
bring-up deterministic and fixes the console's unicast destination.

1. In System Settings → Internet Settings → Connection Settings, create or edit
   a connection for `3DS-Bridge`, using WPA2-PSK (AES) and `12345678`.
2. Disable automatic IP assignment and enter:

   | Setting | Value |
   |---|---|
   | IP address | `192.168.4.2` |
   | Subnet mask | `255.255.255.0` |
   | Gateway | `192.168.4.1` |
   | Automatic DNS | No |
   | Primary DNS | `192.168.4.1` |
   | Secondary DNS | `192.168.4.1` |

   DNS fields are placeholders required by the console UI; this bridge does not
   answer DNS and InputRedirection uses no hostname. Leave proxy disabled.
3. Save the connection. An Internet connection test is expected to fail because
   the AP has no Internet. Do not interpret that alone as a local Wi-Fi failure.
4. Return to HOME Menu, enable wireless, and open Rosalina with **L + Down +
   Select**. In **System configuration → Control Wireless connection**, select
   the saved connection slot to force a local connection. Older Luma versions
   may use different menu wording.
5. In **Miscellaneous options → Start InputRedirection**, start redirection.
   Wait until the system has fully booted before doing so.
6. The bridge sends to `192.168.4.2:4950`. If the console IP changes, change
   `CONSOLE` in `firmware/src/main.rs` and rebuild. Restart InputRedirection after
   changing networks because Luma binds the socket to its current address.

These steps follow Luma's menu/source behavior; they were not tested on a console.
Some software changes or disables networking. Repeat the local connection and
InputRedirection setup when necessary.

## Supported HID layout

The bounded, allocation-free parser accepts a Generic Desktop Gamepad/Joystick
Application Collection with one Input report ID (up to 64 payload bytes, 48
recognized fields, Report Map under 1024 bytes):

- Absolute variable buttons and signed/unsigned 1–16-bit axes.
- Left stick X/Y; right stick Rx/Ry or Z/Rz; 6% axial dead zone.
- Eight-way hat with null state or discrete D-pad usages.
- Button usages 1→B, 2→A, 3→Y, 4→X, 5→L, 6→R, 7→ZL, 8→ZR,
  9→Select, 10→Start. Edit `core/src/hid.rs` for controller-specific labels.

Analog trigger axes, multiple Input IDs, arrays, relative controls and long HID
items are rejected. Output and Feature reports may coexist. The local TrouBLE
extension distinguishes repeated 0x2A4D characteristics using 0x2908 descriptors;
it does not assume that the first Report characteristic is input.

The bridge holds the last valid input until another notification or disconnect;
it does not release a held button solely because an event-driven gamepad is quiet.
Luma does not clear inputs when UDP stops: bridge power loss or complete Wi-Fi
failure cannot deliver neutral. Stop InputRedirection to clear that situation.

## Source and tests

- `core/`: pure Rust packet encoder, HID parser and 17 host tests.
- `firmware/src/main.rs`: AP, Embassy network runner and 60 Hz UDP sender.
- `firmware/src/ble.rs`: central, pairing, discovery, input and reconnection.
- `vendor/trouble-host/`: published 0.5.0 with bounded HID descriptor discovery,
  output-Report lookup and notification logging; see `BRIDGE-PATCH.md`.
- `vendor/bt-hci/`: published 0.6.0 with a one-line fix that stops a controller
  returning more bytes than a command's buffer from panicking the board; see
  `BRIDGE-PATCH.md`.
- `firmware/Cargo.lock`: complete pinned firmware resolution.

```sh
cargo fmt --all --check
cargo check --offline
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
```

The root workspace tests the dependency-free core on the host. Firmware is a
separate workspace. Serial counters measure queueing, not UDP delivery ACKs.
End-to-end latency and gamepad compatibility require physical testing.
