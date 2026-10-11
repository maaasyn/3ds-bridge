# Upstream research

Two parts: the protocol and dependency work done before any hardware existed
(the first session), and the controller findings that only measurement could
produce (later). Where this document originally recorded guesses that hardware
testing disproved, the correction is stated rather than deleted.

## Protocol

Read [Luma's receiver](https://github.com/LumaTeam/Luma3DS/blob/master/sysmodules/rosalina/source/input_redirection.c)
and [jojo8356's protocol module](https://github.com/jojo8356/InputRedirectionClient/blob/main/src/domain/protocol.rs)
plus its [button mapper](https://github.com/jojo8356/InputRedirectionClient/blob/main/src/domain/input_mapper.rs).
The implementation here is independently written around the wire format, without
copying the client's GUI, `std`, gamepad or network dependencies.

Each UDP datagram is five little-endian u32s, addressed to port 4950:

| Offset | Value |
|---|---|
| 0 | 12 active-low bits: A, B, Select, Start, Right, Left, Up, Down, R, L, X, Y |
| 4 | Released touch: `0x02000000` |
| 8 | Circle X in bits 0–11, Y in bits 12–23; neutral `0x007ff7ff` |
| 12 | CPP magic `0x81`; ZR bit 9; ZL bit 10; rotated X byte 2, Y byte 3 |
| 16 | Interface buttons, zero in this application |

Circle travel uses ±1488 around 2048 except the canonical neutral. C-stick
coordinates are biased by 128 after rotation by 45° and scaled by 127. The
implementation uses a fixed-point approximation of 1/sqrt(2), clamps before
packing and avoids floating-point dependencies. It does not copy the reference
client's cast-before-clamp behavior at overflowing stick diagonals.

Luma source initializes neutral remote state, accepts 20-byte packets and does
not implement a remote-input inactivity timeout. The sender must release inputs
explicitly. UDP queue success is not receiver delivery evidence.

For console setup, inspected [miscellaneous menu](https://github.com/LumaTeam/Luma3DS/blob/master/sysmodules/rosalina/source/menus/miscellaneous.c)
and [wireless control](https://github.com/LumaTeam/Luma3DS/blob/master/sysmodules/rosalina/source/menus/sysconfig.c).

## Released dependency compatibility

| Crate | Selected version | Evidence |
|---|---|---|
| esp-hal | 1.0.0 | [Versioned HAL docs](https://docs.espressif.com/projects/rust/esp-hal/1.0.0/esp32c3/esp_hal/index.html) |
| esp-radio | 0.17.0 | [Manifest](https://docs.rs/crate/esp-radio/0.17.0/source/Cargo.toml): esp-hal 1.0, bt-hci 0.6, net-driver 0.2, RTOS driver 0.2 |
| esp-rtos | 0.2.0 | [Manifest](https://docs.rs/crate/esp-rtos/0.2.0/source/Cargo.toml.orig): HAL 1.0, executor 0.9, RTOS driver 0.2 |
| TrouBLE | 0.5.0 | Resolved, compiled and **run on hardware**; vendored under `vendor/trouble-host` with three documented extensions |

This table originally ended with the caveat "not yet resolved or compiled
locally". That is no longer true: the stack builds, flashes, and runs. The
remaining uncertainty is behavioural, not structural.

The current Git branches were also inspected: [esp-hal](https://github.com/esp-rs/esp-hal)
and [TrouBLE](https://github.com/embassy-rs/trouble). At inspection their radio/host
manifests referred to different bt-hci minor versions (0.9 and 0.10). The current
TrouBLE ESP example also uses Git patches. Copying these examples into a project
using released crates would not verify compatibility.

## Verified radio APIs

- [esp-radio init](https://docs.espressif.com/projects/rust/esp-radio/0.17.0/esp32c3/esp_radio/fn.init.html): takes no arguments and requires a scheduler first.
- [esp-rtos setup](https://docs.espressif.com/projects/rust/esp-rtos/0.2.0/esp32c3/esp_rtos/index.html): `start(timer, software_interrupt0)` and `#[esp_rtos::main]`; do not enable executor arch features.
- [Wi-Fi new](https://docs.espressif.com/projects/rust/esp-radio/0.17.0/esp32c3/esp_radio/wifi/fn.new.html): controller reference, WIFI peripheral, configuration; returns controller and interfaces.
- [Wi-Fi controller](https://docs.espressif.com/projects/rust/esp-radio/0.17.0/esp32c3/esp_radio/wifi/struct.WifiController.html): `set_config(&ModeConfig)`, `start_async`, `stop_async`, `wait_for_event`.
- [AP configuration](https://docs.espressif.com/projects/rust/esp-radio/0.17.0/esp32c3/esp_radio/wifi/struct.AccessPointConfig.html): SSID/password/auth/channel builders.
- [BLE connector](https://docs.espressif.com/projects/rust/esp-radio/0.17.0/esp32c3/esp_radio/ble/controller/struct.BleConnector.html): `new(&controller, BT, config)` and bt-hci Transport implementation. This is not itself a BLE host.
- [Upstream AP example](https://github.com/esp-rs/esp-hal/blob/main/examples/wifi/embassy_access_point/src/main.rs): demonstrates DHCP feasibility via edge-dhcp; its newer radio API was not copied into the pinned source.

## What hardware changed

The "what remains blocked" section below was written before any board was
flashed. Three of its open questions are now settled by measurement, and its
main open question was answered in the direction it suspected.

**Descriptor discovery did need a Rust-only TrouBLE extension**, as suspected.
Upstream selecting by UUID is insufficient: this controller exposes several
`0x2A4D` Report characteristics, and the input one can only be identified by
reading its Report Reference descriptor. Implemented in
`vendor/trouble-host` and documented in its `BRIDGE-PATCH.md`.

**Reference implementation.** `wallem89/esp-xbox-controller-rs` was built and
flashed for comparison. It selected the identical handles (input 30, CCCD 31,
output 34). When it also received zero notifications, the fault was below our
code. Two independent implementations failing identically was the evidence that
settled the question.

**bt-hci needed a real fix, not a version bump.** The controller's LE Connection
Parameter Update request panicked `bt-hci 0.6.0`: it issues `LeConnUpdate` with
a zero-length buffer while the ESP32-C3 returns 2 bytes. Under `panic = "abort"`
this kills the board. Vendored and patched; see `vendor/bt-hci/BRIDGE-PATCH.md`.

**Two causes of silence, neither in software.** The XIAO external antenna is
separate and mandatory: without it the radio sits at -90 to -102 dBm versus
-29 dBm with it. And controller firmware `5.13.3143.0` advertises BLE HID,
completes pairing and serves GATT, but never sends an input notification.
Update it with Xbox Accessories on Windows or a console.

**A claim from an external analysis that was wrong.** A recommendation to
shorten the BLE supervision timeout would have reduced link tolerance and made
the periodic disconnects worse. It was not applied. Recommendations should be
checked against logs rather than taken on authority.

## What remains blocked

The original text, retained because the reasoning still applies and the
question has since been answered on hardware:



No evidence was found that the overall bare-metal architecture is impossible:
esp-radio exposes ESP32-C3 Wi-Fi/BLE/coex features; TrouBLE advertises a central
role and a GATT client. However, full pinned GATT descriptor discovery, security
and reconnection API verification could not be completed. Repeated retrieval of
the 0.4.0 source and detailed pages failed. Newer GATT docs expose characteristic
lookup by UUID; that alone is insufficient for selecting among multiple HID
Report characteristics. Actual source inspection is required before deciding
whether a small Rust-only TrouBLE extension is necessary.

Alternatives within bare-metal Rust include patching TrouBLE's ATT/GATT client
to expose descriptor enumeration or selecting another mutually compatible
released radio/host pair. Neither justifies switching to ESP-IDF or treating
the first Report characteristic as input. No such patch or alternative has
been validated here.
