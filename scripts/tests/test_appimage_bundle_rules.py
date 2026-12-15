"""AppImage bundle rules: one list (scripts/appimage-bundle-rules), one checker."""
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
CHECK = ROOT / 'scripts/check-appimage.sh'
RULES = ROOT / 'scripts/appimage-bundle-rules'
BUILD = ROOT / 'scripts/PIC-build-linux-one-script.sh'


def rules():
    for line in RULES.read_text().splitlines():
        fields = line.split()
        if fields and not fields[0].startswith('#'):
            yield fields[0], fields[1], fields[2]


class BundleRulesCheckTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.appdir = Path(self.tmp.name) / 'AppDir'
        libexec = self.appdir / 'usr/libexec'
        libexec.mkdir(parents=True)
        # A binary that links nothing PIC-specific: `linked` rules are skipped.
        shutil.copy('/bin/true', libexec / 'pic-rs')
        for rule, _when, value in rules():
            if rule == 'bundle':
                path = self.appdir / value if '/' in value else self.appdir / 'usr/lib' / value.replace('*', '.0')
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b'')

    def tearDown(self):
        self.tmp.cleanup()

    def check(self, *args):
        return subprocess.run([str(CHECK), *args, str(self.appdir)], capture_output=True, text=True)

    def test_complete_appdir_passes_release_rules(self):
        result = self.check('--release')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('ok   host      libmount.so* left to the host', result.stdout)

    def test_bundled_libmount_fails(self):
        (self.appdir / 'usr/lib/libmount.so.1').write_bytes(b'')
        result = self.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn('libmount.so* is bundled: usr/lib/libmount.so.1', result.stdout)

    def test_missing_dconf_backend_fails(self):
        (self.appdir / 'usr/lib/gio/modules/libdconfsettings.so').unlink()
        result = self.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn('libdconfsettings.so is missing', result.stdout)

    def test_release_rules_apply_only_with_release(self):
        (self.appdir / 'usr/lib/libpixbufloader-svg.so').unlink()
        local = self.check()
        self.assertEqual(local.returncode, 0, local.stdout)
        self.assertIn('skip bundle    usr/lib/libpixbufloader-svg.so (release only)', local.stdout)
        self.assertEqual(self.check('--release').returncode, 1)

    def test_exported_jpeg_symbol_fails(self):
        compiler = shutil.which('cc')
        if not compiler:
            self.skipTest('needs a C compiler')
        source = Path(self.tmp.name) / 'jpeg.c'
        source.write_text('int jpeg_read_header(void) { return 0; }\nint main(void) { return 0; }\n')
        subprocess.run([compiler, '-rdynamic', '-o', str(self.appdir / 'usr/libexec/pic-rs'), str(source)], check=True)
        result = self.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn('pic-rs exports jpeg_read_header', result.stdout)

    def test_unknown_rule_is_a_usage_error(self):
        broken = Path(self.tmp.name) / 'rules'
        broken.write_text('mystery always libfoo.so*\n')
        result = self.check('--rules', str(broken))
        self.assertEqual(result.returncode, 2)


class BuildScriptUsesTheRulesTests(unittest.TestCase):
    def test_every_linuxdeploy_pass_excludes_the_host_libraries(self):
        source = BUILD.read_text()
        function = source.split('build_appimage() {', 1)[1].split('\n}\n', 1)[0]
        # Each run: `"$linuxdeploy"` followed by its arguments, with the
        # backslash-continued lines; `[[ -x "$linuxdeploy" ]]` is not a run.
        passes = [
            match.group(0)
            for match in re.finditer(r'"\$linuxdeploy"(?:[^\n\\]|\\\n|\\)*', function)
            if '[[' not in function[function.rfind('\n', 0, match.start()):match.start()]
        ]
        self.assertEqual(len(passes), 4, passes)
        arguments = function.split('linuxdeploy_args=(', 1)[1].split(')', 1)[0]
        for invocation in passes:
            if 'linuxdeploy_args[@]' in invocation:
                invocation = arguments
            self.assertIn('host_only_libraries', invocation, invocation)

    def test_host_libraries_are_not_named_outside_the_rules(self):
        source = BUILD.read_text()
        for rule, _when, value in rules():
            if rule == 'host':
                self.assertNotIn(value.split('.so')[0] + '.so', source, value)

    def test_build_checks_the_appdir_and_the_written_appimage(self):
        function = BUILD.read_text().split('build_appimage() {', 1)[1].split('\n}\n', 1)[0]
        self.assertIn('"$check_appimage" "$appdir"', function)
        self.assertIn('"$check_appimage" "$DIST_DIR/$output_name"', function)


if __name__ == '__main__':
    unittest.main()
