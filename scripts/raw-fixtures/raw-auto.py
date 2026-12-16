"""Score RAW Auto captures against paired sRGB JPGs. No image data leaves the machine."""
import argparse
import csv
from pathlib import Path

import numpy as np
from PIL import Image, ImageOps

VERSIONS = ("scene2", "auto", "ev", "tone", "candidate", "finished")


def measure(path, height_fraction):
    with Image.open(path) as image:
        image.thumbnail((900, 900))
        image = ImageOps.exif_transpose(image).convert("RGB")
        pixels = np.asarray(image, dtype=float)[:int(image.height * height_fraction)]
    if not pixels.size:
        raise ValueError("empty scoring area")
    y = pixels @ np.array([0.2126, 0.7152, 0.0722])
    high = pixels.max(axis=2)
    saturation = (high - pixels.min(axis=2)) / np.maximum(high, 1)
    return np.array([
        *np.percentile(y, [5, 50, 95]),
        100 * (high >= 254).mean(),
        100 * saturation.mean(),
        (pixels[:, :, 0] - pixels[:, :, 1]).mean(),
        (pixels[:, :, 2] - pixels[:, :, 1]).mean(),
    ])


def score(manifest, captures, height_fraction, output):
    if not 0 < height_fraction <= 1:
        raise ValueError("height fraction must be in (0, 1]")
    with manifest.open(newline="") as pairs:
        rows = list(csv.DictReader(pairs))
    if not rows or len(rows) != len(list(captures.glob("*-candidate.png"))):
        raise ValueError("expected one candidate per pair")
    results = []
    for index, row in enumerate(rows, 1):
        if int(row["id"]) != index:
            raise ValueError("manifest must follow capture order starting at 1")
        reference = measure(row["finished"], height_fraction)
        for version in VERSIONS:
            values = reference if version == "finished" else measure(
                captures / f"{index}-{version}.png", height_fraction
            )
            # A global screening score. Preserve the individual measurements
            # so no aggregate can hide clipping or a colour shift.
            error = abs(values - reference) @ [0.2, 0.4, 0.2, 0, 0.51, 0, 0]
            results.append((index, row["split"], version, *values.round(4), round(error, 4)))
    with output.open("x", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(("id", "split", "version", "p05", "p50", "p95",
                         "clip_pct", "sat_pct", "red_green", "blue_green", "error"))
        writer.writerows(results)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("captures", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--height-fraction", type=float, default=1.0,
                        help="score the same upper fraction of every version")
    args = parser.parse_args()
    score(args.manifest, args.captures, args.height_fraction, args.output)
