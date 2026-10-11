#!/bin/sh
# Run from a normal terminal when the agent cannot download dependencies.
# Installs the RISC-V standard-library component and populates Cargo's cache.
# Does not build, flash, erase, or access the connected board.
set -eu
project_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
command -v rustup >/dev/null
command -v cargo >/dev/null
rustup target add --toolchain stable riscv32imc-unknown-none-elf
cd "$project_dir/firmware"
cargo +stable fetch --target riscv32imc-unknown-none-elf
printf '%s\n' 'Dependencies downloaded. The agent can now inspect source and compile offline.'
