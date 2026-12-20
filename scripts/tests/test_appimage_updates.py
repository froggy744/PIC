"""Update information: a release AppImage can be followed by AppImage managers (#309)."""
import hashlib
from pathlib import Path
import os
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
CHECK = ROOT / 'scripts/check-appimage.sh'
BUILD = ROOT / 'scripts/PIC-build-linux-one-script.sh'
NATIVE = ROOT / 'scripts/build-native-packages.sh'
APP_ID = 'io.github.froggy744.PIC'
UPDATE_INFO = 'gh-releases-zsync|froggy744|PIC|latest|PIC-*-x86_64.AppImage.zsync'


class ReleaseCheckTests(unittest.TestCase):
    """check-appimage.sh --release on an AppImage file (a script standing in for one)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.rules = Path(self.tmp.name) / 'rules'
        self.rules.write_text(f'updates release {UPDATE_INFO}\n')

    def appimage(self, name='PIC-1.0.8-abc-x86_64.AppImage', info=UPDATE_INFO, version='1.0.8'):
        image = Path(self.tmp.name) / name
        desktop = f'squashfs-root/usr/share/applications/{APP_ID}.desktop'
        image.write_text(
            '#!/bin/sh\ncase "$1" in\n'
            f"--appimage-updateinformation) echo '{info}' ;;\n"
            '--appimage-extract) mkdir -p squashfs-root/usr/libexec squashfs-root/usr/share/applications\n'
            'cp /bin/true squashfs-root/usr/libexec/pic-rs\n'
            f"printf '[Desktop Entry]\\nX-AppImage-Version={version}\\n' > {desktop} ;;\nesac\n")
        image.chmod(0o755)
        self.zsync(image)
        return image

    def zsync(self, image, **changes):
        data = image.read_bytes()
        fields = {'Filename': image.name, 'Length': len(data), 'URL': image.name,
                  'SHA-1': hashlib.sha1(data).hexdigest(), **changes}
        head = 'zsync: 0.6.2\n' + ''.join(f'{key}: {value}\n' for key, value in fields.items())
        Path(f'{image}.zsync').write_bytes(head.encode() + b'\n\x00\xff\n\x01')

    def check(self, image, *args):
        return subprocess.run([str(CHECK), '--release', '--rules', str(self.rules), *args, str(image)],
                              capture_output=True, text=True)

    def test_updatable_release_passes(self):
        result = self.check(self.appimage(), '--tag', 'v1.0.8')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_release_that_managers_cannot_follow_fails(self):
        cases = {
            'no update information': lambda: self.appimage(info=''),
            'name outside the pattern': lambda: self.appimage(name='PIC-1.0.8-abc_x86_64.AppImage'),
        }

        def without_zsync():
            image = self.appimage()
            Path(f'{image}.zsync').unlink()
            return image

        def stale_zsync():
            image = self.appimage()
            self.zsync(image, **{'SHA-1': '0' * 40})
            return image
        cases.update({'no zsync': without_zsync, 'zsync of another file': stale_zsync})
        for name, make in cases.items():
            with self.subTest(name):
                result = self.check(make())
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn('FAIL updates', result.stdout)

    def test_version_must_be_the_release_tag(self):
        result = self.check(self.appimage(version='1.0.8-alpha'), '--tag', 'v1.0.8')
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('1.0.8-alpha', result.stdout)


class DesktopEntryTests(unittest.TestCase):
    def entry(self, updates):
        source = BUILD.read_text()
        functions = ''.join(
            f'{name}() {{' + source.split(f'{name}() {{', 1)[1].split('\n}\n', 1)[0] + '\n}\n'
            for name in ('write_desktop_file', 'write_appimage_desktop_file'))
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / 'pic.desktop'
            subprocess.run(['bash', '-euc', functions + 'write_appimage_desktop_file "$OUT"'], check=True,
                           env=dict(os.environ, OUT=str(out), APP_ID=APP_ID, BIN_NAME='pic-rs', VERSION='1.0.7.1',
                                    APPIMAGE_ARCH='x86_64', PIC_APPIMAGE_UPDATES=updates))
            return out.read_text().splitlines()

    def test_release_build_names_its_version_and_source(self):
        lines = self.entry('1')
        self.assertIn('X-AppImage-Version=1.0.7.1', lines)
        self.assertIn('X-AppImage-Arch=x86_64', lines)
        self.assertIn('X-AppImage-UpdateURL=https://github.com/froggy744/PIC', lines)

    def test_local_build_is_not_offered_the_public_release(self):
        self.assertFalse([line for line in self.entry('0') if line.startswith('X-AppImage')])


class NativePackageTests(unittest.TestCase):
    def test_deb_rpm_and_arch_do_not_claim_to_be_an_appimage(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            tools = tmp / 'tools'
            tools.mkdir()
            files = ('usr/bin/pic-rs', 'usr/libexec/pic-rs', 'usr/share/pic-rs/themes/.keep',
                     'usr/share/pic-rs/images/.keep', f'usr/share/metainfo/{APP_ID}.metainfo.xml', 'usr/lib/.keep',
                     f'usr/share/icons/hicolor/256x256/apps/{APP_ID}.png', f'usr/share/applications/{APP_ID}.desktop')
            image = tmp / 'PIC.AppImage'
            image.write_text('#!/bin/sh\n' + ''.join(
                f'mkdir -p "squashfs-root/{Path(path).parent}"\n: > "squashfs-root/{path}"\n' for path in files) +
                f"printf '[Desktop Entry]\\nName=PIC\\nX-AppImage-Version=1.0.8\\n' > squashfs-root/{files[-1]}\n")
            readelf = tools / 'readelf'
            readelf.write_text('#!/bin/sh\ncase "$1" in\n-h) echo "  Machine: X86-64";;\n'
                               '-VW) echo "Name: GLIBC_2.34";;\nesac\n')
            nfpm = tools / 'nfpm'
            nfpm.write_text(f'#!/bin/sh\ncp "$(dirname "$3")/squashfs-root/{files[-1]}" "$TEST_OUT"\n')
            for tool in (image, readelf, nfpm):
                tool.chmod(0o755)
            out = tmp / 'packaged.desktop'
            result = subprocess.run(
                ['bash', str(NATIVE), '--appimage', str(image), '--version', '1.0.8', '--format', 'deb'],
                env=dict(os.environ, PATH=f'{tools}:/usr/bin:/bin', TEST_OUT=str(out), PIC_DIST_DIR=str(tmp / 'dist')),
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(out.read_text(), '[Desktop Entry]\nName=PIC\n')


if __name__ == '__main__':
    unittest.main()
