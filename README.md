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

Run these from the repository root:

| Command | Action |
|---|---|
| `mise run build` | Release firmware build, locked and offline, correct target/linker configuration |
| `mise run flash` | Build and flash (stop the logger with Ctrl-C first) |
| `mise run log` | Stream serial logs to terminal and `/tmp/3ds-bridge/device.log` |
| `mise run log -- --reset` | Explicitly reset the board before streaming |
| `mise run test` | Host tests, logger rotation test, formatting and host/firmware clippy |

Logs rotate at 2 MiB, retaining three backups (`device.log.1` through `.3`):
at most 8 MiB of capture files. Every line has a host timestamp. `tail -F
/tmp/3ds-bridge/device.log` follows rotation. Capture runs in the foreground;
Ctrl-C releases the USB port. Duplicate captures are rejected. A disconnected
USB device is retried every two seconds. Attaching does not deliberately reset
or rebuild/flash the firmware.

Override the serial port with `PORT=/dev/cu.usbmodemXXXX mise run log`.
Logging uses Python 3 with `pyserial` (host tooling only; firmware remains Rust).
Use `python3 -m pip install pyserial` in your Python environment if missing.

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
directly; resetting is an explicit option.

Input UDP sends pause while no Wi-Fi client is associated. After association,
`queued=1` with increasing timeouts can mean `embassy_net` cannot resolve
`192.168.4.2` over ARP. Check DHCP exchange logs and the console address.
A rising queue counter measures local queue progress, not console receipt.

Once a controller is connected, watch pressed buttons with:

```sh
tail -F /tmp/3ds-bridge/device.log | grep --line-buffered "INFO - input:"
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
Pairing is non-bondable: each session requests fresh Just Works encryption;
there is no persistent bond store. Re-enter pairing mode after a power cycle
if the controller will not reconnect. Scan returns when a qualifying report is
received, with a 15-second timeout; advertisements already pending in the
same callback can replace one another. Turn other HID devices off during pairing.
Face buttons map **by label**: Xbox A→3DS A, B→B, X→X, Y→Y. Luma does not
automatically swap the Xbox/Nintendo physical layout. To map by physical position
instead, the bridge would need A↔B and X↔Y swaps.

Initial connection parameters request 15–30 ms intervals and a 5-second
supervision timeout. Peer requests are answered on their original transport
and actual negotiated parameters are logged.

The current button profile targets **Xbox Model 1914**: A/B/X/Y map by label;
LB/RB map to L/R; View/Menu to Select/Start; LT/RT (Simulation Brake/Throttle)
become ZL/ZR at 25% travel. Sticks are unsigned 16-bit in the captured descriptor.
Guide sends HOME; Share sends L + D-pad Down + Select (the default Rosalina
menu shortcut). If you changed Rosalina’s shortcut, restore the default or edit
`button::ROSALINA` in `core/src/protocol.rs`. Stick-click buttons remain unmapped. Other HID devices may need a
separate button profile even if their descriptor parses.

## Remapping

**Runtime shortcut: hold both stick clicks (L3 + R3) for two seconds**, then
release both. This toggles A↔B and X↔Y relative to the configured profile.
With the default LABELS profile, swap ON matches Nintendo button positions;
swap OFF matches printed letters. Serial logs show `Mapping: face swap ON/OFF`.
The hold sends neutral input and toggles only once until both clicks are released.
Selection survives controller reconnection but resets on ESP power/reset; it is
not stored in flash. Timing runs at 60 Hz even without new HID notifications.


The pipeline is `HID report → gamepad::State → remap::Profile → protocol::Input → UDP`.
The decoder preserves physical Xbox buttons (including stick clicks), both analog
triggers and normalized stick positions. It does not assign Nintendo actions.
The remapper applies button assignments, chords, trigger thresholds and dead zones.

Edit `firmware/src/config.rs`, then run `mise run flash`:

```rust
use bridge_core::remap::Profile;
pub const MAPPING: Profile = Profile::LABELS; // Current label-to-label behavior.
// Or: Profile::POSITIONS — swaps A/B and X/Y to match Nintendo positions.
```

Example custom profile (replace the file with this):

```rust
use bridge_core::{gamepad::Button, protocol::button, remap::Profile};
pub const MAPPING: Profile = {
    let mut profile = Profile::LABELS;
    profile.buttons[Button::A as usize] = button::B;
    profile.buttons[Button::B as usize] = button::A;
    profile.buttons[Button::LeftStick as usize] = button::SELECT;
    profile.buttons[Button::Share as usize] = button::L | button::DOWN | button::SELECT;
    profile.trigger_threshold = 16384; // 25% of normalized 0..65535 travel.
    profile
};
```

A zero destination disables an input; OR-ed button bits create a chord. `circle`
and `cstick` choose a left/right/disabled source and optional X/Y inversion.
`dead_zone` is measured in normalized stick units, default 1966 (6% of 32767).
Mappings are stateless, so overlapping assignments release correctly and a
neutral/disconnected gamepad produces neutral output. Configuration is compiled
into firmware; no runtime settings UI or persistent configuration is provided yet.

## Connect the New 3DS

The firmware source configures WPA2-Personal, channel 6 (2.4 GHz), SSID
`3DS-Bridge`, password `12345678`, AP address `192.168.4.1/24`, one client.
The AP runs a bare-metal DHCP server with a single lease: `192.168.4.2/24`.
It advertises gateway and DNS `192.168.4.1`, with a ten-minute renewable lease.
There is no upstream Internet, DNS service or NAT. InputRedirection uses an IP
address directly and does not need DNS.

1. Connect the console to **3DS-Bridge**, password **12345678** (WPA2-AES).
2. Set **Auto-obtain IP Address: Yes** and **Auto-obtain DNS: Yes**. Leave proxy
   disabled. Manual fallback: IP `192.168.4.2`, subnet `255.255.255.0`, gateway
   and primary DNS `192.168.4.1`.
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
- Xbox Button usages 1→A, 2→B, 4→X, 5→Y, 7→L, 8→R,
  11→Select, 12→Start, 13→HOME; other Button-page usages are ignored.
- Xbox Share: Consumer usage 0xB2→L + Down + Select.
- Simulation Brake (0xC5)→ZL, Throttle (0xC4)→ZR, threshold 256/1023.

Multiple Input IDs, arrays, relative controls and long HID items are rejected.
Output and Feature reports may coexist. HOGP normally omits Report IDs; the
parser also accepts an extra matching ID byte when the total length requires it.
Raw-mask diagnostics use the same framing. The local TrouBLE extension selects
Input Reports using their 0x2908 Report Reference descriptors.

The bridge holds the last valid input until another notification or disconnect;
it does not release a held button solely because an event-driven gamepad is quiet.
Luma does not clear inputs when UDP stops: bridge power loss or complete Wi-Fi
failure cannot deliver neutral. Stop InputRedirection to clear that situation.

## Source and tests

- `core/`: HID decoder, controller state, remapping profiles, packet encoder, DHCP policy and 33 host tests.
- `firmware/src/main.rs`: AP, Embassy network runner and 60 Hz UDP sender.
- `firmware/src/ble.rs`: central, pairing, discovery, input and reconnection.
- `vendor/trouble-host/`: published 0.5.0 with bounded HID descriptor discovery,
  output-Report lookup and notification logging; see `BRIDGE-PATCH.md`.
- `vendor/bt-hci/`: published 0.6.0 with bounded command-response copying and corrected
  command-complete return types for remote parameter replies; see
  `BRIDGE-PATCH.md`.
- `firmware/Cargo.lock`: complete pinned firmware resolution.

```sh
cargo fmt --all --check
cargo check --offline
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
```

The root workspace tests the no_std core on the host. Firmware is a
separate workspace. Serial counters measure queueing, not UDP delivery ACKs.
End-to-end latency and gamepad compatibility require physical testing.

### Diagnose a failed console connection

In 3DS System Settings → Internet Settings → Connection Settings, edit the
saved **3DS-Bridge** slot. Under Change Settings enable automatic IP and DNS.
The DHCP server assigns `192.168.4.2`. Save despite the failed
Internet test. From HOME, use Rosalina → System configuration → Control Wireless
connection to force that slot before starting InputRedirection. A pause during
the connection attempt is possible; “Failed to connect to slot” is a failure,
not successful offline operation.

Run `mise run log` before retrying. Diagnostic lines distinguish:

- `Wi-Fi client joined`: MAC and association ID, not proof of a configured IP.
- `Wi-Fi client left`: MAC and the numeric radio disconnect reason.
- `Wi-Fi health`: AP link, local IPv4 readiness, client association and event
  queue overflow flag. Local IPv4 readiness refers to the ESP, not the console.
- `UDP health`: packets queued during the last window and concrete send errors.
  No progress while a client is associated suggests the expected target is not
  answering ARP; check for DHCP OFFER/ACK logs or verify its manual address. Queue progress is not a delivery ACK.

Only one Wi-Fi client is allowed. Disconnect phones/computers from this AP while
connecting the 3DS. Event callbacks copy into a bounded queue; serial formatting
runs in an Embassy task, outside the radio callbacks. Association state assumes
this single-client configuration. Authentication failures before association may
not produce a join event; these logs are not a full wireless packet capture.

DHCP uses pinned `edge-dhcp` 0.6.0 with default features disabled, directly over
our existing Embassy UDP sockets. No second executor/network adapter is needed.
Initial replies use IP/Ethernet broadcast (including clients without the broadcast
flag); renewals with an existing IP use unicast. Relay clients are unsupported.
`DHCP ... -> DHCPACK` means the reply was constructed; a subsequent queue error
means it was not queued. It is not proof the console accepted the lease. A different
client may have to wait for the single ten-minute lease to expire or reset the ESP.

The DHCP wrapper corrects edge-dhcp 0.6.0’s broadcast flag bit at the wire boundary
(0x8000 per RFC 2131), covered by a raw-byte regression test.

Mise build/test tasks use `tools/rust.sh` to select rustup stable even when Homebrew
Rust comes first in the shell PATH.
