# Validation record

Updated 2026-10-12. Previous session details are preserved in
[the historical bring-up record](history/2026-10-12-bringup.md).

## Environment and hardware

- macOS arm64; rustc/cargo 1.97.1; espflash 4.3.0.
- XIAO ESP32-C3 rev 0.4, 4 MB flash, `/dev/cu.usbmodem1101`.
- Target: `riscv32imc-unknown-none-elf`; Rust no_std firmware; esp-hal 1.0.0,
  esp-radio 0.17.0 (Wi-Fi/BLE/coex), Embassy, TrouBLE 0.5.0, bt-hci 0.6.0.
- Intended gamepad: Xbox Wireless Controller Model 1914, address
  `14:CB:65:B5:9F:03`. Its exact updated firmware version is unknown.
- The earlier session required attaching the XIAO antenna and updating the
  controller firmware before notifications flowed. These were reported hardware
  findings; neither operation was repeated during this review.

## Current verification

| Check | Result |
|---|---|
| Host formatting / clippy with `-D warnings` | Passed |
| Firmware formatting / clippy with `-D warnings` | Passed |
| Core tests | 21 passed |
| bt-hci library tests, including reply return-buffer regression | 70 passed |
| Host logger rotation regression | Passed |
| Combined release build, locked/offline | Passed |
| Wi-Fi-only simulation cargo check | Passed |
| Flash and reset | Completed; image 849,520 bytes at initial review flash |
| Boot / AP / BLE scanner | Verified in timestamped serial capture |
| UDP full-queue scheduling | Measured, details below |
| Physical A/B/X/Y, bumpers, View/Menu, LT/RT on new firmware | Pending controller connection and individually identified presses |
| 10+ minute connected sustained-input stability | Pending; scanning time does not count |
| 3DS association / actual UDP receipt / InputRedirection | Not tested |

The logger is `mise run log`, with a fixed path `/tmp/3ds-bridge/device.log` and
2 MiB rotation plus three backups (8 MiB maximum capture storage). Historical
captures under `/tmp/srvenv/` and `logs/` were preserved, not deleted.

## 1. Button mapping

The checkout already contained the Model 1914 mapping correction when this
review started. The earlier generic table maps usage 5 to L, explaining Y→L.
The Xbox profile maps usages 1/2/4/5 to A/B/X/Y; 7/8 to L/R; 11/12 to
Select/Start. A HID descriptor supplies usage numbers and bit positions, **not
physical label names**: descriptor/reference-decoder agreement is not a substitute
for pressing the actual buttons.

This review also fixed two residual faults:

- The table had 15 entries but accepted usage 16, an out-of-bounds panic path.
  The unsupported usage now has a zero mapping and a regression test.
- `raw_buttons` did not strip the optional Report ID while `decode` did.
  Both now use the same length/ID validation, with all 15 Xbox usages checked
  in bare and prefixed reports. A diagnostic raw mask can no longer disagree
  simply because the report has a prefix.

The captured 283-byte Report Map is a host-test fixture. All face-button and
View/Menu fixture tests pass. Hardware verification remains open; compound
historical input lines do not isolate which physical button generated each bit.

## 2. Triggers

The existing correction retains Simulation-page Brake 0xC5 (LT) and Throttle
0xC4 (RT), thresholding raw unipolar 0..1023 values to ZL/ZR at 256 and above.
These are separate from digital LB/RB. The earlier implementation discarded
Simulation fields; this was not the face-button table bug. Both are HID decode
issues, but separate defects.

New boundary tests cover 0, 255, 256 and 1023 in bare and prefixed packets.
Physical partial/full trigger travel and release remain pending.

## 3. Disconnect investigation

### Evidence and corrected protocol handling

`/tmp/srvenv/map2.log` includes explicit **L2CAP** parameter requests:
`interval_min=6, interval_max=6, latency=0, timeout=300` (7.5 ms, 3 seconds),
followed by `Command Disallowed`. Most recorded disconnects were remote-initiated;
a remote termination reason alone does not establish host starvation.

The old TrouBLE path chose how to reply based on controller capability flags,
not the request's origin. Its fallback generated a new L2CAP identifier and could
send a second reply on a different transport. That was not a valid general fix.

The replacement:

1. Preserves request origin and the original L2CAP identifier in the event.
2. Uses LE Remote Connection Parameter Request Reply directly for HCI requests.
3. Uses LE Connection Update plus an L2CAP response echoing the request ID for
   L2CAP requests; failed updates are rejected, not falsely accepted.
4. Preserves interval maximum instead of accidentally copying minimum twice.
5. Corrects bt-hci's positive and negative remote-reply definitions to synchronous
   Command Complete commands returning the two-byte connection handle.

Both vendor patch records describe the implementation. The old response-copy
clamp remains defensive, but it is no longer described as the protocol fix.

### UDP starvation hypothesis

Source inspection: `embassy-net` 0.7.1 `poll_send_to` returns `Poll::Pending` and
registers a waker on BufferFull; it does not spin. `with_timeout(3 ms, send_to)`
yields to Embassy. One queued packet plus growing timeouts is consistent with
an unresolved 192.168.4.2 ARP neighbor and a one-packet TX buffer.

Hardware measurement from the review build, AP active, **no gamepad connected**:
queued=1, timeouts increased by about 601 per 10-second window; post-startup
maximum scheduling lateness was around 0.5–1.4 ms, maximum send elapsed time
around 3.5–4 ms. Across 27 windows, excluding startup, the recorded maxima
were **1,560 µs scheduling lateness and 5,507 µs send elapsed time**. Startup had a one-time ~872 ms delay during radio initialization.
These measurements do not support sustained seconds-long UDP blocking. They do
not prove coexistence stability under controller input or delivery to a 3DS.
The original UDP path is deliberately retained during the parameter-reply
experiment to avoid attributing an improvement to two simultaneous fixes.

### Other variables

Initial interval request remains 15–30 ms, latency 0, supervision 5 seconds.
Actual accepted peer parameters are now logged. Default pool remains 16 packets
of 251 bytes; historical negotiated ATT MTU was 23, sufficient for a 16-byte
input report plus ATT header. No evidence yet identifies credit exhaustion as
the cause. Per-notification DEBUG tracing is disabled by default (INFO logging).
One-second zero-rumble output writes remain during this controlled experiment;
BLE link supervision itself does not require application keepalive writes.

No ten-minute success is claimed until the gamepad is connected and sustained
input is observed. `BLE health` logs now record session uptime, report count and
keepalive count so reconnects cannot silently count toward a single session.

## 4. Repository cleanup

- Removed the empty tracked `file.` artifact and obsolete `coex-check` alias.
- Mise firmware build runs inside `firmware/`, so its target/linker configuration
  is loaded (a root `--manifest-path` alone did not load that configuration).
- One foreground logger replaces duplicated embedded Python/background PID code;
  no implicit build or reset during normal capture.
- Root test task covers host and firmware formatting/lints, core tests, vendor
  command regressions and bounded log rotation.
- Removed dead L2CAP response helpers; updated both vendor patch records.
- Corrected README mapping, trigger, bond, timeout, scan and logging descriptions.

## 5. Logging and remaining hardware procedure

Run `mise run log`; use Ctrl-C before flashing. `mise run log -- --reset`
explicitly resets. The logger rejects a second logger, retries USB reconnection,
adds host timestamps, strips ANSI colours and rotates bounded files. `tail -F`
follows rotation; `tail -f` may remain on a renamed backup.

Required next hardware evidence: turn on the Xbox in pairing mode, wait for
`HID ready`, press A/B/X/Y/LB/RB/View/Menu/LT/RT individually with releases,
and identify that sequence in the capture. Then exercise sticks/buttons for
at least 600 seconds in **one connected session**, recording report count,
parameter acceptance, scheduling maxima and any disconnect reason. Afterwards,
connect the 3DS at 192.168.4.2 and verify the still-untested network leg.


Final flashed ELF SHA-256 (2026-10-12):
`109b08aeefd3b130d5faa38b56851a083ebcc16621a734cb72d6ed127944e8be`.
The final `mise run flash` completed at 00:59:14 UTC. No gamepad connected during
the preceding 27 timing windows. Duplicate logger rejection was also exercised
successfully. The capture was stopped after boot verification to release USB for
the user's `mise run log` command.


## Guide / Share update

User confirmed the ordinary button mapping works on the controller. Added Guide
(Button usage 13) → HOME and Share (Consumer 0xB2) → the default Rosalina chord,
L + Down + Select. HOME uses only bit 0 of the final packet word, and is cleared
by neutral/release packets; POWER bits are never emitted. Consumer Record is now
retained by the HID parser instead of discarded.

Face buttons remain mapped by label, not physical position. Luma does not perform
an automatic Xbox/Nintendo swap. A positional profile would swap A/B and X/Y.

24 core tests cover shortcut decoding, both report framings, combined inputs,
release, and exact HOME/Rosalina packet encoding. End-to-end HOME/Rosalina actions
on a 3DS still require a console test with InputRedirection enabled and the default
Rosalina menu combination configured. Earlier ELF hashes describe the earlier
firmware, not this update.

Guide/Share firmware flashed successfully at 2026-10-12 07:42:17 UTC (848,896-byte
application image). Serial capture resumed at the existing fixed path. Host and
firmware formatting/clippy passed, along with 24 core tests, 70 bt-hci tests and
the logger rotation test. Console HOME/menu operation has not been observed.


## Remapping layer

Added `gamepad::State` (physical Xbox buttons, independent stick clicks/Share,
normalized analog triggers and sticks) and `remap::Profile`. HID decoding no
longer depends on Nintendo protocol types. Dead zones, trigger thresholds,
chords and target stick assignment live in the remapper. `firmware/src/config.rs`
selects the compiled profile; LABELS is the default and preserves existing
behavior, POSITIONS swaps A/B and X/Y. Custom button/chord/disable assignments,
stick source/inversion and thresholds are supported. No runtime web UI is implied.

28 core tests pass, including the previous report-to-packet regressions plus raw
control preservation, alternate profiles, overlapping chords/releases and analog
routing. Formatting/lints and release firmware build pass. This remapping build
has not been flashed: the user's serial capture is active and the existing
firmware is running a live BLE session.

At 2026-10-12 09:57:08 Warsaw, the existing Guide/Share firmware's capture recorded
`BLE health: uptime_s=880, reports=1551, keepalives=880`. That is evidence of a
single connected session exceeding ten minutes, but the unchanged report count
in nearby samples means it is **not** a ten-minute sustained-input stress test.
The UDP queue remained at one with timeouts (no console delivery verified).

## Console connection diagnostics (10:16 Warsaw)

User reports Rosalina InputRedirection startup `0xffffffff`, followed by a failed
forced connection to saved slot 3. At 10:11 serial still showed UDP queued=1,
timeouts=103909; this does not establish association or console receipt. Luma
source can return -1 during socket setup; the code alone does not identify the
exact cause. Static IP setup and the failed Internet test are documented in README.

Added esp-radio 0.17 event handlers for AP station join/leave (MAC, AID, numeric
reason), AP-stop association reset, ten-second AP/local IPv4/client health, and
separate UDP timeout/error/window-progress diagnostics. Radio callbacks only copy
bounded events; an Embassy task formats serial output. Queue overflow is flagged.
No DHCP added, and no authentication or channel settings changed. This build also
includes the previously built remapping layer, retaining Profile::LABELS.

Firmware fmt/check/clippy, Wi-Fi-only simulation check, release build and all 28
core tests passed. Initial compile found that core AtomicU32 fetch_add is absent
on the IMC target; the diagnostic overflow counter was replaced by a sticky bool.

Flashed successfully at 08:16:50 UTC, 857,008-byte application. Brief capture
verified new diagnostics and live BLE health. At 10:17:21 client_associated=true
while queued_in_window=0 and send_errors=0. At 10:17:31 station
cc:fb:65:72:b1:10 left with reason 8 and rejoined ~0.2 seconds later. This verifies
Wi-Fi association/reassociation with a station, not its identity as the 3DS or its
IP address. UDP delivery remains unverified; wrong/automatic console IP is now a
stronger diagnostic lead. Temporary verification logger stopped and released USB;
user can resume `mise run log`.

## DHCP server addition

Added pinned edge-dhcp 0.6.0 with default features disabled (protocol/lease engine
only), compatible with the existing Embassy 0.7.1 UDP API and IMC no_std target.
No esp-hal/radio/TrouBLE versions changed. Core DHCP policy offers exactly
192.168.4.2/24, gateway/DNS 192.168.4.1, ten-minute renewable leases; no DNS server
or Internet forwarding is provided. Initial responses broadcast, renewals unicast,
NAKs broadcast; direct Ethernet clients only, no relays. The single-client AP and
single lease avoid allocating the UDP target to multiple simultaneous clients.
A different MAC may wait for lease expiry or board reset after the previous lease.

Dedicated Embassy task binds UDP 67 with separate RX/TX buffers, 576-byte message
buffers, and a 100ms async reply-queue deadline. Network socket resources increased
from two to three. DHCP message transitions and MACs are logged. Existing BLE and
60Hz sender remain independent tasks. README now recommends automatic IP/DNS;
manual configuration remains an alternative.

30 host tests passed, including new OFFER/ACK/renewal/wrong-IP NAK, configuration
options and truncated-message tests. Host/firmware formatting and clippy passed;
firmware cargo check and locked/offline release build passed. Console DHCP lease
acceptance and input delivery still require a new hardware connection attempt.

First DHCP image flashed at 08:22:10 UTC (876,800 bytes). At 10:22:24 Warsaw,
MAC cc:fb:65:72:b1:10 generated DISCOVER, received an OFFER sufficiently to send
REQUEST, and the server constructed/queued ACK. Client then left with reason 8;
lease acceptance and sustained connection remain unverified. Driver transmit
warnings followed because the input sender kept transmitting to a departed client.
Gated input UDP sends on observed single-client association to prevent that flood;
DHCP remains independently active. This changes the earlier disconnected behavior:
no new input packets are queued while no station is associated.
Full mise test passed (30 core tests, 70 bt-hci tests, logger test and lints).

Wire review found edge-dhcp 0.6.0 encodes/decodes the broadcast flag as 0x0080,
where RFC 2131 section 2 requires the leftmost bit, 0x8000. The bridge wrapper
corrects incoming/outgoing flag bytes, with a wire-level regression (31 core tests
now pass). No dependency source was edited. Subsequent hardware logs showed
repeated REQUEST/ACK attempts and departure; this remains an open console-side
acceptance/network verification issue, not proof of a successful retained lease.

## Runtime face-button swap

User reports controller movement now works on the 3DS, confirming the input path
by user observation (not an assistant-observed console test). Added two-second
L3+R3 hold to toggle physical A/B and X/Y source assignments relative to the
configured base profile. No HOME/Rosalina controls reused. Gesture sends neutral,
latches until both clicks release, cancels on disconnect and preserves selected
mode across reconnect. No persistent flash setting. Both HID publication and the
60Hz input read update the state machine, so unchanged reports cannot stall timing.

33 core tests cover the hold threshold without notifications, all four swaps,
partial release/re-press latch, short holds, disconnect cancellation and mode
retention. Added tools/rust.sh for mise tasks after finding Homebrew Rust 1.98.1
overriding rustup stable 1.97.1 in task shells. No vendor changes.

Runtime-toggle image flashed successfully 2026-10-12 13:51:00 UTC, 877,968 bytes.
`mise run test` passed (33 core, 70 bt-hci, logger regression and formatting/lints),
firmware check and release build passed. Physical L3+R3 operation remains for the
user to exercise. Restored missing pyserial 3.5 for the currently selected host
Python; firmware remains Rust-only.
