"""Exercise package staging with actual tracked-layout icons and fake build tools."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET

ROOT=Path(__file__).resolve().parents[2]

class PackageIcons(unittest.TestCase):
    def test_native_packages_install_the_appimage_icon(self):
        """deb, rpm and Arch packages install the AppImage's hicolor app icon."""
        app_id='io.github.froggy744.PIC'
        icon=f'usr/share/icons/hicolor/256x256/apps/{app_id}.png'
        with tempfile.TemporaryDirectory() as tmp:
            tmp=Path(tmp);tools=tmp/'tools';tools.mkdir();out=tmp/'out';out.mkdir()
            tree={'usr/bin/pic-rs':'','usr/libexec/pic-rs':'','usr/share/pic-rs/themes/.keep':'',
                  'usr/share/pic-rs/images/.keep':'',f'usr/share/applications/{app_id}.desktop':'',
                  f'usr/share/metainfo/{app_id}.metainfo.xml':'','usr/lib/.keep':'',icon:'test-png'}
            unpack=''.join(f'mkdir -p "squashfs-root/{Path(path).parent}"\nprintf %s "{body}" > "squashfs-root/{path}"\n'
                           for path,body in tree.items())
            appimage=tmp/'PIC.AppImage'
            appimage.write_text('#!/bin/sh\n[ "$1" = --appimage-extract ] || exit 1\n'+unpack);appimage.chmod(0o755)
            readelf=tools/'readelf'
            readelf.write_text('#!/bin/sh\ncase "$1" in\n-h) echo "  Machine:                           Advanced Micro Devices X86-64";;\n'
                               '-VW) echo "  0x0010:   Name: GLIBC_2.34  Flags: none  Version: 2";;\nesac\n');readelf.chmod(0o755)
            nfpm=tools/'nfpm'
            nfpm.write_text('#!/bin/sh\nwhile [ $# -gt 0 ]; do case $1 in --config) c=$2; shift;; --packager) p=$2; shift;; esac; shift; done\n'
                            f'cp "$c" "$TEST_OUT/$p.yaml"\nsrc=$(grep -B1 "dst: /{icon}" "$c" | sed -n \'s/.*src: "\\(.*\\)"/\\1/p\')\n'
                            'cp "$src" "$TEST_OUT/$p-icon.png"\n');nfpm.chmod(0o755)
            env=dict(os.environ,PATH=f'{tools}:/usr/bin:/bin',TEST_OUT=str(out),PIC_DIST_DIR=str(tmp/'dist'))
            result=subprocess.run(['bash',str(ROOT/'scripts/build-native-packages.sh'),'--appimage',str(appimage),'--version','1.0.0'],
                                  cwd=tmp,env=env,text=True,capture_output=True)
            self.assertEqual(result.returncode,0,result.stdout+result.stderr)
            for packager in ('deb','rpm','archlinux'):
                with self.subTest(packager=packager):
                    self.assertEqual((out/f'{packager}-icon.png').read_text(),'test-png')

    def test_generator_requires_explicit_artwork(self):
        result=subprocess.run(['bash',str(ROOT/'scripts/generate-icon.sh')],cwd='/tmp',text=True,capture_output=True)
        self.assertNotEqual(result.returncode,0)
        self.assertIn('Usage:',result.stderr)

    def run_bundle(self,listed,theme_icons,custom_icons,stale=()):
        tmp=tempfile.TemporaryDirectory();self.addCleanup(tmp.cleanup)
        root=Path(tmp.name)/'checkout with spaces'
        (root/'scripts').mkdir(parents=True)
        (root/'resources/icons').mkdir(parents=True)
        (root/'resources/custom-icons').mkdir()
        (root/'resources/icon-names.txt').write_text('# imported names\n'+''.join(n+'\n' for n in listed))
        for name in custom_icons: (root/f'resources/custom-icons/{name}.svg').write_text(f'<svg id="custom-{name}"/>')
        (root/'resources/custom-icons/LICENSE.txt').write_text('licence')
        for name in stale: (root/f'resources/icons/{name}.svg').write_text('<svg/>')
        shutil.copy2(ROOT/'scripts/build-icon-bundle.sh',root/'scripts/build-icon-bundle.sh')
        theme=Path(tmp.name)/'theme'
        for context,name in theme_icons:
            (theme/context).mkdir(parents=True,exist_ok=True)
            (theme/context/f'{name}.svg').write_text(f'<svg id="theme-{name}"><g fill="#2e3436"></g></svg>')
        (theme/'symbolic').mkdir(exist_ok=True)
        tools=Path(tmp.name)/'tools';tools.mkdir()
        p=tools/'glib-compile-resources';p.write_text('#!/bin/sh\nfor arg do\n case "$arg" in --target=*) touch "${arg#--target=}";; esac\ndone\n');p.chmod(0o755)
        result=subprocess.run(['bash',str(root/'scripts/build-icon-bundle.sh'),str(theme)],cwd=tmp.name,env=dict(os.environ,PATH=f'{tools}:/usr/bin:/bin'),text=True,capture_output=True)
        return result,root

    def test_bundle_imports_only_listed_names_and_serves_custom_originals(self):
        result,root=self.run_bundle(
            listed=['go-next-symbolic','compare-sync-symbolic','sidebar-show-symbolic','sidebar-hide-symbolic','view-sidebar-symbolic','folder'],
            theme_icons=[('symbolic/actions','go-next-symbolic'),('symbolic/actions','unused-symbolic'),('symbolic/actions','compare-sync-symbolic'),
                         ('symbolic/ui','sidebar-show-symbolic'),('scalable/places','folder')],
            custom_icons=['compare-sync-symbolic','pic-photo-grid-symbolic','draw-pen-dark'],
            stale=['stale-symbolic'])
        self.assertEqual(result.returncode,0,result.stderr)
        self.assertTrue((root/'resources/icons.gresource').exists())
        entries={}
        for f in ET.parse(root/'resources/icons.gresource.xml').getroot().iter('file'):
            entries[f.get('alias')]=f.text
        self.assertEqual(entries,{
            'icons/draw-pen-dark.svg':'custom-icons/draw-pen-dark.svg',
            'icons/folder.svg':'icons/folder.svg',
            'icons/scalable/actions/compare-sync-symbolic.svg':'custom-icons/compare-sync-symbolic.svg',
            'icons/scalable/actions/go-next-symbolic.svg':'icons/go-next-symbolic.svg',
            'icons/scalable/actions/pic-photo-grid-symbolic.svg':'custom-icons/pic-photo-grid-symbolic.svg',
            'icons/scalable/actions/sidebar-hide-symbolic.svg':'icons/sidebar-hide-symbolic.svg',
            'icons/scalable/actions/sidebar-show-symbolic.svg':'icons/sidebar-show-symbolic.svg',
            'icons/scalable/actions/view-sidebar-symbolic.svg':'icons/view-sidebar-symbolic.svg',
        })
        self.assertEqual(sorted(p.name for p in (root/'resources/icons').iterdir()),
            ['folder.svg','go-next-symbolic.svg','sidebar-hide-symbolic.svg','sidebar-show-symbolic.svg','view-sidebar-symbolic.svg'])
        self.assertIn('matrix(-1 0 0 1 16 0)',(root/'resources/icons/sidebar-hide-symbolic.svg').read_text())
        self.assertIn('custom-compare-sync-symbolic',(root/'resources/custom-icons/compare-sync-symbolic.svg').read_text())

    def test_bundle_refuses_a_listed_name_the_theme_does_not_ship(self):
        result,_=self.run_bundle(listed=['gone-symbolic'],theme_icons=[('symbolic/actions','go-next-symbolic')],custom_icons=[])
        self.assertNotEqual(result.returncode,0)
        self.assertIn('gone-symbolic',result.stderr)
