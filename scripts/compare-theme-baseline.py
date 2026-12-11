#!/usr/bin/env python3
"""Compare two scripts/test-theme-baseline.sh output folders.

Text files (activation state, picker order) must match exactly. Renders are
compared pixel by pixel; a render differs when any pixel channel differs by
more than --tolerance (default 0). Differing renders get a diff image
(changed pixels in red over a dimmed copy) in --diff-dir.

Usage: scripts/compare-theme-baseline.py BEFORE AFTER [--diff-dir DIR]
Exit status 1 when anything differs or is missing.
"""
import argparse
import pathlib
import sys

from PIL import Image, ImageChops


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("before", type=pathlib.Path)
    parser.add_argument("after", type=pathlib.Path)
    parser.add_argument("--diff-dir", type=pathlib.Path)
    parser.add_argument("--tolerance", type=int, default=0)
    args = parser.parse_args()
    before = {path.name for path in args.before.iterdir() if path.is_file()}
    after = {path.name for path in args.after.iterdir() if path.is_file()}
    failed = False
    for name in sorted(before ^ after):
        side = "after" if name in before else "before"
        print(f"MISSING in {side}: {name}")
        failed = True
    same = 0
    for name in sorted(before & after):
        a, b = args.before / name, args.after / name
        if name.endswith(".txt"):
            if a.read_text() != b.read_text():
                print(f"TEXT DIFFERS: {name}")
                failed = True
            else:
                same += 1
            continue
        if not name.endswith(".png"):
            continue
        image_a = Image.open(a).convert("RGBA")
        image_b = Image.open(b).convert("RGBA")
        if image_a.size != image_b.size:
            print(f"SIZE DIFFERS: {name} {image_a.size} -> {image_b.size}")
            failed = True
            continue
        diff = ImageChops.difference(image_a, image_b)
        channels = diff.split()
        peak = max(channel.getextrema()[1] for channel in channels)
        if peak <= args.tolerance:
            same += 1
            continue
        mask = Image.eval(
            ImageChops.lighter(
                ImageChops.lighter(channels[0], channels[1]),
                ImageChops.lighter(channels[2], channels[3]),
            ),
            lambda value: 255 if value > args.tolerance else 0,
        )
        changed = mask.histogram()[255]
        box = mask.getbbox()
        print(f"PIXELS DIFFER: {name} {changed} px, peak {peak}, box {box}")
        failed = True
        if args.diff_dir:
            args.diff_dir.mkdir(parents=True, exist_ok=True)
            dimmed = Image.blend(image_b.convert("RGB"), Image.new("RGB", image_b.size), 0.6)
            dimmed.paste((255, 0, 0), mask=mask)
            dimmed.save(args.diff_dir / name)
    print(f"SUMMARY: {same} identical, {'differences found' if failed else 'no differences'}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
