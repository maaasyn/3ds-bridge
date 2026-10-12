import tempfile
import unittest
from pathlib import Path
from log import Capture

class RotationTest(unittest.TestCase):
    def test_stream_retains_only_bounded_recent_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'device.log'
            capture = Capture(path, limit=16, backups=3)
            source = bytes(range(100))
            capture.write(source[:30])
            capture.write(source[30:])
            files = [Path(f'{path}.{i}') for i in (3, 2, 1)] + [path]
            self.assertEqual(b''.join(p.read_bytes() for p in files), source[48:])
            self.assertTrue(all(p.stat().st_size <= 16 for p in files))
            self.assertEqual(len(list(Path(directory).iterdir())), 4)
