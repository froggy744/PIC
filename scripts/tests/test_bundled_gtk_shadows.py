"""The AppImage carries a corrected shadow shader only for a GTK that needs it."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
FIX = ROOT / 'scripts/fix-bundled-gtk-shadows.sh'
BUILD = ROOT / 'scripts/PIC-build-linux-one-script.sh'
RESOURCE = '/org/gtk/libgsk/shaders/gl/gskgpuboxshadow.glsl'
PREMULTIPLY = 'vec4\ncolor_premultiply (vec4 color)\n{\n}\n'


@unittest.skipUnless(shutil.which('glib-compile-resources') and shutil.which('gresource'), 'needs the GLib tools')
class BundledGtkShadowTests(unittest.TestCase):
    def fix(self, shader):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'shader').write_text(shader)
            (root / 'a.xml').write_text(
                '<gresources><gresource prefix="/org/gtk/libgsk/shaders/gl">'
                '<file alias="gskgpuboxshadow.glsl">shader</file></gresource></gresources>')
            subprocess.run(['glib-compile-resources', '--sourcedir', tmp, '--target', str(root / 'gtk'), str(root / 'a.xml')], check=True)
            out = root / 'new folder/fixed.glsl'
            subprocess.run([str(FIX), str(root / 'gtk'), str(out)], check=True, capture_output=True)
            return out.read_text() if out.exists() else None

    def test_the_faulty_shader_is_corrected_and_nothing_else_changes(self):
        self.assertEqual(
            self.fix(PREMULTIPLY + 'run ()\n  _color = in_color;\n'),
            PREMULTIPLY + 'run ()\n  _color = color_premultiply (in_color);\n')

    def test_a_newer_shader_is_left_alone(self):
        self.assertIsNone(self.fix(PREMULTIPLY + '  _color = output_color_from_alt (in_color);\n'))

    def test_the_launcher_uses_the_shader_only_when_it_is_there(self):
        source = BUILD.read_text()
        function = 'write_runtime_launcher() {' + source.split('write_runtime_launcher() {', 1)[1].split('\n}\n', 1)[0] + '\n}\n'
        with tempfile.TemporaryDirectory() as tmp:
            usr = Path(tmp) / 'app/usr'
            for folder in ('bin', 'libexec', 'share/pic-rs/gtk'):
                (usr / folder).mkdir(parents=True)
            subprocess.run(['bash', '-c', function + 'write_runtime_launcher "$1"', 'test', str(usr / 'bin/pic-rs')],
                           env={'PATH': '/usr/bin:/bin', 'BIN_NAME': 'pic-rs'}, check=True)
            program = usr / 'libexec/pic-rs'
            program.write_text('#!/bin/sh\nprintf %s "${G_RESOURCE_OVERLAYS:-none}"\n')
            program.chmod(0o755)
            run = lambda: subprocess.run([str(usr / 'bin/pic-rs')], env={'PATH': '/usr/bin:/bin', 'APPDIR': str(usr.parent)},
                                         check=True, capture_output=True, text=True).stdout
            self.assertEqual(run(), 'none')
            shader = usr / 'share/pic-rs/gtk/gskgpuboxshadow.glsl'
            shader.write_text('x')
            self.assertEqual(run(), f'{RESOURCE}={shader}')


if __name__ == '__main__':
    unittest.main()
