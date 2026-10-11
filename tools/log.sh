#!/bin/sh
# Capture firmware serial output to a stable, predictable path.
#
#   cargo log            capture to logs/latest.log (appending session header)
#   cargo log --clear    start a fresh logs/latest.log
#   cargo log --follow   same as capture, but also tail it live
#
# The port can be overridden with PORT=/dev/cu.usbmodemXXXX cargo log.
# Every session appends to logs/latest.log, so the path never changes and
# `tail -f logs/latest.log` keeps working across runs.
set -eu

project_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
port=${PORT:-/dev/cu.usbmodem1101}
log_dir="$project_dir/logs"
log_file="$log_dir/latest.log"
firmware="$project_dir/firmware/target/riscv32imc-unknown-none-elf/release/three-ds-bridge"

if [ ! -e "$port" ]; then
    echo "log: no device at $port" >&2
    echo "     set PORT=/dev/cu.usbmodemXXXX, or run: ls /dev/cu.usbmodem*" >&2
    exit 1
fi

if [ ! -f "$firmware" ]; then
    echo "log: no firmware at $firmware" >&2
    echo "     build it first: cd firmware && cargo +stable build --release" >&2
    exit 1
fi

follow=0
clear=0
for arg in "$@"; do
    case "$arg" in
        --follow|-f) follow=1 ;;
        --clear)    clear=1 ;;
        --help|-h)  sed -n '2,12p' "$0"; exit 0 ;;
        *) echo "log: unknown option $arg" >&2; exit 2 ;;
    esac
done

mkdir -p "$log_dir"

# Rebuild so the binary always matches the current source.
(cd "$project_dir/firmware" && cargo +stable build --release --locked --offline)

# Fail early and loudly rather than appearing to capture nothing.
if ! python3 -c 'import serial' 2>/dev/null; then
    echo "log: pyserial is required" >&2
    echo "     install it with: python3 -m pip install --user pyserial" >&2
    exit 1
fi

if [ "$clear" -eq 1 ]; then
    : > "$log_file"
else
    {
        echo ""
        echo "===== session $(date '+%Y-%m-%d %H:%M:%S') ====="
    } >> "$log_file"
fi

echo "log: capturing $port -> $log_file"
python3 - "$port" "$log_file" "$follow" <<'PY' &
import sys, time, serial
port, path, follow = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
s = serial.Serial(port, 115200, timeout=0.2)
# Reset the board so the capture starts at boot, like espflash --monitor.
s.dtr = False
s.rts = True
time.sleep(0.1)
s.rts = False
s.dtr = True
if follow:
    # Stream straight to the terminal as well as the log file.
    sys.stdout.write(f"log: streaming {port}; ctrl-c to stop\n")
    sys.stdout.flush()
with open(path, "ab", buffering=0) as f:
    while True:
        chunk = s.read(4096)
        if chunk:
            f.write(chunk)
            if follow:
                sys.stdout.write(chunk.decode("utf-8", "replace"))
                sys.stdout.flush()
PY
reader=$!

if [ "$follow" -eq 1 ]; then
    wait "$reader" || true
else
    echo "log: capture running in background as pid $reader"
    echo "log: stop it with: kill $reader"
    echo "log: the full session stays in $log_file"
fi