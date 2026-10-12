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

During Xbox parameter negotiation a command with a zero-byte return buffer
received two bytes and triggered this panic:

```text
range end index 2 out of range for slice of length 0
```

The previous record attributed those bytes to LE Connection Update without
opcode-level evidence. Inspection now identifies a command-definition defect:
the two Remote Connection Parameter Request Reply commands were declared
asynchronous, but produce Command Complete with a two-byte connection handle.

The firmware is built with `panic = "abort"`, so this kills the board outright.

The patch copies at most `buffer.len()` bytes and reports the number actually
copied, so an over-long response is truncated instead of aborting. Commands that
size their buffer correctly are unaffected.

## Correct remote connection parameter reply command definitions

`LeRemoteConnectionParameterRequestReply` and its Negative Reply now declare
`Return = ConnHandle`. This selects `SyncCmd`, allocates two bytes, and decodes
the specified Command Complete response rather than treating it as Command Status.
The companion TrouBLE patch calls `command`, not `async_command`, for the reply.
LE Connection Update itself remains asynchronous.

A compile-time trait/unit test checks both commands have SyncCmd return buffers
of two bytes. The response-copy clamp remains a defensive bound for other
malformed/oversized responses; it is not the protocol fix.

Reference: Bluetooth Core Vol 4 Part E §§7.8.31–32 (Command Complete, Status +
Connection_Handle). Source links are beside the command definitions.
