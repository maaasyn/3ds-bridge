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

## `Connection::accept_connection_params_or_l2cap`

Answer a connection parameter update request, falling back to replying over L2CAP
signalling when the controller rejects `LeConnUpdate`.

An Xbox Wireless Controller Model 1914 sends an LE Connection Parameter Update
Request shortly after pairing. The ESP32-C3 controller answers `LeConnUpdate`
with `HCI Command Disallowed` (status `0x0C`). Upstream treats that as fatal and
returns **before replying to the peer at all**, leaving the controller's request
unanswered; the controller then drops the link roughly a minute later with
`Remote User Terminated Connection`. Eighteen consecutive failures were observed,
matching the reported symptom of a disconnect every minute or so.

A peripheral never needs `LeConnUpdate` to answer this request — replying over
the L2CAP signalling channel is the portable path and is accepted by every
controller. Upstream itself already uses it on the branch where the controller
lacks the request procedure feature; this patch reaches it unconditionally.

`accept_connection_params_or_l2cap` tries upstream first and, on any failure
other than a disconnect, answers over L2CAP and returns `Ok` so the caller does
not treat a recovered request as a session failure.

## Diagnostic logging

`handle_notification_packet` logs every ATT notification handle and length
before handle filtering, so a silent controller is distinguishable from one
notifying a handle we did not subscribe to.