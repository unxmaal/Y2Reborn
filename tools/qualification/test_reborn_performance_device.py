"""The performance fixture waits for the player it stopped, wherever the platform names it."""
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).with_name('reborn-performance-device.py')
SPEC = importlib.util.spec_from_file_location('reborn_performance_device', SCRIPT)
device = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(device)


class WaitStopped(unittest.TestCase):
    def waits_for(self, name):
        with tempfile.TemporaryDirectory() as root:
            pid = Path(root, name)
            pid.parent.mkdir(parents=True)
            pid.write_text('1\n')
            naps = []

            def nap(seconds):
                naps.append(seconds)
                if len(naps) == 3:
                    pid.unlink()

            with mock.patch.object(device.time, 'sleep', nap):
                device.wait_stopped(Path(root))
            self.assertEqual(len(naps), 3, 'the script goes on at once')

    def test_a_player_named_in_the_new_place_is_waited_for(self):
        self.waits_for('run/y2/player/process.pid')

    def test_a_player_named_in_the_old_place_is_waited_for(self):
        self.waits_for('run/reborn/process.pid')


if __name__ == '__main__':
    unittest.main()
