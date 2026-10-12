# 3DS Bridge

Bare-metal Rust (`no_std`) firmware for a Seeed XIAO ESP32-C3:
**Xbox BLE controller → ESP Wi-Fi access point → Luma3DS InputRedirection**.
Uses esp-hal, esp-radio coexistence, Embassy and TrouBLE. No Arduino, ESP-IDF
application runtime or C application code. Target: `riscv32imc-unknown-none-elf`.

Controller input and movement on the 3DS have been confirmed by the user.
This is an alpha; see [validation](docs/validation.md) for hardware evidence and
remaining checks. The supported controller profile is Xbox Wireless Model 1914.

## Hardware and setup

- Fit the XIAO's external antenna. Earlier bring-up measured very poor reception
  without it.
- Update the Xbox controller firmware using Xbox Accessories on Windows or an
  Xbox console. The original tested firmware paired but sent no HID notifications.
- Use a New Nintendo 3DS with Luma3DS and enable wireless.

The ESP creates **3DS-Bridge**, password **12345678**, WPA2-AES on channel 6.
It allows one Wi-Fi client. Connect the **3DS directly to the ESP**, not your home
router. Keep other devices off this AP.

1. Save a 3DS connection to this network with **automatic IP and automatic DNS**.
   DHCP assigns `192.168.4.2/24`; the ESP is `192.168.4.1`.
2. Save despite the failed Internet test. This AP provides no Internet, DNS
   resolver or NAT. InputRedirection uses an IP address and needs no DNS.
3. From HOME, open Rosalina with **L + Down + Select**. Use **System configuration
   → Control Wireless connection** to force the saved bridge slot if necessary.
4. Enable **Miscellaneous options → Start InputRedirection**.
5. Put the Xbox controller into pairing mode for the first connection. Look for
   `HID ready` and `Settings saved: ... bonded=true` in the log.

Manual IP fallback: `192.168.4.2`, subnet `255.255.255.0`, gateway and primary DNS
`192.168.4.1`, proxy disabled. DHCP advertises that same gateway/DNS with a
600-second lease; it does not make the Internet test succeed. Restart
InputRedirection after changing networks because Luma binds to the current IP.

## Controls and persistence

Default mappings:

| Xbox | 3DS |
|---|---|
| A / B / X / Y | Same letters |
| LB / RB | L / R |
| LT / RT | ZL / ZR at 25% travel |
| View / Menu | Select / Start |
| Left / right stick | Circle Pad / C-Stick |
| Guide | HOME |
| Share | L + Down + Select (default Rosalina shortcut) |

**Hold both stick clicks (L3 + R3) for two seconds**, then release both, to toggle
A↔B and X↔Y. Swap ON matches Nintendo's physical layout with the default profile.
The shortcut sends neutral input while held and cannot repeat until both clicks
are released. Timing works even when no new HID report arrives.

The swap setting and one controller bond are saved to flash. Wait for
`Settings saved` before removing power (changes are delayed by 500 ms to combine
updates). On restart the firmware restores the swap and bond and first attempts
the remembered controller. Turn the controller on; first pairing or recovery may
still require its pairing button. Wi-Fi credentials are compiled constants and
are recreated on every boot; the console stores its own network configuration.

Use **`mise run forget`** to erase the saved bond and swap preference and flash the
firmware. Stop serial capture first, then pair the controller again. This is also
recovery when the controller has forgotten its side of a bond. Normal flashing
preserves settings; a whole-chip erase does not. The latest persistence hardware
verification is recorded in [validation](docs/validation.md).

## Build, flash and log

Install rustup stable with the RISC-V target, espflash and mise. Host logging needs
Python 3 and pyserial (`python3 -m pip install --user pyserial==3.5` where supported).
Validated Rust toolchain: 1.97.1. `tools/rust.sh` selects rustup proxies ahead of
Homebrew Rust, which may lack the embedded target.

```sh
rustup target add --toolchain stable riscv32imc-unknown-none-elf
cargo install espflash --locked
mise run build
mise run flash
mise run log
```

| Command | Purpose |
|---|---|
| `mise run build` | Locked/offline release firmware build |
| `mise run flash` | Build and flash with the reserved settings partition |
| `mise run test` | Formatting, clippy, core/vendor and logger tests |
| `mise run log` | Foreground USB capture; Ctrl-C releases the port |
| `mise run log -- --reset` | Explicitly reset before capture |
| `mise run forget` | Erase persistent settings and flash |

Default port: `/dev/cu.usbmodem1101`; override with `PORT=/dev/cu.usbmodemXXXX`.
Logs always go to `/tmp/3ds-bridge/device.log`, rotating at 2 MiB with three
backups (8 MiB total). `tail -F /tmp/3ds-bridge/device.log` follows rotation.
Capture retries after USB disconnect; duplicate readers are rejected. It does not
implicitly reset or flash. Stop the logger before flashing.

Firmware commands must run inside `firmware/` to load target/linker settings.
The custom `firmware/partitions.csv` reserves the last 8 KiB of 4 MiB flash.
Use the mise flash task or `cargo run` from `firmware/`; do not replace the
partition table with espflash defaults. Firmware refuses settings writes if the
reserved partition is missing. Flash writes use Espressif ROM routines and brief
critical sections; they are not asynchronous, despite running in their own task.
Records append across two sectors with CRC and a final commit word. Unchanged
settings do not write. Keys are stored unencrypted in device flash and omitted
from application logs and the vendor bond/identity log calls.

## Debugging

- `Wi-Fi client joined/left`: association, MAC and disconnect reason; not proof
  of an IP address or a received input packet.
- `DHCPDISCOVER → DHCPOFFER`, `DHCPREQUEST → DHCPACK`: lease negotiation. A log
  describes a constructed reply; queue failures are logged separately.
- `UDP health`: queued packets per window, errors and association. Input sends
  pause while no Wi-Fi client is associated. Stalled progress with an associated
  client suggests target IP/ARP trouble; queue success is not a receipt ACK.
- `BLE health`: connected uptime, input reports and output keepalives.
- `Mapping: face swap ON/OFF` and `Settings saved`: live mode and durable save.

A pause during Rosalina's forced connection attempt is possible; a failed slot
message is not successful offline operation. InputRedirection `0xffffffff` can
arise during socket setup and is not a precise diagnosis by itself.

## Code layout

- `core/`: HID decoding, physical controller state, remapping, hold gesture,
  20-byte 3DS packet encoding, DHCP policy and tested settings journal.
- `firmware/src/main.rs`: startup and 60 Hz UDP input sender.
- `network.rs`, `dhcp.rs`, `diagnostics.rs`: AP lifecycle, leases and Wi-Fi logs.
- `ble.rs`: scanning, connection, pairing, HOGP and reconnection.
- `bonds.rs`, `storage.rs`: explicit bond conversion and single flash owner.
- `config.rs`: compile-time mapping profile; custom assignments, chords, dead
  zones, trigger threshold, stick selection/inversion. The runtime toggle swaps
  A/B and X/Y source assignments relative to this profile.
- `vendor/*/BRIDGE-PATCH.md`: exact local TrouBLE and bt-hci modifications.
- `docs/history/`: historical bring-up records, not current instructions.

The HID parser supports one input report ID, variable absolute buttons/axes,
hats, Simulation Brake/Throttle and Xbox Share. It accepts bare HOGP reports or
one matching Report ID prefix. Other gamepads may need a different physical
button profile. Bluetooth Classic, passkey pairing and arbitrary HID layouts
are unsupported. Static profiles `LABELS` and `POSITIONS` are in `remap.rs`.

Wi-Fi-only simulation: from `firmware/`, run
`../tools/rust.sh build --release --locked --no-default-features --features simulate`.
It sends automatic A presses after ten seconds; use only for deliberate testing.

Espressif radio binary blobs are linked by esp-radio. The image-metadata crate
is Rust, but standard espflash supplies an Espressif binary second-stage bootloader.
No ESP-IDF application SDK/runtime is linked. Loss of power/network cannot deliver
neutral; stop InputRedirection if input remains held. BLE disconnects send neutral
while Wi-Fi is available.
