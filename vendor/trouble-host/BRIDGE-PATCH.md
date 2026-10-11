# Local bridge extension

Source: crates.io trouble-host 0.5.0, MIT OR Apache-2.0. Upstream licences are
included in this directory.

## `GattClient::hid_input_report`

Enumerates HID Report characteristics and reads their Report Reference
descriptors, selecting report type Input and the ID from the parsed Report Map.
It bounds descriptor discovery to each characteristic, unlike selecting the
first UUID 0x2A4D.

## `GattClient::hid_output_report`

Finds a writable `0x2A4D` Report characteristic, used for the idle keepalive and
the connect buzz. It selects on the Write/WriteWithoutResponse property rather
than a Report Reference ID, so it locates the host-to-device Report without
needing its ID.

Verified against an Xbox Wireless Controller Model 1914, where it selects
handle 34 — the same handle the independent `esp-xbox-controller-rs`
implementation selects.

## Diagnostic logging

`handle_notification_packet` logs every ATT notification handle and length
before handle filtering, so a silent controller is distinguishable from one
notifying a handle we did not subscribe to.