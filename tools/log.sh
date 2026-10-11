#!/bin/sh
# Capture firmware serial output to a stable, predictable path.
#
#   mise run log            capture to logs/latest.log in the background
#   mise run log-follow     capture and stream to the terminal instead
#   mise run log-clear      start a fresh logs/latest.log
#
# The port can be overridden with PORT=/dev/cu.usbmodemXXXX.
# Every session appends a timestamped header to logs/latest.log, so the path
# never changes and `tail -f logs/latest.log` keeps working across runs.
#
# The capture detaches by default so it survives the shell that started it,
# which matters because the serial port must be released before `espflash
# flash` can use it. `mise run log-stop` kills it.
set -eu

project_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
port=${PORT:-/dev/cu.usbmodem1101}
log_dir="$project_dir/logs"
log_file="$log_dir/latest.log"
pid_file="$log_dir/capture.pid"
firmware="$project_dir/firmware/target/riscv32imc-unknown-none-elf/release/three-ds-bridge"

# Refuse to start a second capture: two readers on one serial port is the
# failure mode that leaves the port locked.
if [ -f "$pid_file" ] && kill -0 "$(cat "$pid_file")" 2>/dev/null; then
    echo "log: a capture is already running (pid $(cat "$pid_file"))" >&2
    echo "     stop it with: mise run log-stop" >&2
    exit 1
fi
mkdir -p "$log_dir"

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
stop=0
for arg in "$@"; do
    case "$arg" in
        --follow|-f) follow=1 ;;
        --clear)    clear=1 ;;
        --stop)     stop=1 ;;
        --help|-h)  sed -n '2,12p' "$0"; exit 0 ;;
        *) echo "log: unknown option $arg" >&2; exit 2 ;;
    esac
done

if [ "$stop" -eq 1 ]; then
    if [ -f "$pid_file" ] && kill -0 "$(cat "$pid_file")" 2>/dev/null; then
        kill "$(cat "$pid_file")" && echo "log: capture stopped"
    else
        echo "log: no capture running"
    fi
    rm -f "$pid_file"
    exit 0
fi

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
if [ "$follow" -eq 1 ]; then
    python3 -u - "$port" "$log_file" "$follow" <<'PY'
import sys, time, serial
port, path, follow = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
s = serial.Serial(port, 115200, timeout=0.2)
# Reset the board so the capture starts at boot, like espflash --monitor.
s.dtr = False
s.rts = True
time.sleep(0.1)
s.rts = False
s.dtr = True
sys.stdout.write(f"log: streaming {port}; ctrl-c to stop\n")
sys.stdout.flush()
with open(path, "ab", buffering=0) as f:
    while True:
        chunk = s.read(4096)
        if chunk:
            f.write(chunk)
            sys.stdout.write(chunk.decode("utf-8", "replace"))
            sys.stdout.flush()
PY
    exit $?
fi

# Background capture. Its stdout/stderr are detached from this shell, so the
# caller returns immediately and the reader keeps running after the shell
# exits. Leaving them attached would make any wrapping command wait forever.
python3 -u - "$port" "$log_file" 0 >/dev/null 2>"$log_dir/capture.err" <<'PY' &
import sys, time, serial
port, path = sys.argv[1], sys.argv[2]
s = serial.Serial(port, 115200, timeout=0.2)
# Reset the board so the capture starts at boot, like espflash --monitor.
s.dtr = False
s.rts = True
time.sleep(0.1)
s.rts = False
s.dtr = True
with open(path, "ab", buffering=0) as f:
    while True:
        chunk = s.read(4096)
        if chunk:
            f.write(chunk)
PY
reader=$!
echo "$reader" > "$pid_file"

# If this script is interrupted, take the reader with it. Without this the
# reader is orphaned and keeps the serial port open, which blocks espflash.
cleanup() {
    trap - EXIT INT TERM
    kill "$reader" 2>/dev/null || true
    rm -f "$pid_file"
}
trap cleanup EXIT INT TERM

sleep 1
if kill -0 "$reader" 2>/dev/null; then
    trap - EXIT INT TERM
    echo "log: capturing to $log_file in the background"
    echo "log: watch it with: tail -f $log_file"
    echo "log: stop it with: mise run log-stop"
    exit 0
fi
echo "log: capture exited immediately:" >&2
cat "$log_dir/capture.err" >&2 || true
exit 1