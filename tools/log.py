#!/usr/bin/env python3
"""Foreground USB capture; fixed path, bounded rotation, exclusive reader."""
import argparse
import datetime
import fcntl
import os
from pathlib import Path
import re
import sys
import time

LOG_PATH = Path('/tmp/3ds-bridge/device.log')
MAX_BYTES = 2 * 1024 * 1024
BACKUPS = 3
ANSI = re.compile(rb'\x1b\[[0-9;]*m')

class Capture:
    def __init__(self, path=LOG_PATH, limit=MAX_BYTES, backups=BACKUPS):
        self.path, self.limit, self.backups = path, limit, backups
        path.parent.mkdir(parents=True, exist_ok=True)

    def write(self, data):
        # Split oversized chunks too, keeping every file within the limit.
        while data:
            size = self.path.stat().st_size if self.path.exists() else 0
            if size >= self.limit:
                for i in range(self.backups, 0, -1):
                    src = self.path if i == 1 else Path(f'{self.path}.{i-1}')
                    if src.exists():
                        src.replace(f'{self.path}.{i}')
                size = 0
            chunk, data = data[:self.limit-size], data[self.limit-size:]
            with self.path.open('ab') as out:
                out.write(chunk)


def main():
    import serial
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--port', default=os.environ.get('PORT', '/dev/cu.usbmodem1101'))
    parser.add_argument('--reset', action='store_true', help='explicitly reset the board before capture')
    args = parser.parse_args()
    capture = Capture()
    with LOG_PATH.with_suffix('.lock').open('w') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit('Another bridge log capture is already running; stop it with Ctrl-C.')
        print(f'Logging {args.port} to {LOG_PATH} (2 MiB × 4 files); Ctrl-C to stop.', flush=True)
        while True:
            try:
                # Do not reset an active BLE session just to attach a logger.
                with serial.Serial(args.port, 115200, timeout=0.2, exclusive=True) as port:
                    if args.reset:
                        port.dtr = False
                        port.rts = True
                        time.sleep(0.1)
                        port.rts = False
                        port.dtr = True
                        args.reset = False
                    capture.write(f'\n--- capture {datetime.datetime.now().astimezone().isoformat()} ---\n'.encode())
                    pending = b''
                    while True:
                        pending += port.read(4096)
                        while b'\n' in pending or len(pending) > 8192:
                            if b'\n' in pending:
                                line, pending = pending.split(b'\n', 1)
                            else:
                                line, pending = pending[:8192], pending[8192:]
                            stamp = datetime.datetime.now().astimezone().isoformat(timespec='milliseconds')
                            output = stamp.encode() + b' ' + ANSI.sub(b'', line).rstrip(b'\r') + b'\n'
                            capture.write(output)
                            sys.stdout.buffer.write(output)
                            sys.stdout.buffer.flush()
            except (serial.SerialException, OSError) as error:
                print(f'log: {error}; retrying in 2s', file=sys.stderr, flush=True)
                time.sleep(2)

if __name__ == '__main__':
    try:
        main()
    except KeyboardInterrupt:
        pass
