#!/usr/bin/env python3
"""Stage 1.6 combined RAW rendering experiments. Diagnostic only: nothing here is
reachable from PIC, and no recipe can select a variant."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import random
import re
import runpy
import struct
import subprocess
import time

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageOps

here = Path(__file__).parent
tone = runpy.run_path(str(here / "tone-stage14.py"))
profile = runpy.run_path(str(here / "profile-stage15.py"))
gamut, exposure = tone["gamut"], tone["exposure"]
compare = exposure["compare"]
LUMA = gamut["LUMA"]

# Frozen candidate table: id -> (exposure, tone, gamut, white blend, group, label).
# exposure: stock | half | robust | unit (Stage 1.3 estimators, unchanged)
# tone: scene2 | no-s | sigmoid | rational-shoulder (Stage 1.4 curves, unchanged)
# gamut: stock (per-channel peak compression before tone, final fit)
#        soft (Stage 1.2 soft luminance ray after tone) | oklab (hard OKLab benchmark)
# blend: rule (smoothstep on the variant's own mapped Y from 0.82)
#        stock-weight (the fraction Scene2's curve gives the same post-gamut Y)
VARIANTS = {
    "P1": ("stock", "scene2", "stock", "rule", "primary", "Scene2 (stock)"),
    "P2": ("half", "no-s", "stock", "rule", "primary", "Half exposure + no S"),
    "P3": ("stock", "no-s", "stock", "rule", "primary", "Stock exposure + no S"),
    "P4": ("stock", "sigmoid", "stock", "rule", "primary", "Stock exposure + sigmoid"),
    "P5": ("half", "sigmoid", "stock", "rule", "primary", "Half exposure + sigmoid"),
    "P6": ("stock", "rational-shoulder", "soft", "rule", "primary", "Rational shoulder + soft ray"),
    "P7": ("stock", "rational-shoulder", "stock", "rule", "primary", "Rational shoulder + stock gamut"),
    "P8": ("robust", "no-s", "stock", "rule", "primary", "Robust midtones + no S"),
    "P9": ("unit", "no-s", "stock", "rule", "primary", "Unit gain + no S"),
    "X1": ("half", "scene2", "stock", "rule", "isolated", "Half exposure only"),
    "X2": ("robust", "scene2", "stock", "rule", "isolated", "Robust midtones only"),
    "X3": ("unit", "scene2", "stock", "rule", "isolated", "Unit gain only"),
    "X4": ("stock", "scene2", "soft", "rule", "isolated", "Soft ray only"),
    "X5": ("stock", "scene2", "oklab", "rule", "isolated", "Hard OKLab only (benchmark)"),
    "X6": ("stock", "rational-shoulder", "oklab", "rule", "isolated", "Rational + hard OKLab (benchmark)"),
    "B3": ("stock", "no-s", "stock", "stock-weight", "blend", "P3 with stock white weight"),
    "B4": ("stock", "sigmoid", "stock", "stock-weight", "blend", "P4 with stock white weight"),
    "B5": ("half", "sigmoid", "stock", "stock-weight", "blend", "P5 with stock white weight"),
    "B6": ("stock", "rational-shoulder", "soft", "stock-weight", "blend", "P6 with stock white weight"),
    "B7": ("stock", "rational-shoulder", "stock", "stock-weight", "blend", "P7 with stock white weight"),
}
PRIMARY = [k for k, v in VARIANTS.items() if v[4] == "primary"]
GAIN_KEY = {"stock": "scene2", "half": "half-stock", "robust": "robust", "unit": "unit"}
TONE_MODE = {"scene2": 0, "no-s": 1, "rational-shoulder": 2, "sigmoid": 4}
GAMUT_MODE = {"stock": 0, "soft": 1, "oklab": 2}
MAIN = "DSC_6794"
RELATED = ("DSC_6790", "DSC_6794", "DSC_6795", "DSC_6797")
CHARTS = (exposure["DAYLIGHT"], exposure["TUNGSTEN"])
CANON = "Canon_EOS_6D"


def smooth(t):
    u = np.clip((t-.82)/.18, 0, 1)
    return u*u*(3-2*u)


def render(scene, gain, variant, recovery=np.float32(0), parts=False):
    """Unexposed linear sRGB -> display-linear RGB for one frozen variant."""
    _, curve_name, gamut_name, blend, *_ = VARIANTS[variant]
    color = gamut["vivid"](scene*np.float32(gain))
    inside = gamut["peak_compress"](color, False) if gamut_name == "stock" else color
    y = inside @ LUMA
    lit = y > 0
    yy = np.where(lit, y, np.float32(0))
    t = np.where(lit, tone["curve"](yy, recovery, curve_name), 0).astype(np.float32)
    ratio = np.divide(t, y, out=np.zeros_like(t), where=lit)
    a = inside*ratio[..., None]
    weight_from = t if blend == "rule" else tone["curve"](yy, recovery, "scene2")
    w = np.where(lit, smooth(weight_from), 0).astype(np.float32)
    b = np.where(lit[..., None], a + w[..., None]*(t[..., None]-a), 0)
    if gamut_name == "stock":
        out = b/np.maximum(b.max(axis=-1, keepdims=True), 1)
    elif gamut_name == "soft":
        out = gamut["luma_ray"](b, True)
    else:
        out = gamut["perceptual_clip"](b)
    out = np.where(lit[..., None], out, 0).astype(np.float32)
    return (out, inside, t, w) if parts else out


def rgb8(linear):
    return exposure["rgb8"](linear)


def lstar(y):
    return exposure["array_lstar"](y)


def pct(m):
    return float(np.mean(m)*100) if np.size(m) else None


def oklab_stats(rgb):
    lab = gamut["oklab"](np.maximum(rgb, 0).astype(np.float32))
    c = np.linalg.norm(lab[..., 1:], axis=-1)
    h = np.degrees(np.arctan2(lab[..., 2], lab[..., 1])) % 360
    return lab, c, h


def purple(rgb):
    lab, c, _ = oklab_stats(rgb)
    return (lab[..., 1] > 0) & (lab[..., 2] < 0) & (c > .02)


def summary(v):
    return gamut["summary"](np.asarray(v).ravel())


def skin_mask(stock_display):
    """Automatic warm-skin proxy on the stock render: OKLab hue 25-80 deg, chroma
    0.03-0.15, L 0.45-0.92. Also catches wood, brick and fabric; fixed per scene."""
    lab, c, h = oklab_stats(stock_display)
    return (h > 25) & (h < 80) & (c > .03) & (c < .15) & (lab[..., 0] > .45) & (lab[..., 0] < .92)


def bands(y):
    return tone["fixed_masks"](y)


def frame_metrics(out, inside_stock, base, masks, skin, camera=None):
    shade, mid, high = masks
    light = lstar(out @ LUMA)
    span = lambda z: float(np.percentile(z, 95)-np.percentile(z, 5)) if z.size else None
    m = {"band_lstar": {"shadow": float(np.median(light[shade])), "midtone": float(np.median(light[mid])),
                        "highlight": float(np.median(light[high]))},
         "frame_median_lstar": float(np.median(light)),
         "shadow_span": span(light[shade]), "highlight_span": span(light[high])}
    pairs = high[:, 1:] & high[:, :-1]
    m["highlight_neighbor_p95"] = float(np.percentile(np.abs(light[:, 1:]-light[:, :-1])[pairs], 95)) if pairs.any() else None
    spairs = shade[:, 1:] & shade[:, :-1]
    m["shadow_neighbor_p95"] = float(np.percentile(np.abs(light[:, 1:]-light[:, :-1])[spairs], 95)) if spairs.any() else None
    r = gamut["rails"](out)
    m["upper_rail_pct"], m["lower_rail_pct"] = r["any_high_pct"], r["any_low_pct"]
    m["encoded_255_pct"] = pct((gamut["encoded"](out) >= 254.5/255).any(axis=-1))
    _, c, _ = oklab_stats(out[high])
    m["highlight_chroma"] = summary(c)
    m["highlight_purple_pct"] = pct(purple(out[high]))
    m["purple_by_band_pct"] = {k: pct(purple(out[b])) for k, b in zip(("shadow", "midtone", "highlight"), masks)}
    m["vs_scene2_de00"] = summary(gamut["de00"](gamut["d50_lab"](out.reshape(-1, 3)), gamut["d50_lab"](base.reshape(-1, 3))))
    peak = inside_stock.max(axis=-1)
    sat = (peak > .025) & ((peak-inside_stock.min(axis=-1)) > .65*peak)
    if sat.any():
        d = gamut["delta_metrics"](out[sat], base[sat])
        m["saturated_vs_scene2"] = {"hue_p95": d["hue_degrees"]["p95"], "chroma_signed": d["chroma_mean_signed"],
                                    "de00_p95": d["de00"]["p95"]}
        _, cs, _ = oklab_stats(out[sat])
        m["saturated_chroma_mean"] = float(cs.mean())
    if skin.any():
        lab, c, h = oklab_stats(out[skin])
        m["skin_proxy"] = {"pixels": int(skin.sum()), "lstar_median": float(np.median(lstar(out[skin] @ LUMA))),
                           "chroma_median": float(np.median(c)), "hue_median": float(np.median(h))}
    if camera is not None:
        ref, valid, mono = camera
        ref_lin = compare["linear"](ref/255.)
        rl = lstar(ref_lin @ LUMA)
        cm = {"registered_pct": pct(valid), "monochrome_reference": mono}
        for k, b in zip(("shadow", "midtone", "highlight"), masks):
            sel = b & valid
            cm[k+"_delta_lstar_median"] = float(np.median(light[sel]-rl[sel])) if sel.any() else None
        if not mono:
            de = gamut["de00"](gamut["d50_lab"](out[valid]), gamut["d50_lab"](ref_lin[valid]))
            cm["de00"] = summary(de)
            sel = skin & valid
            if sel.sum() > 200:
                cm["skin_de00_median"] = float(np.median(gamut["de00"](gamut["d50_lab"](out[sel]), gamut["d50_lab"](ref_lin[sel]))))
                _, rc, rh = oklab_stats(ref_lin[sel])
                cm["skin_ref_lstar_median"] = float(np.median(rl[sel]))
                cm["skin_ref_chroma_median"] = float(np.median(rc))
                cm["skin_ref_hue_median"] = float(np.median(rh))
        m["vs_camera_jpeg"] = cm
    return m


def camera_reference(path, stock_full):
    """Register the camera JPEG onto the 1,800-px PIC grid. Returns (rgb, valid) or None."""
    if not path.exists() or path.stat().st_size < 100_000:
        return None, {"skipped": "no usable camera JPEG"}
    img = compare["load"](path)
    try:
        warped, valid, reg = compare["align"](img, stock_full.shape[:2], compare["features"](stock_full))
    except ValueError as error:
        return None, {"skipped": str(error)}
    _, c, _ = oklab_stats(compare["linear"](img[::8, ::8]/255.))
    mono = bool(np.median(c) < .004)
    return (warped, valid, mono), {"registration": reg, "monochrome": mono}


def sheet(path, panels, cell=(560, 400), columns=3, crop=None, scale=None):
    rows = (len(panels)+columns-1)//columns
    canvas = Image.new("RGB", (cell[0]*columns, cell[1]*rows), "#172520")
    draw = ImageDraw.Draw(canvas)
    for i, (name, panel) in enumerate(panels.items()):
        x, y = (i % columns)*cell[0], (i//columns)*cell[1]
        img = Image.fromarray(panel if crop is None else panel[crop])
        if scale:
            img = img.resize((img.width*scale, img.height*scale), Image.Resampling.NEAREST)
        img = ImageOps.contain(img, (cell[0]-12, cell[1]-30), Image.Resampling.LANCZOS)
        canvas.paste(img, (x+(cell[0]-img.width)//2, y+24))
        draw.text((x+8, y+6), name, fill="white")
    canvas.save(path, quality=93, subsampling=0)


def densest_window(mask, size):
    s = cv2.boxFilter(mask.astype(np.float32), -1, (size, size), normalize=False)
    y, x = np.unravel_index(np.argmax(s), s.shape)
    h, w = mask.shape
    y0, x0 = int(np.clip(y-size//2, 0, h-size)), int(np.clip(x-size//2, 0, w-size))
    return np.s_[y0:y0+size, x0:x0+size]


def chart_block(name, out8, ctx, nominal, rows):
    shape, matrix, boxes, masks = ctx
    return exposure["chart_eval"](gamut["warp"](out8, shape, matrix), boxes, masks, nominal, None, rows, name)


def patch_regressions(rows):
    """Per-patch ΔE00 change from Scene2 for every chart and variant."""
    table = {}
    for fixture, variant, patch, *_, de76, de00 in rows:
        table.setdefault(fixture, {}).setdefault(variant, {})[patch] = (float(de00), float(de76))
    result = {}
    for fixture, by in table.items():
        base = by["P1"]
        result[fixture] = {}
        for v, patches in by.items():
            delta = {p: patches[p][0]-base[p][0] for p in patches}
            worst = sorted(delta.items(), key=lambda kv: -kv[1])[:4]
            neutral = [p for p in patches if p.endswith("4")]
            result[fixture][v] = {"worse_by_1": sum(d > 1 for d in delta.values()),
                                  "worse_by_3": sum(d > 3 for d in delta.values()),
                                  "better_by_1": sum(d < -1 for d in delta.values()),
                                  "worst": [(p, round(d, 2)) for p, d in worst],
                                  "neutral_de00_mean": float(np.mean([patches[p][0] for p in neutral])),
                                  "neutral_de76_mean": float(np.mean([patches[p][1] for p in neutral]))}
    return result


def gains_for(name, stage13, extra=None):
    data = json.loads((stage13/"out/exposure-data.json").read_text())["fixtures"]
    if name in data:
        return {k: data[name]["methods"][GAIN_KEY[k]]["gain"] for k in GAIN_KEY}
    tiles, scene, log = extra
    estimates, _ = exposure["gain_estimates"](tiles, scene.reshape(-1, 3)[::17])
    run = re.search(r"gain=([\d.]+)", log)
    assert run and abs(float(run[1])-estimates["scene2"]) < 1e-4, (name, run, estimates["scene2"])
    return {k: estimates[GAIN_KEY[k]] for k in GAIN_KEY}


def evaluate_fixture(name, scene, gains, out, ref_path, nominal=None, chart_ctx=None, rows=None, variants=VARIANTS):
    sample = scene[::4, ::4]
    stock_inside = gamut["peak_compress"](gamut["vivid"](sample*np.float32(gains["stock"])), False)
    masks = bands(stock_inside @ LUMA)
    base = render(sample, gains["stock"], "P1")
    skin = skin_mask(base)
    full = {}
    stock_full = rgb8(render(scene, gains["stock"], "P1"))
    cam, cam_info = camera_reference(ref_path, stock_full)
    cam_s = None if cam is None else (cam[0][::4, ::4], cam[1][::4, ::4], cam[2])
    result = {"gains": gains, "camera_reference": cam_info, "skin_proxy_pixels": int(skin.sum()), "variants": {}}
    for v in variants:
        g = gains[VARIANTS[v][0]]
        o = render(sample, g, v)
        m = frame_metrics(o, stock_inside, base, masks, skin, cam_s)
        m["gain"] = g
        full[v] = stock_full if v == "P1" else rgb8(render(scene, g, v))
        if chart_ctx:
            m["chart"] = chart_block(name, full[v], chart_ctx, nominal, rows)
            rows[-24:] = [(r[0], v, *r[2:]) for r in rows[-24:]]
        result["variants"][v] = m
    # Visuals: full frames and fixed-grid crops (highlight-dense and skin/midtone-dense windows).
    sheet(out/f"{name}-primary.jpg", {f"{v} · {VARIANTS[v][5]}": full[v] for v in PRIMARY if v in full})
    rest = {f"{v} · {VARIANTS[v][5]}": full[v] for v in variants if v not in PRIMARY}
    if rest:
        sheet(out/f"{name}-controls.jpg", {"P1 · Scene2": full["P1"], **rest}, columns=4, cell=(440, 320))
    if cam is not None:
        full_ref = np.where(cam[1][..., None], cam[0], 0).astype(np.uint8)
    hi_full = cv2.resize(masks[2].astype(np.uint8), stock_full.shape[1::-1], interpolation=cv2.INTER_NEAREST)
    skin_full = cv2.resize((skin if skin.sum() > 400 else masks[1]).astype(np.uint8), stock_full.shape[1::-1],
                           interpolation=cv2.INTER_NEAREST)
    for tag, mask in (("highlight", hi_full), ("subject", skin_full)):
        crop = densest_window(mask, 260)
        panels = {f"{v}": full[v] for v in PRIMARY if v in full}
        if cam is not None:
            panels["camera JPEG"] = full_ref
        sheet(out/f"{name}-crop-{tag}.jpg", panels, cell=(360, 390), columns=5, crop=crop, scale=2)
        result[f"crop_{tag}"] = [crop[0].start, crop[0].stop, crop[1].start, crop[1].stop]
    return result, full


def nikon_trace(stage15, out):
    """Carry the Stage 1.5 fixed masks through every variant, reconstructed and bypassed."""
    cap = stage15/"capture"
    prof = json.loads((cap/f"{MAIN}-profile.json").read_text())
    camera = gamut["load_scene"](cap/f"{MAIN}-camera-stock.rgbf32")[::4, ::4]
    without = gamut["load_scene"](cap/f"{MAIN}-camera-no-rebuild.rgbf32")[::4, ::4]
    _, _, ctl = profile["controls"](camera, without, prof)
    g0 = np.float32(prof["gain"])
    stock_scene, bypass_scene = ctl["stock"]/g0, ctl["reconstruction-bypass"]/g0
    saved = np.load(stage15/"out"/f"{MAIN}-masks.npz")
    high, pink_mask = saved["highlights"], saved["sigmoid_pink"]
    table = np.genfromtxt(cap/f"{MAIN}-cfa.csv", delimiter=",", names=True)
    blue_clip = (table["at_white_b"] > 0).reshape(high.shape)
    green_clip = (table["at_white_g"] > 0).reshape(high.shape)
    data = {}
    for v in VARIANTS:
        g = {"stock": prof["gain"], **TRACE_GAINS}[VARIANTS[v][0]]
        res = {}
        for label, sc in (("reconstructed", stock_scene), ("bypass", bypass_scene)):
            o = render(sc, g, v)
            light = lstar(o @ LUMA)
            p = purple(o)
            sel = o[pink_mask]
            matched = profile["at_luminance"](sel)
            _, cm, _ = oklab_stats(matched)
            _, cd, _ = oklab_stats(sel)
            hp = p & high
            res[label] = {"fixed_pink_mask_still_purple_pct": pct(p[pink_mask]),
                          "highlight_band_purple_pct": pct(p[high]),
                          "fixed_mask_matched_Y_chroma_median": float(np.median(cm)),
                          "fixed_mask_display_chroma": summary(cd),
                          "highlight_span": float(np.percentile(light[high], 95)-np.percentile(light[high], 5)),
                          "highlight_median_lstar": float(np.median(light[high])),
                          "variant_purple_blue_site_clipped_pct": pct(blue_clip[hp]) if hp.any() else None,
                          "variant_purple_green_site_clipped_pct": pct(green_clip[hp]) if hp.any() else None,
                          "non_purple_highlight_blue_site_clipped_pct": pct(blue_clip[high & ~p])}
        res["reconstruction_reduces_matched_chroma_by"] = (res["bypass"]["fixed_mask_matched_Y_chroma_median"]
                                                           - res["reconstructed"]["fixed_mask_matched_Y_chroma_median"])
        data[v] = res
    return {"mask_samples": int(pink_mask.sum()), "highlight_samples": int(high.sum()), "variants": data}


TRACE_GAINS = {}


def canon_probe(stage15, rt_dir):
    """Canon: purple by luminance band, reconstruction effect, and the WB-source comparison."""
    cap = stage15/"capture"
    prof = json.loads((cap/f"{CANON}-profile.json").read_text())
    camera = gamut["load_scene"](cap/f"{CANON}-camera-stock.rgbf32")
    without = gamut["load_scene"](cap/f"{CANON}-camera-no-rebuild.rgbf32")
    n = np.array(prof["as_shot_neutral"])
    M = np.array(prof["balanced_to_srgb"])
    bal = without/n
    y = bal @ np.array([.2126, .7152, .0722])
    result = {"as_shot_neutral": prof["as_shot_neutral"], "decoder_wb": prof["decoder_wb"],
              "inferred_kelvin": prof["inferred_kelvin"], "at_or_above_white_cfa_counts": prof["at_or_above_white_cfa_counts"],
              "near_white_cfa_counts": prof["near_white_cfa_counts"], "reconstructed_sites": prof["reconstructed_sites"]}
    bins = ((.005, .02), (.02, .05), (.05, .1), (.1, .2), (.2, .4))
    result["pic_balanced_ratio_by_Y"] = []
    for lo, hi in bins:
        m = (y > lo) & (y < hi)
        a = np.median(bal[m], 0)
        result["pic_balanced_ratio_by_Y"].append({"Y": [lo, hi], "R/G": float(a[0]/a[1]), "B/G": float(a[2]/a[1])})
    rt = {}
    for tag in ("neutral", "k4000"):
        f = rt_dir/f"{tag}.tif"
        if not f.exists():
            continue
        x = np.asarray(Image.open(f)).astype(np.float64)/65535.
        x = np.where(x <= .04045, x/12.92, ((x+.055)/1.055)**2.4)
        x = cv2.resize(x.astype(np.float32), (bal.shape[1], bal.shape[0]), interpolation=cv2.INTER_AREA) @ np.linalg.inv(M).T
        rows = []
        for lo, hi in bins:
            m = (y > lo) & (y < hi)
            a, b = np.median(bal[m], 0), np.median(x[m], 0)
            rows.append({"Y": [lo, hi], "rt_over_pic_R": float((b[0]/b[1])/(a[0]/a[1])),
                         "rt_over_pic_B": float((b[2]/b[1])/(a[2]/a[1]))})
        rt[tag] = rows
    result["rawtherapee_vs_pic"] = rt
    stock_scene = (camera/n) @ M.T
    bypass_scene = bal @ M.T
    g = prof["gain"]
    s = stock_scene[::4, ::4]
    masks = bands(gamut["peak_compress"](gamut["vivid"](s*np.float32(g)), False) @ LUMA)
    per = {}
    for v in ("P1", "P3", "P4", "P6", "P7", "X1", "X4", "B4"):
        gv = CANON_GAINS[VARIANTS[v][0]]
        o, ob = render(s, gv, v), render(bypass_scene[::4, ::4], gv, v)
        per[v] = {"purple_pct": {k: pct(purple(o[b])) for k, b in zip(("shadow", "midtone", "highlight"), masks)},
                  "frame_purple_pct": pct(purple(o)),
                  "highlight_purple_pct_reconstruction_bypassed": pct(purple(ob[masks[2]]))}
    result["variants"] = per
    return result


CANON_GAINS = {}


def synthetic():
    ramp = np.r_[0, np.geomspace(1e-6, 32, 4096)].astype(np.float32)
    gray = np.repeat(ramp[:, None], 3, axis=1)
    levels = np.geomspace(.002, 16, 256).astype(np.float32)
    import colorsys
    hues = range(0, 360, 6)
    directions = np.array([colorsys.hsv_to_rgb(h/360, 1, 1) for h in hues], np.float32)
    directions /= (directions @ LUMA)[:, None]
    satur = np.array([.45, .8, 1., 1.25], np.float32)
    grad = (levels[None, None, :, None]*(1+(directions[:, None, None, :]-1)*satur[None, :, None, None])).reshape(-1, 3)
    res = {}
    for v in VARIANTS:
        r = {}
        for rec in (0., .5, 1.):
            n = render(gray, 1., v, np.float32(rec)) @ LUMA
            col = render(grad, 1., v, np.float32(rec))
            cl = lstar(col @ LUMA).reshape(len(hues), len(satur), len(levels))
            steps = np.diff(cl, axis=-1)
            idx = np.searchsorted(levels, [1., 4.])
            neutral = render(gray, 1., v, np.float32(rec))
            r[str(rec)] = {"neutral_min_step": float(np.diff(n).min()),
                           "neutral_channel_spread_max": float(np.ptp(neutral, axis=-1).max()),
                           "neutral_Y_at_0.01_0.18_1_4": [float(np.interp(x, ramp, n)) for x in (.01, .18, 1, 4)],
                           "colored_descending_steps": int((steps < -1e-4).sum()),
                           "colored_flat_steps_pct": float((np.abs(steps) < 1e-4).mean()*100),
                           "colored_median_lstar_1_to_4": float(np.median(cl[:, :, idx[1]]-cl[:, :, idx[0]])),
                           "colored_upper_rail_pct": pct(col.max(axis=-1) >= 1-1e-6)}
        res[v] = r
    return res, np.concatenate([gray, grad])


def gpu_sources(out):
    prefix = (here/"gamut-stage12.comp").read_text().split("void main()", 1)[0]
    curves = (here/"tone-stage14.glsl").read_text().split("void main()", 1)[0]
    main = (here/"combined-stage16.glsl").read_text()
    for v, (_, curve, gm, blend, *_r) in VARIANTS.items():
        (out/f"{v}.comp").write_text(prefix+f"\n#define TONE_MODE {TONE_MODE[curve]}\n#define GAMUT_MODE {GAMUT_MODE[gm]}\n"
                                     f"#define STOCK_WEIGHT {int(blend == 'stock-weight')}\n"+curves+main)


def write_gpu(out, synth, samples):
    """One input per exposure mode: rgb = unexposed scene, w = gain (synthetic w = 1)."""
    times = {}
    for mode in GAIN_KEY:
        rgba = [np.column_stack([synth, np.ones(len(synth), np.float32)])]
        for scene, gains in samples:
            rgba.append(np.column_stack([scene, np.full(len(scene), gains[mode], np.float32)]))
        data = np.concatenate(rgba).astype("<f4")
        data.tofile(out/f"gpu-input-{mode}.rgba32f")
    for v in VARIANTS:
        data = np.fromfile(out/f"gpu-input-{VARIANTS[v][0]}.rgba32f", dtype="<f4").reshape(-1, 4)
        runs = []
        for _ in range(8):
            start = time.perf_counter()
            cpu = render_per_sample(data, v)
            runs.append((time.perf_counter()-start)*1000)
        gamut["gpu_write"](cpu, out/f"{v}-cpu.rgba32f")
        times[v] = summary(runs[1:])
    return times, len(data)


def render_per_sample(data, v):
    # The per-sample gain multiplies before vivid(), exactly as the shader does.
    return render(data[:, :3]*data[:, 3:4], 1., v)


def verify(root):
    report = {}
    for backend in ("software", "hardware"):
        report[backend] = {}
        for v in VARIANTS:
            a = np.fromfile(root/"out"/f"{v}-cpu.rgba32f", dtype="<f4").reshape(-1, 4)[:, :3]
            f = root/backend/v/"scene2-gl.rgba32f"
            if not f.exists():
                continue
            b = np.fromfile(f, dtype="<f4").reshape(-1, 4)[:, :3]
            assert a.shape == b.shape and np.isfinite(b).all(), (backend, v)
            d = np.abs(a-b).max(axis=-1)
            de = gamut["de00"](gamut["d50_lab"](a), gamut["d50_lab"](b))
            log = (root/"logs"/f"{backend}-{v}.log").read_text()
            t = re.search(r"median=([\d.]+)", log)
            rss = re.search(r"Maximum resident set size \(kbytes\): (\d+)", log)
            ren = re.search(r"GL renderer=(.*?) version", log)
            report[backend][v] = {"linear_max": float(d.max()), "de00_max": float(de.max()), "de00_p99": float(np.percentile(de, 99)),
                                  "median_ms": float(t[1]) if t else None, "peak_rss_mib": int(rss[1])/1024 if rss else None,
                                  "renderer": ren[1] if ren else None}
    (root/"out/parity.json").write_text(json.dumps(report, indent=2))
    for b, r in report.items():
        print(b, {v: (round(x["de00_max"], 6), x["median_ms"]) for v, x in r.items()})


def file_hashes():
    names = ["combined-stage16.py", "combined-stage16.glsl", "tone-stage14.py", "tone-stage14.glsl", "gamut-stage12.py",
             "gamut-stage12.comp", "exposure-stage13.py", "profile-stage15.py", "compare-stage11.py"]
    return {n: hashlib.sha256((here/n).read_bytes()).hexdigest() for n in names}


def frozen_record():
    return {"variants": VARIANTS, "gain_estimators": GAIN_KEY, "tone_constants": {"knee": .62, "sigmoid_a": float(tone["SIGMOID_A"])},
            "soft_ray_start": float(gamut["SOFT_START"]), "white_start": .82, "skin_proxy": "OKLab h 25-80, C .03-.15, L .45-.92",
            "files": file_hashes()}


def training(args):
    out = args.root/"out"
    out.mkdir(parents=True, exist_ok=True)
    old = json.loads((args.stage11/"measurements.json").read_text())
    chart = old[exposure["DAYLIGHT"]]["chart_reference"]
    nominal = {k: np.array(v) for k, v in zip(chart["patch_order"], chart["nominal_lab"])}
    refs = args.root/"refs"
    refs.mkdir(exist_ok=True)
    fixtures, rows, samples, related = {}, [], [], {}
    for path in sorted((args.stage13/"scene").glob("*.rgbf32")):
        name = path.stem
        scene = gamut["load_scene"](path)
        gains = gains_for(name, args.stage13)
        ref = next((p for p in (args.stage11/"refs"/f"{name}-camera.jpg", args.stage13/"refs"/f"{name}-camera.jpg")
                    if p.exists()), refs/f"{name}-camera.jpg")
        if not ref.exists():
            raw = args.stage13/"inputs"/f"{name}.NEF"
            ref.write_bytes(subprocess.run(["exiftool", "-b", "-JpgFromRaw", str(raw)], capture_output=True).stdout)
        ctx = None
        if name in CHARTS:
            stock8 = rgb8(render(scene, gains["stock"], "P1"))
            ctx = tone["chart_context"](name, args.stage13, args.stage11, old, stock8, nominal)
        res, full = evaluate_fixture(name, scene, gains, out, ref, nominal, ctx, rows)
        if name in old:
            expected = np.array(Image.open(args.stage11/"pic"/f"{name}-sampled-stock.png").convert("RGB"))
            err = int(np.abs(full["P1"].astype(np.int16)-expected.astype(np.int16)).max())
            assert err <= 1, (name, err)
            res["stock_matches_stage11_8bit_levels"] = err
        # Reproduce the earlier isolated results exactly (same math, new driver).
        s = scene[::8, ::8]
        checks = {"P3": ("no-s",), "P4": ("sigmoid",), "P7": ("rational-shoulder",)}
        for v, (m,) in checks.items():
            ref14 = tone["tone_rgb"](tone["prepare"](s*np.float32(gains["stock"])), m)
            assert np.abs(render(s, gains["stock"], v)-ref14).max() < 2e-6, (name, v)
        for v, m in (("X4", "luma-soft"), ("X5", "oklab-hard")):
            assert np.abs(render(s, gains["stock"], v)-gamut["transform"](s*np.float32(gains["stock"]), m)).max() < 2e-5, (name, v)
        if name in RELATED:
            related[name] = {v: cv2.resize(full[v], None, fx=.5, fy=.5, interpolation=cv2.INTER_AREA) for v in PRIMARY}
            related[name]["scene2"] = related[name]["P1"]
        samples.append((scene.reshape(-1, 3)[::91].copy(), gains))
        fixtures[name] = res
        print(name, "done", flush=True)
    seq = exposure["sequence_metrics"](related)
    consistency = {}
    for v in PRIMARY:
        sky = [seq[n]["sky_mean_lstar"][v] for n in RELATED]
        g = [fixtures[n]["variants"][v]["gain"] for n in RELATED]
        consistency[v] = {"sky_lstar_spread": float(np.ptp(sky)), "gain_spread_ev": float(np.ptp(np.log2(g))),
                          "midtone_lstar_spread": float(np.ptp([fixtures[n]["variants"][v]["band_lstar"]["midtone"] for n in RELATED]))}
    TRACE_GAINS.update({k: fixtures[MAIN]["gains"][k] for k in ("half", "robust", "unit")})
    trace = nikon_trace(args.stage15, out)
    CANON_GAINS.update(fixtures[CANON]["gains"])
    canon = canon_probe(args.stage15, args.root/"canon-rt")
    synth, synth_rgb = synthetic()
    gpu_sources(out)
    times, count = write_gpu(out, synth_rgb, samples)
    with (out/"chart-patches.csv").open("w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["fixture", "variant", "patch", "r", "g", "b", "L*", "a*", "b*", "de76", "de00"])
        w.writerows(rows)
    (out/"training.json").write_text(json.dumps({"fixtures": fixtures, "sequence_consistency": consistency,
                                                 "nikon_trace": trace, "canon": canon, "synthetic": synth,
                                                 "patch_regressions": patch_regressions(rows),
                                                 "cpu_numpy_ms": times, "gpu_samples": count}, indent=2, allow_nan=False))


def freeze(args):
    out = args.root/"out"
    record = frozen_record()
    record["frozen_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    (out/"frozen-parameters.json").write_text(json.dumps(record, indent=2))
    print("frozen", record["frozen_at"])


def validation(args):
    out = args.root/"validation-out"
    out.mkdir(exist_ok=True)
    frozen = json.loads((args.root/"out/frozen-parameters.json").read_text())
    now = frozen_record()
    assert frozen["files"] == now["files"] and json.loads(json.dumps(VARIANTS)) == frozen["variants"], \
        "candidate code or parameters changed after the freeze"
    vdir = args.root/"validation"
    results, keys = {}, {}
    rng = random.Random(1606)
    for path in sorted((vdir/"scene").glob("*.rgbf32")):
        name = path.stem
        scene = gamut["load_scene"](path)
        tiles = np.loadtxt(vdir/"scene"/f"{name}.summary.csv", delimiter=",", dtype=np.float32)
        gains = gains_for(name, args.stage13, (tiles, scene, (vdir/"logs"/f"{name}.log").read_text()))
        res, full = evaluate_fixture(name, scene, gains, out, vdir/"refs"/f"{name}-camera.jpg", variants=PRIMARY)
        results[name] = res
        order = PRIMARY[:]
        rng.shuffle(order)
        letters = "ABCDEFGHI"
        keys[name] = dict(zip(letters, order))
        sheet(out/f"{name}-blind.jpg", {f"{l}": full[v] for l, v in zip(letters, order)})
        print(name, "validated", flush=True)
    (out/"validation.json").write_text(json.dumps({"frozen_at": frozen["frozen_at"], "fixtures": results}, indent=2, allow_nan=False))
    (args.root/"blind-key.json").write_text(json.dumps(keys, indent=2))


def native(args):
    """Render the native-resolution crops (100%) with each primary variant at the
    fixture's own gains (training or validation results), sheet at 1:1 pixels."""
    gains = {}
    for f in (args.root/"out/training.json", args.root/"validation-out/validation.json"):
        if f.exists():
            gains.update({k: v["gains"] for k, v in json.loads(f.read_text())["fixtures"].items()})
    out = args.root/"native-out"
    out.mkdir(exist_ok=True)
    for path in sorted((args.root/"native").glob("*/*-native.rgbf32")):
        name = path.name.removesuffix("-native.rgbf32")
        scene = gamut["load_scene"](path)
        h, w = scene.shape[:2]
        side = min(h, w, 640)
        y0, x0 = (h-side)//2, (w-side)//2
        scene = scene[y0:y0+side, x0:x0+side]
        panels = {f"{v} · {VARIANTS[v][5]}": rgb8(render(scene, gains[name][VARIANTS[v][0]], v)) for v in PRIMARY}
        sheet(out/f"{path.parent.name}-100pct.jpg", panels, cell=(side+12, side+30))
        print(path.parent.name, "native", side, flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("root", type=Path)
    p.add_argument("--stage11", type=Path)
    p.add_argument("--stage13", type=Path)
    p.add_argument("--stage15", type=Path)
    p.add_argument("--mode", choices=("training", "freeze", "validation", "verify", "native"), required=True)
    args = p.parse_args()
    cv2.setNumThreads(2)
    cv2.setRNGSeed(16)
    {"training": training, "freeze": freeze, "validation": validation, "verify": lambda a: verify(a.root), "native": native}[args.mode](args)


if __name__ == "__main__":
    main()
