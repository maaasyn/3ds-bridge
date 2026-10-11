# Local bridge patch

Source: crates.io bt-hci 0.6.0, MIT OR Apache-2.0. Upstream licences are
included in this directory.

## `ControllerState::complete` — clamp oversized command responses

Upstream copies the whole response into the caller's buffer:

```rust
unsafe { (&mut (**event))[..data.len()].copy_from_slice(data) };
```

If a controller returns more payload than the caller sized its buffer for, the
slice range is out of bounds and the slice panics.

An Xbox Wireless Controller Model 1914 triggers this. Shortly after pairing it
sends an LE Connection Parameter Update Request; handling that makes TrouBLE
issue `LeConnUpdate`, which declares a **zero-length** response buffer because
that command has no return value. The ESP32-C3 controller returns 2 bytes
anyway, producing:

```
PANIC at bt-hci-0.6.0/src/controller.rs:330:
range end index 2 out of range for slice of length 0
```

The firmware is built with `panic = "abort"`, so this kills the board outright.

The patch copies at most `buffer.len()` bytes and reports the number actually
copied, so an over-long response is truncated instead of aborting. Commands that
size their buffer correctly are unaffected.