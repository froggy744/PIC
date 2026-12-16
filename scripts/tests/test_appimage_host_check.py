"""AppImage host check: argument handling and the parts that need no display.

The real run (private D-Bus, Xvfb and headless mutter, FUSE drive) is
scripts/appimage-host-check.sh FILE.AppImage itself; see
scripts/README-gui-tests.md.
"""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/appimage-host-check.sh'


class AppImageHostCheckTests(unittest.TestCase):
    def run_check(self, *args, env=None):
        return subprocess.run([str(SCRIPT), *args], capture_output=True, text=True, env=env, timeout=60)

    def test_script_parses(self):
        subprocess.run(['bash', '-n', str(SCRIPT)], check=True)

    def test_missing_appimage_is_a_usage_error(self):
        result = self.run_check('/nonexistent/PIC.AppImage')
        self.assertEqual(result.returncode, 2)
        self.assertIn('usage', result.stderr)

    def test_unknown_backend_is_a_usage_error(self):
        result = self.run_check('--backend', 'mir', '/bin/true')
        self.assertEqual(result.returncode, 2)

    def test_missing_tools_block_instead_of_failing(self):
        with tempfile.TemporaryDirectory() as tmp:
            tools = Path(tmp) / 'bin'
            tools.mkdir()
            # Only what the script itself needs before its tool check.
            for tool in ('bash', 'dirname', 'basename', 'date', 'mkdir', 'tee', 'printf', 'env'):
                found = subprocess.run(['bash', '-c', f'command -v {tool}'], capture_output=True, text=True).stdout.strip()
                if found.startswith('/'):
                    (tools / tool).symlink_to(found)
            env = dict(os.environ, PATH=str(tools))
            appimage = Path(tmp) / 'PIC.AppImage'
            appimage.write_text('#!/bin/sh\nexit 0\n')
            appimage.chmod(0o755)
            result = self.run_check('--out', str(Path(tmp) / 'out'), str(appimage), env=env)
            self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
            self.assertIn('BLOCKED: missing', result.stdout)
            self.assertIn('mutter', result.stdout)

    def test_checks_are_the_documented_ones(self):
        source = SCRIPT.read_text()
        for step in (
            'cold start: unmounted root offline',
            'startup mount: root comes online',
            'probe: dead share offline at startup',
            'unmount: root goes offline',
            'remount: root comes online again',
            'GTK main loop answers while mounting',
            'no GLib/GIO warnings',
            'native Wayland surface',
            'OpenGL (EGL) renderer on Wayland',
        ):
            self.assertIn(step, source)
        # The unreachable share uses the RFC 5737 documentation range.
        self.assertIn('DEAD_SHARE="nfs://192.0.2.1/', source)
        # Never the real desktop: the Wayland run has no X11 to fall back to.
        self.assertIn('env -u DISPLAY WAYLAND_DISPLAY="$socket" GDK_BACKEND=wayland', source)
        self.assertIn('--headless --wayland --no-x11', source)


if __name__ == '__main__':
    unittest.main()
