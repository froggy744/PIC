"""Runtime file selection: the one list of files AppImage and Flatpak install beside PIC."""
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[2]
INSTALLER=ROOT/'scripts/install-runtime-files.sh'

class RuntimeFiles(unittest.TestCase):
    def install(self,files):
        tmp=tempfile.TemporaryDirectory();self.addCleanup(tmp.cleanup)
        source=Path(tmp.name)/'source with spaces'
        for name in files:
            path=source/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_text(name)
        dest=Path(tmp.name)/'share/pic-rs'
        result=subprocess.run(['bash',str(INSTALLER),str(source),str(dest)],text=True,capture_output=True)
        return result,dest

    def test_installs_theme_artwork_and_themes_only(self):
        # The tour images are compiled into the binary (include_bytes! in
        # src/library_home/setup.rs) and the icons are embedded too, so
        # images/onboarding, screenshots/ and resources/ are not installed.
        result,dest=self.install(['images/theme/album-covers/linen/cover.png','images/theme/bookshelf/oak/shelf.png',
            'images/bookshelf-row-template.svg','images/onboarding/wiz-1.jpg','images/onboarding/welcome-photos.png',
            'themes/iDark/theme.css','resources/icons.gresource','resources/icons.gresource.xml',
            'resources/icons/go-next-symbolic.svg','resources/custom-icons/draw-pen-dark.svg',
            'resources/io.github.froggy744.PIC.metainfo.xml'])
        self.assertEqual(result.returncode,0,result.stderr)
        installed=sorted(str(p.relative_to(dest)) for p in dest.rglob('*') if p.is_file())
        self.assertEqual(installed,['images/theme/album-covers/linen/cover.png','images/theme/bookshelf/oak/shelf.png',
            'themes/iDark/theme.css'])

    def test_refuses_a_source_without_runtime_folders(self):
        result,_=self.install(['images/theme/album-covers/linen/cover.png'])
        self.assertNotEqual(result.returncode,0)
        self.assertIn('themes',result.stderr)
        result,_=self.install(['themes/iDark/theme.css','images/onboarding/wiz-1.jpg'])
        self.assertNotEqual(result.returncode,0)
        self.assertIn('images/theme',result.stderr)

    def test_appimage_icon_themes_leave_out_cursors_and_host_app_icons(self):
        script=(ROOT/'scripts/PIC-build-linux-one-script.sh').read_text()
        function=script.split('bundle_icon_themes() {',1)[1].split('\n}',1)[0]
        tmp=tempfile.TemporaryDirectory();self.addCleanup(tmp.cleanup)
        host=Path(tmp.name)/'host icons';appdir=Path(tmp.name)/'AppDir icons'
        for name in ['Adwaita/index.theme','Adwaita/symbolic/actions/go-next-symbolic.svg','Adwaita/cursors/left_ptr',
                     'AdwaitaLegacy/index.theme','AdwaitaLegacy/16x16/legacy/edit-copy.png',
                     'hicolor/index.theme','hicolor/48x48/apps/firefox.png','hicolor/icon-theme.cache']:
            path=host/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_text(name)
        own=appdir/'hicolor/scalable/apps/io.github.froggy744.PIC.svg';own.parent.mkdir(parents=True);own.write_text('pic')
        script='set -euo pipefail\nbundle_icon_themes() {'+function+'\n}\nbundle_icon_themes "$1" "$2"\n'
        result=subprocess.run(['bash','-c',script,'bash',str(host),str(appdir)],text=True,capture_output=True)
        self.assertEqual(result.returncode,0,result.stderr)
        installed=sorted(str(p.relative_to(appdir)) for p in appdir.rglob('*') if p.is_file())
        self.assertEqual(installed,['Adwaita/index.theme','Adwaita/symbolic/actions/go-next-symbolic.svg',
            'AdwaitaLegacy/16x16/legacy/edit-copy.png','AdwaitaLegacy/index.theme',
            'hicolor/index.theme','hicolor/scalable/apps/io.github.froggy744.PIC.svg'])

    def test_appimage_and_flatpak_both_install_through_the_selection(self):
        script=(ROOT/'scripts/PIC-build-linux-one-script.sh').read_text()
        self.assertNotIn('cp -a resources',script)
        self.assertIn('bash "$SOURCE_DIR/scripts/install-runtime-files.sh" "$SOURCE_DIR"',script)
        self.assertIn('bash scripts/install-runtime-files.sh . /app/share/$BIN_NAME',script)

if __name__=='__main__':
    unittest.main()
