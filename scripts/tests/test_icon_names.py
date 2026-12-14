"""The icon bundle holds the icons PIC uses: every name the code asks for is bundled, and nothing else.

Used names are the `*-symbolic` names written in src/ and themes/, plus the
Draw tool's full-colour variants, which src/edit/draw_ui.rs builds at run time
as `/picrs/icons/<tool>-{dark,light}.svg` from each `draw-*-symbolic` name.
"""
from pathlib import Path
import re
import unittest
import xml.etree.ElementTree as ET

ROOT=Path(__file__).resolve().parents[2]

# Names the code uses that the bundle does not provide.
NOT_BUNDLED={
    # A test value in src/infobar.rs, not an icon.
    'sentinel-symbolic',
}

def served_names():
    names={}
    for entry in ET.parse(ROOT/'resources/icons.gresource.xml').getroot().iter('file'):
        names[entry.get('alias').rsplit('/',1)[1][:-len('.svg')]]=entry.text
    return names

def used_names():
    used=set()
    for folder in ('src','themes'):
        for path in (ROOT/folder).rglob('*'):
            if path.suffix in ('.rs','.css','.ui','.json','.toml') and path.is_file():
                used.update(re.findall(r'[a-z0-9]+(?:-[a-z0-9]+)*-symbolic',path.read_text(errors='ignore')))
    for name in [n for n in used if n.startswith('draw-')]:
        tool=name[:-len('-symbolic')]
        used.update({f'{tool}-dark',f'{tool}-light'})
    return used

class IconNames(unittest.TestCase):
    def test_every_icon_name_the_code_uses_is_bundled(self):
        missing=sorted(used_names()-set(served_names())-NOT_BUNDLED)
        self.assertEqual(missing,[],'add these to resources/icon-names.txt and run scripts/build-icon-bundle.sh')

    def test_every_bundled_icon_is_used(self):
        unused=sorted(set(served_names())-used_names())
        self.assertEqual(unused,[],'remove these from resources/icon-names.txt or custom-icons/ and run scripts/build-icon-bundle.sh')

    def test_the_bundle_serves_the_listed_names_and_custom_icons_from_their_sources(self):
        listed={line.split('#',1)[0].strip() for line in (ROOT/'resources/icon-names.txt').read_text().splitlines()}-{''}
        custom={p.stem for p in (ROOT/'resources/custom-icons').glob('*.svg')}
        imported={p.stem for p in (ROOT/'resources/icons').glob('*.svg')}
        self.assertEqual(imported,listed-custom)
        expected={name:f'icons/{name}.svg' for name in imported}
        expected.update({name:f'custom-icons/{name}.svg' for name in custom})
        self.assertEqual(served_names(),expected)

if __name__=='__main__':
    unittest.main()
