#!/usr/bin/env python3
"""Align and measure the opt-in RAW Stage 1.1 outputs (OpenCV, NumPy, Pillow)."""
import argparse
import colorsys
import csv
import io
import json
from pathlib import Path
import re

import cv2
import numpy as np
from PIL import Image, ImageCms, ImageDraw, ImageOps

REFERENCES = ("pic", "darktable", "rawtherapee", "camera")
VARIANTS = ("sampled-stock", "fixed-d65-profile", "fixed-daylight-wb",
            "unit-exposure", "common-gamut", "linear-base-tone")
CHART = "Sony_A7II_Chart"
SRGB = ImageCms.createProfile("sRGB")
LUMA = np.array([0.2126, 0.7152, 0.0722])


def load(path):
    image = Image.open(path)
    profile = image.info.get("icc_profile")
    image = ImageOps.exif_transpose(image).convert("RGB")
    if profile:
        image = ImageCms.profileToProfile(image, io.BytesIO(profile), SRGB, outputMode="RGB")
    size = tuple(round(dim * 1800 / max(image.size)) for dim in image.size)
    return np.array(image.resize(size, Image.Resampling.LANCZOS))


def features(rgb):
    gray = cv2.cvtColor(rgb, cv2.COLOR_RGB2GRAY)
    gray = cv2.createCLAHE(clipLimit=3.0).apply(gray)
    return cv2.SIFT_create(nfeatures=3500).detectAndCompute(gray, None)


def align(rgb, target_shape, reference):
    source, descriptors = features(rgb)
    if descriptors is None or reference[1] is None:
        raise ValueError("image has insufficient features for registration")
    matches = cv2.BFMatcher().knnMatch(descriptors, reference[1], k=2)
    pairs = [(source[a.queryIdx].pt, reference[0][a.trainIdx].pt)
             for a, b in matches if a.distance < 0.76 * b.distance]
    if len(pairs) < 20:
        raise ValueError(f"only {len(pairs)} candidate feature matches")
    points = np.float32(pairs)
    matrix, inliers = cv2.estimateAffinePartial2D(
        np.ascontiguousarray(points[:, 0]), np.ascontiguousarray(points[:, 1]),
        ransacReprojThreshold=3.0)
    if matrix is None or inliers.sum() < 18:
        raise ValueError("insufficient registration inliers")
    matched = inliers.ravel().astype(bool)
    errors = np.linalg.norm(cv2.transform(points[matched, :1], matrix)[:, 0]
                            - points[matched, 1], axis=1)
    warped, valid = warp(rgb, target_shape, matrix)
    return warped, valid, {"inliers": int(inliers.sum()),
                           "median_error_px": round(float(np.median(errors)), 3),
                           "matrix": matrix.tolist()}


def warp(rgb, target_shape, matrix):
    height, width = target_shape
    warped = cv2.warpAffine(rgb, matrix, (width, height), flags=cv2.INTER_LINEAR)
    valid = cv2.warpAffine(np.ones(rgb.shape[:2], np.uint8), matrix,
                           (width, height), flags=cv2.INTER_NEAREST).astype(bool)
    return warped, valid


def linear(rgb):
    return np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)


def lab_d50(rgb):
    # Composite linear sRGB to XYZ D50 via Bradford adaptation.
    to_d50 = np.array([[0.4360747, 0.3850649, 0.1430804],
                       [0.2225045, 0.7168786, 0.0606169],
                       [0.0139322, 0.0971045, 0.7141733]])
    normalized = linear(rgb) @ to_d50.T / [0.96422, 1.0, 0.82521]
    f = np.where(normalized > (6/29)**3, np.cbrt(normalized),
                 normalized / (3*(6/29)**2) + 4/29)
    x, y, z = f.T
    return np.stack([116*y-16, 500*(x-y), 200*(y-z)], axis=1)


def de76(measured, reference):
    return np.linalg.norm(measured - reference, axis=1)


def chart_masks(shape):
    height, width = shape
    # Standard 24-patch panel only. Centers digitized on the 700x468 Darktable preview.
    xgrid = [298.5, 327, 355, 384, 412, 440]
    ygrid = [183.5, 212, 240.5, 269]
    regions = {}
    for row, y in enumerate(ygrid, 1):
        for col, x in enumerate(xgrid):
            x0, x1 = [round((x + dx) * width / 700) for dx in (-5, 5)]
            y0, y1 = [round((y + dy) * height / 468) for dy in (-5, 5)]
            regions[f"{chr(65+col)}{row}"] = np.s_[y0:y1, x0:x1]
    return regions


def photograph_masks(name, shape):
    height, width = shape
    regions = {"frame_inset": np.s_[height//20:height-height//20, width//20:width-width//20],
               "center": np.s_[height*2//5:height*3//5, width*2//5:width*3//5]}
    if name == "DSC_6794":
        x0, x1 = [round(x*width/6016) for x in (2808, 3058)]
        y0, y1 = [round(y*height/4016) for y in (1968, 2128)]
        regions["shirt"] = np.s_[y0:y1, x0:x1]
    return regions


def metrics(rgb, mask):
    pixels = rgb[mask] / 255.0
    mean = pixels.mean(axis=0)
    values = linear(pixels) @ LUMA
    lstar = np.where(values > (6/29)**3, 116*np.cbrt(values)-16, (29/3)**3*values)
    return {"pixels": len(pixels), "mean_rgb": (mean*255).round(3).tolist(),
            "hue_deg_of_mean": round(colorsys.rgb_to_hsv(*mean)[0]*360, 3),
            "mean_lstar": round(float(lstar.mean()), 3),
            "lstar_p05_p50_p95": np.percentile(lstar, [5, 50, 95]).round(3).tolist(),
            "any_channel_255_pct": round(float(100*np.mean(pixels.max(axis=1) == 1)), 3)}


def sheet(path, panels, crop=None):
    if not panels:
        return
    cell_width, cell_height = 350, 270
    columns = 2 if len(panels) <= 4 else 3
    rows = (len(panels) + columns - 1) // columns
    canvas = Image.new("RGB", (cell_width*columns, cell_height*rows), "#172520")
    draw = ImageDraw.Draw(canvas)
    for i, (name, panel) in enumerate(panels.items()):
        x, y = (i % columns)*cell_width, (i//columns)*cell_height
        image = Image.fromarray(panel if crop is None else panel[crop])
        image = ImageOps.contain(image, (cell_width-16, cell_height-33), Image.Resampling.LANCZOS)
        canvas.paste(image, (x+(cell_width-image.width)//2, y+24+(cell_height-33-image.height)//2))
        draw.text((x+9, y+6), name, fill="white")
    canvas.save(path, quality=94, subsampling=0)


def analyze(root, name, nominal):
    assets = {kind: root / ("pic" if kind == "pic" else "refs") /
              f"{name}-{kind}.{'jpg' if kind == 'camera' else 'png'}" for kind in REFERENCES}
    assets.update({kind: root / "pic" / f"{name}-{kind}.png" for kind in VARIANTS})
    anchor = "darktable" if name == CHART else "pic"
    master = load(assets[anchor])
    shape = master.shape[:2]
    reference = features(master)
    responses, registrations, failures, validity = {}, {}, {}, {}
    for kind, path in assets.items():
        if not path.is_file() or not path.stat().st_size:
            failures[kind] = "missing"
            continue
        try:
            rgb = master if kind == anchor else load(path)
            if kind in VARIANTS[1:]:
                stock_registration = registrations.get("sampled-stock")
                if not stock_registration:
                    raise ValueError("sampled stock must register before applying the same transform")
                rgb, valid = warp(rgb, shape, np.array(stock_registration["matrix"]))
                registrations[kind] = {"reuses": "sampled-stock"}
            elif kind != anchor:
                rgb, valid, registration = align(rgb, shape, reference)
                registrations[kind] = registration
            else:
                valid = np.ones(shape, dtype=bool)
            responses[kind], validity[kind] = rgb, valid
        except (OSError, ValueError, cv2.error) as error:
            failures[kind] = str(error)
    if not responses:
        raise ValueError(f"no renderings for {name}")
    valid = np.logical_and.reduce(list(validity.values()))
    regions = chart_masks(shape) if name == CHART else photograph_masks(name, shape)
    common_masks = {region: valid[crop] for region, crop in regions.items()}
    if name == "DSC_6794":
        # Reused by every renderer. Image content never selects a per-renderer mask.
        shirt = master[regions["shirt"]].astype(np.int16)
        common_masks["shirt"] &= (shirt[..., 0] >= 70) & (
            shirt[..., 0] - np.maximum(shirt[..., 1], shirt[..., 2]) >= 22)
    np.savez_compressed(root / f"{name}-masks.npz", overlap=valid, **common_masks)
    result = {"anchor": anchor, "size": list(shape[::-1]), "registration": registrations,
              "omissions": failures, "regions": {k: [[s.start, s.stop] for s in v]
                                             for k, v in regions.items()}, "renderings": {}}
    for kind, rgb in responses.items():
        result["renderings"][kind] = {key: metrics(rgb[crop], common_masks[key])
                                      for key, crop in regions.items()}
    if name == CHART and nominal:
        names = sorted(nominal, key=lambda patch: (int(patch[1:]), patch[0]))
        reference_lab = np.array([nominal[p] for p in names])
        result["chart_reference"] = {"method": "sRGB to Bradford D50 Lab, unadjusted CIE76",
                                     "patch_order": names, "nominal_lab": reference_lab.tolist(),
                                     "renderings": {}}
        for kind, panels in result["renderings"].items():
            rgb = np.array([panels[p]["mean_rgb"] for p in names]) / 255
            lab = lab_d50(rgb)
            errors = de76(lab, reference_lab)
            # Keep the neutral display tone error separate from neutral chroma.
            result["chart_reference"]["renderings"][kind] = {
                "mean_de76": round(float(errors.mean()), 3),
                "max_de76": round(float(errors.max()), 3),
                "orange_A2_de76": round(float(errors[names.index("A2")]), 3),
                "neutral_mean_abs_lstar_error": round(float(np.mean(abs(lab[-6:, 0]-reference_lab[-6:, 0]))), 3),
                "neutral_mean_chroma": round(float(np.mean(np.linalg.norm(lab[-6:, 1:], axis=1))), 3),
                "patch_de76": errors.round(3).tolist(),
                "patch_lab": lab.round(3).tolist(),
            }
    crop = regions.get("shirt")
    sheet(root / f"{name}-references.jpg", {k: responses[k] for k in REFERENCES if k in responses})
    sheet(root / f"{name}-variants.jpg", {k: responses[k] for k in VARIANTS if k in responses}, crop)
    if crop:
        sheet(root / f"{name}-shirt.jpg", {k: responses[k] for k in REFERENCES if k in responses}, crop)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("fixtures", nargs="+")
    parser.add_argument("--chart-reference", type=Path)
    args = parser.parse_args()
    cv2.setNumThreads(2)
    cv2.setRNGSeed(11)
    nominal = {}
    if args.chart_reference:
        for line in args.chart_reference.read_text().splitlines():
            fields = line.split()
            if fields and re.fullmatch(r"[A-F][1-4]", fields[0]):
                nominal[fields[0]] = [float(value.replace(",", ".")) for value in fields[1:4]]
        if len(nominal) != 24:
            raise ValueError("expected 24 chart patch measurements")
    all_results = {name: analyze(args.output, name, nominal) for name in args.fixtures}
    (args.output / "measurements.json").write_text(json.dumps(all_results, indent=2, allow_nan=False))
    with (args.output / "measurements.csv").open("w", newline="") as stream:
        rows = csv.writer(stream)
        rows.writerow(["fixture", "rendering", "region", "pixels", "r", "g", "b", "hue_deg",
                       "mean_lstar", "lstar_p05", "lstar_p50", "lstar_p95", "any_channel_255_pct"])
        for name, result in all_results.items():
            for rendering, regions in result["renderings"].items():
                for region, m in regions.items():
                    rows.writerow([name, rendering, region, m["pixels"], *m["mean_rgb"],
                                   m["hue_deg_of_mean"], m["mean_lstar"],
                                   *m["lstar_p05_p50_p95"], m["any_channel_255_pct"]])


if __name__ == "__main__":
    main()
