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

## Connection parameter request routing

Replaces the former `accept_connection_params_or_l2cap` fallback. The former
claim that a second L2CAP reply is always safe was incorrect.

- `ConnectionEvent::RequestConnectionParams` and its GATT equivalent carry
  `l2cap_identifier: Option<u8>`: None for HCI/Link Layer, Some(peer ID) for L2CAP.
- Both event producers now preserve the requested **maximum** interval instead
  of copying the minimum interval into both fields.
- `Connection::accept_connection_params` takes the request origin. HCI requests
  use the synchronous LE Remote Connection Parameter Request Reply directly;
  they do not first initiate a conflicting LE Connection Update.
- L2CAP requests initiate LE Connection Update and send an accept/reject response
  with the **original request identifier**. The old helpers generated a new ID
  and are removed. An HCI reply is never sent for an L2CAP request.
- The bt-hci companion patch declares the two HCI replies as command-complete
  commands returning a connection handle (see its BRIDGE-PATCH.md).

Evidence: `map2.log` shows L2CAP requests (7.5 ms interval, latency 0, 3 s timeout)
followed by `Command Disallowed`. The old implementation selected reply transport
based on local controller feature bits rather than the received request type.
This is a concrete protocol defect. Attribution of every remote disconnect to
it, and ten-minute stability after correction, still require a connected gamepad.

References: Bluetooth Core, Vol 4 Part E §§7.8.18, 7.8.31–32; Vol 3 Part A
§§4.20–21. [HCI specification](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host-controller-interface/host-controller-interface-functional-specification.html).

## Diagnostic logging

`handle_notification_packet` logs every ATT notification handle and length
at debug level (disabled by default), before handle filtering, so a silent controller is distinguishable from one
notifying a handle we did not subscribe to.

## Persistent bond logging

`security_manager/mod.rs` now logs peer addresses rather than whole identities
(which can contain an IRK). Peripheral pairing debug messages likewise omit bond
keys; the IRK-received trace no longer formats the key. This prevents the new
persistent-bond path from exposing stored key material through these log calls.
Bond serialization/restoration is application code; no security protocol behavior
was changed for persistence.
