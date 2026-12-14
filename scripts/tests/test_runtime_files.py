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

    def test_installs_images_themes_and_tour_screenshots_without_icon_sources(self):
        result,dest=self.install(['images/logo.png','images/onboarding/wiz-1.jpg','images/onboarding/other.png',
            'themes/iDark/theme.css','resources/icons.gresource','resources/icons.gresource.xml',
            'resources/icons/go-next-symbolic.svg','resources/custom-icons/draw-pen-dark.svg',
            'resources/io.github.froggy744.PIC.metainfo.xml'])
        self.assertEqual(result.returncode,0,result.stderr)
        installed=sorted(str(p.relative_to(dest)) for p in dest.rglob('*') if p.is_file())
        self.assertEqual(installed,['images/logo.png','images/onboarding/other.png','images/onboarding/wiz-1.jpg',
            'screenshots/wiz-1.jpg','themes/iDark/theme.css'])

    def test_refuses_a_source_without_runtime_folders(self):
        result,_=self.install(['images/logo.png'])
        self.assertNotEqual(result.returncode,0)
        self.assertIn('themes',result.stderr)

    def test_appimage_and_flatpak_both_install_through_the_selection(self):
        script=(ROOT/'scripts/PIC-build-linux-one-script.sh').read_text()
        self.assertNotIn('cp -a resources',script)
        self.assertIn('bash "$SOURCE_DIR/scripts/install-runtime-files.sh" "$SOURCE_DIR"',script)
        self.assertIn('bash scripts/install-runtime-files.sh . /app/share/$BIN_NAME',script)

if __name__=='__main__':
    unittest.main()
