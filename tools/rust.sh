#!/bin/sh
# Prefer rustup proxies over a Homebrew compiler without the embedded target.
set -eu
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
exec cargo +stable "$@"
