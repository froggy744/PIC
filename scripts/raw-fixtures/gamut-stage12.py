#!/usr/bin/env python3
"""Experimental Stage 1.2 models. This script cannot change a saved edit."""
import argparse
import colorsys
import csv
import json
from pathlib import Path
import runpy
import struct
import time

import cv2
import numpy as np
from PIL import Image

comparison = runpy.run_path(str(Path(__file__).with_name("compare-stage11.py")))
NAMES = ("scene2", "peak-ray", "luma-hard", "luma-soft", "oklab-hard")
LUMA = np.array([0.2126, 0.7152, 0.0722], np.float32)
LAB_XYZ = np.array([[0.4360747, 0.3850649, 0.1430804],
                    [0.2225045, 0.7168786, 0.0606169],
                    [0.0139322, 0.0971045, 0.7141733]])
RGB_LMS = np.array([[.4122214708,.5363325363,.0514459929],
                   [.2119034982,.6806995451,.1073969566],
                   [.0883024619,.2817188376,.6299787005]], np.float32)
LMS_LAB = np.array([[.2104542553,.7936177850,-.0040720468],
                   [1.9779984951,-2.4285922050,.4505937099],
                   [.0259040371,.7827717662,-.8086757660]], np.float32)
LAB_LMS = np.array([[1,.3963377774,.2158037573],
                   [1,-.1055613458,-.0638541728],
                   [1,-.0894841775,-1.2914855480]], np.float32)
LMS_RGB = np.array([[4.0767416621,-3.3077115913,.2309699292],
                   [-1.2684380046,2.6097574011,-.3413193965],
                   [-.0041960863,-.7034186147,1.7076147010]], np.float32)
SOFT_START = np.float32(.92)
CHART = "Sony_A7II_Chart"


def oklab(rgb):
    return np.cbrt(rgb @ RGB_LMS.T) @ LMS_LAB.T


def from_oklab(lab):
    return ((lab @ LAB_LMS.T) ** 3) @ LMS_RGB.T


def tone(rgb):
    y = rgb @ LUMA
    lit = y > 0
    y = np.where(lit, y, np.float32(0))
    shoulder = np.where(y <= .62, y, .62 + .38 * (-np.expm1(-np.maximum(y - .62, 0)/.38)))
    toned = shoulder + .38 * shoulder * (1 - shoulder) * (2*shoulder - 1)
    t = np.clip((toned - .82)/.18, 0, 1)
    white = t*t*(3 - 2*t)
    gain = np.divide(toned, y, out=np.zeros_like(y), where=lit)
    a = rgb * gain[..., None]
    return np.where(lit[..., None], a + white[..., None]*(toned[..., None] - a), 0)


def vivid(rgb):
    y = (rgb @ LUMA)[..., None]
    return y + np.float32(1.12) * (rgb - y)


def compress_distance(d):
    threshold, span, power = np.float32(.8), np.float32(.8), np.float32(1.2)
    scale = span / (((1-threshold)/span)**(-power)-1)**(1/power)
    x = np.maximum((d-threshold)/scale, 0)
    return np.where(d < threshold, d, threshold + scale*x/(1+x**power)**(1/power))


def peak_compress(rgb, common):
    peak = rgb.max(axis=-1, keepdims=True)
    delta = peak - rgb
    d = np.divide(delta, peak, out=np.zeros_like(rgb), where=peak>0)
    if common:
        far = d.max(axis=-1, keepdims=True)
        gain = np.divide(compress_distance(far), far, out=np.ones_like(far), where=far>0)
        d = d*gain
    else:
        d = compress_distance(d)
    return np.maximum(peak*(1-d), 0)


def luma_ray(rgb, soft):
    y = np.clip((rgb @ LUMA)[..., None], 0, 1)
    delta = rgb - y
    room = np.where(delta >= 0, 1-y, y)
    tiny = np.float32(1e-12)
    distance = (np.abs(delta) / np.maximum(room, tiny)).max(axis=-1, keepdims=True)
    if soft:
        u = np.maximum((distance-SOFT_START)/(1-SOFT_START), 0)
        compressed = SOFT_START + (1-SOFT_START)*u/(1+u)
        gain = np.divide(compressed, distance, out=np.ones_like(distance),
                         where=distance>SOFT_START)
    else:
        gain = 1/np.maximum(distance, 1)
    return y + delta*gain


def perceptual_clip(rgb):
    # Locate the first boundary along the constant-L, constant-hue OKLab ray.
    changed = ((rgb < 0) | (rgb > 1)).any(axis=-1)
    if not changed.any():
        return rgb
    result = rgb.copy()
    lab = oklab(rgb[changed])
    lo, hi = np.zeros(len(lab), np.float32), np.ones(len(lab), np.float32)
    valid_l = (lab[:, 0] > 0) & (lab[:, 0] < 1)
    for _ in range(14):
        mid = (lo+hi)*.5
        scaled = from_oklab(lab * np.stack([np.ones_like(mid), mid, mid], axis=-1))
        fits = (scaled.min(axis=-1) >= 0) & (scaled.max(axis=-1) <= 1)
        lo = np.where(fits, mid, lo)
        hi = np.where(fits, hi, mid)
    out = from_oklab(lab*np.stack([np.ones_like(lo), lo, lo], axis=-1))
    result[changed] = np.where(valid_l[:, None], out, luma_ray(rgb[changed], False))
    return result


def transform(scene, name):
    color = vivid(scene)
    if name in NAMES[:2]:
        x = tone(peak_compress(color, name == "peak-ray"))
        return x / np.maximum(1, x.max(axis=-1, keepdims=True))
    x = tone(color)
    if name in ("luma-hard", "luma-soft"):
        return luma_ray(x, name == "luma-soft")
    if name == "oklab-hard":
        return perceptual_clip(x)
    raise ValueError(name)


def encoded(x):
    x = np.clip(x, 0, 1)
    return np.where(x <= .0031308, 12.92*x, 1.055*x**(1/2.4)-.055)


def d50_lab(linear):
    xyz = linear.astype(np.float64) @ LAB_XYZ.T / [0.96422, 1., .82521]
    f = np.where(xyz > (6/29)**3, np.cbrt(xyz), xyz/(3*(6/29)**2)+4/29)
    x,y,z = np.moveaxis(f,-1,0)
    return np.stack([116*y-16,500*(x-y),200*(y-z)], axis=-1)


def de00(first, second):
    """Vectorized CIEDE2000 with unit parametric weights."""
    l1,a1,b1 = np.moveaxis(first, -1, 0)
    l2,a2,b2 = np.moveaxis(second, -1, 0)
    c1,c2 = np.hypot(a1,b1),np.hypot(a2,b2)
    c = ((c1+c2)/2)**7
    g = .5*(1-np.sqrt(c/(c+25**7)))
    a1,a2 = (1+g)*a1,(1+g)*a2
    c1,c2 = np.hypot(a1,b1),np.hypot(a2,b2)
    h1,h2 = np.degrees(np.arctan2(b1,a1))%360,np.degrees(np.arctan2(b2,a2))%360
    dh = h2-h1
    colored = (c1*c2) != 0
    dh = np.where(colored, (dh+180)%360-180, 0)
    dH = 2*np.sqrt(c1*c2)*np.sin(np.radians(dh/2))
    dl,dc = l2-l1,c2-c1
    l,c = (l1+l2)/2,(c1+c2)/2
    hs = h1+h2
    h = np.where(~colored, hs, np.where(abs(h1-h2)<=180, hs/2,
                                       np.where(hs<360,(hs+360)/2,(hs-360)/2)))
    t = (1-.17*np.cos(np.radians(h-30))+.24*np.cos(np.radians(2*h))+
         .32*np.cos(np.radians(3*h+6))-.20*np.cos(np.radians(4*h-63)))
    sl = 1+.015*(l-50)**2/np.sqrt(20+(l-50)**2)
    sc,sh = 1+.045*c,1+.015*c*t
    rt = -2*np.sqrt(c**7/(c**7+25**7))*np.sin(np.radians(60*np.exp(-((h-275)/25)**2)))
    return np.sqrt(np.maximum(0,(dl/sl)**2+(dc/sc)**2+(dH/sh)**2+rt*(dc/sc)*(dH/sh)))


def summary(values):
    values = np.asarray(values)
    if not values.size:
        return dict.fromkeys(("mean","median","p95","max"))
    return dict(zip(("mean","median","p95","max"),
                    map(float,(values.mean(),np.median(values),np.percentile(values,95),values.max()))))


def delta_metrics(actual, reference):
    ref_lab,out_lab = d50_lab(reference),d50_lab(actual)
    ref_ok,out_ok = oklab(reference.astype(np.float32)),oklab(actual.astype(np.float32))
    c_ref,c_out = np.linalg.norm(ref_ok[...,1:],axis=-1),np.linalg.norm(out_ok[...,1:],axis=-1)
    hue_valid = (c_ref>.02)&(c_out>.02)
    a = np.degrees(np.arctan2(out_ok[...,2],out_ok[...,1])-np.arctan2(ref_ok[...,2],ref_ok[...,1]))
    return {"de76":summary(np.linalg.norm(out_lab-ref_lab,axis=-1)),
            "de00":summary(de00(out_lab,ref_lab)),
            "hue_degrees":summary(np.abs((a[hue_valid]+180)%360-180)),
            "hue_samples":int(np.count_nonzero(hue_valid)),
            "chroma_abs":summary(np.abs(c_out-c_ref)),
            "chroma_mean_signed":float(np.mean(c_out-c_ref)),
            "luminance_abs":summary(np.abs((actual-reference) @ LUMA))}


def rails(rgb):
    low = rgb <= 1e-6
    high = rgb >= 1-1e-6
    return {"low_channels_pct": (100*low.reshape(-1,3).mean(axis=0)).tolist(),
            "high_channels_pct": (100*high.reshape(-1,3).mean(axis=0)).tolist(),
            "any_low_pct": float(100*np.mean(low.any(axis=-1))),
            "any_high_pct": float(100*np.mean(high.any(axis=-1))),
            "out_of_gamut_pct": float(100*np.mean(((rgb < -1e-6)|(rgb > 1+1e-6)).any(axis=-1)))}


def load_scene(f):
    with f.open("rb") as stream:
        width,height = struct.unpack("<II",stream.read(8))
        return np.fromfile(stream,dtype="<f4").reshape(height,width,3)


def warp(rgb, shape, matrix):
    return cv2.warpAffine(rgb,np.array(matrix),(shape[1],shape[0]),flags=cv2.INTER_LINEAR)


def real_scenes(args):
    old = json.loads((args.stage11/"measurements.json").read_text())
    results,patch_rows = {},[]
    gpu_input, gpu_outputs, gpu_counts = [], {kind: [] for kind in NAMES}, {}
    for file in sorted(args.scene.glob("*.rgbf32")):
        scene = load_scene(file)
        name = file.stem
        test_pixels = scene.reshape(-1,3)[::121]
        gpu_counts[name] = len(test_pixels)
        gpu_input.append(test_pixels)
        prior = old[name]
        geometry = tuple(prior["size"][::-1])
        matrix = prior["registration"]["sampled-stock"]["matrix"]
        masks = np.load(args.stage11/f"{name}-masks.npz")
        mask = masks["overlap"][::5,::5]
        scene2 = transform(scene,"scene2")
        images = {}
        results[name] = {}
        original = np.array(Image.open(args.stage11/"pic"/f"{name}-sampled-stock.png").convert("RGB"))
        model = np.rint(encoded(scene2)*255).astype(np.uint8)
        stock_error = np.abs(model.astype(np.int16)-original.astype(np.int16))
        results[name]["stock_model_check"] = {"max_8bit_levels": int(stock_error.max()),
                                               "mean_8bit_levels": float(stock_error.mean())}
        assert stock_error.max() <= 1, (name, stock_error.max())
        stock_samples = warp(scene2,geometry,matrix)[::5,::5][mask]
        display_intent = tone(vivid(scene))
        intent_samples = warp(display_intent,geometry,matrix)[::5,::5][mask]
        for kind in NAMES:
            start = time.perf_counter()
            raw = scene2 if kind == "scene2" else transform(scene,kind)
            elapsed = (time.perf_counter()-start)*1000
            gpu_outputs[kind].append(raw.reshape(-1,3)[::121])
            enc = np.rint(encoded(raw)*255).astype(np.uint8)
            out = warp(enc,geometry,matrix)
            linear = warp(raw,geometry,matrix)
            samples = linear[::5,::5][mask]
            values = {"rails":rails(raw),"vs_scene2":delta_metrics(samples,stock_samples),
                      "vs_unmapped_display_intent":delta_metrics(samples,intent_samples),
                      "numpy_full_grid_ms":elapsed if kind != "scene2" else None}
            if name == "DSC_6794":
                crop = tuple(slice(*p) for p in prior["regions"]["shirt"])
                strip = out[crop][masks["shirt"]]/255.
                mean = strip.mean(axis=0)
                values["shirt"] = {"hue_deg": colorsys.rgb_to_hsv(*mean)[0]*360,
                                    "mean_srgb_255": (mean*255).tolist()}
            if name == CHART:
                chart = prior["chart_reference"]
                measures = []
                for patch, ref in zip(chart["patch_order"],chart["nominal_lab"]):
                    crop = tuple(slice(*p) for p in prior["regions"][patch])
                    pixels = out[crop][masks[patch]]/255.
                    rgb = pixels.mean(axis=0)
                    lab = comparison["lab_d50"](rgb[None])[0]
                    de76 = float(np.linalg.norm(lab-ref))
                    error = float(de00(lab,np.array(ref)))
                    ch = np.linalg.norm(lab[1:])-np.linalg.norm(ref[1:])
                    hue = float((np.degrees(np.arctan2(lab[2],lab[1])-np.arctan2(ref[2],ref[1]))+180)%360-180)
                    measures.append((de76,error))
                    patch_rows.append([kind,patch,*rgb,*lab,de76,error,hue,ch,
                                       float(np.mean(((pixels==0)|(pixels==1)).any(axis=-1))*100)])
                values["chart"] = {"de76":summary(np.array(measures)[:,0]),"de00":summary(np.array(measures)[:,1])}
            results[name][kind] = values
            images[kind] = out
        print(f"{name} analyzed",flush=True)
        comparison["sheet"](args.output/f"{name}-gamut.jpg",images)
        if name == "DSC_6794":
            crop = tuple(slice(*p) for p in prior["regions"]["shirt"])
            comparison["sheet"](args.output/f"{name}-shirt.jpg",images,crop)
        if name == CHART:
            for kind,v in prior["chart_reference"]["renderings"].items():
                if kind not in ("pic","darktable","rawtherapee","camera"):
                    continue
                measured=np.array(v["patch_lab"])
                nominal=np.array(prior["chart_reference"]["nominal_lab"])
                results[name][kind+"_reference"] = {
                    "de76":summary(np.linalg.norm(measured-nominal,axis=-1)),
                    "de00":summary(de00(measured,nominal))}
    with (args.output/"chart-patches.csv").open("w",newline="") as stream:
        rows=csv.writer(stream)
        rows.writerow(["mapping","patch","r","g","b","L*","a*","b*","de76","de00",
                       "signed_lab_hue_delta_deg","lab_chroma_delta","encoded_rail_pct"])
        rows.writerows(patch_rows)
    with (args.output/"gpu-input.rgba32f").open("ab") as stream:
        gpu_write(np.concatenate(gpu_input), stream)
    for kind, frames in gpu_outputs.items():
        with (args.output/f"{kind}-cpu.rgba32f").open("ab") as stream:
            gpu_write(np.concatenate(frames), stream)
    (args.output/"gpu-fixture-counts.json").write_text(json.dumps(gpu_counts,indent=2))
    return results


def gpu_write(data, output):
    np.column_stack([data,np.ones(len(data),np.float32)]).astype("<f4").tofile(output)


def synthetic(output):
    names = {"red":0,"orange":30,"yellow":60,"green":120,"cyan":180,"blue":240,"magenta":300}
    lumas = np.array([.002,.01,.05,.125,.25,.5,.75,.90,.98,1.25,2,4],np.float32)
    distances = np.unique(np.r_[np.linspace(0,2.8,101),.91999,.92,.92001,.99999,1.,1.00001]).astype(np.float32)
    all_hues = np.unique(np.r_[np.arange(0,360,2),list(names.values())])
    directions = np.array([colorsys.hsv_to_rgb(h/360,1,1) for h in all_hues],np.float32)
    directions -= (directions@LUMA)[:,None]
    y=lumas[:,None,None,None]
    dir=directions[None,:,None,:]
    room=np.where(dir>=0,1-y,y)
    rgb=y+dir*distances[None,None,:,None]/np.max(
        np.abs(dir)/np.maximum(np.abs(room),.005),axis=-1,keepdims=True)
    shape=rgb.shape
    scene=rgb.reshape(-1,3).astype(np.float32)
    highlight=np.broadcast_to(y[...,0]>.9,shape[:-1]).flatten()
    intent=tone(vivid(scene))
    in_gamut=((intent>=0)&(intent<=1)).all(axis=-1)
    neutral=np.broadcast_to(distances==0,shape[:-1]).flatten()
    groups={"all":np.ones(len(scene),bool),"in_gamut":in_gamut,"out_of_gamut":~in_gamut,
            "highlights":highlight,"neutral":neutral}
    for label,degree in names.items():
        groups[label]=np.broadcast_to((all_hues==degree)[None,:,None],shape[:-1]).flatten()
    values={}
    colors={}
    gpu_write(scene, output/"gpu-input.rgba32f")
    for kind in NAMES:
        elapsed=[]
        for _ in range(8):
            start=time.perf_counter()
            out=transform(scene,kind)
            elapsed.append((time.perf_counter()-start)*1000)
        values[kind]={"compute_ms":summary(elapsed[1:]),"groups":{}}
        for label,mask in groups.items():
            values[kind]["groups"][label]={**delta_metrics(out[mask],intent[mask]),**rails(out[mask]),
                                           "count":int(mask.sum())}
        gpu_write(out, output/f"{kind}-cpu.rgba32f")
        grid=out.reshape(shape)
        levels=[3,5,7,8,10]
        selected=np.concatenate([grid[i,[np.where(all_hues==degree)[0][0] for degree in names.values()]] for i in levels])
        colors[kind]=np.repeat(np.rint(encoded(selected)*255).astype(np.uint8),8,axis=0)
    comparison["sheet"](output/"synthetic-gamut.jpg",colors)
    # Probe the mapping directly so the knee is measured in display-linear space.
    y=np.float32(.35)
    direction=np.array([.6,.15,-.1],np.float32)
    direction-=direction@LUMA
    radius=np.max(np.abs(direction)/np.where(direction>=0,1-y,y))
    p=direction/radius
    for kind in ("luma-hard","luma-soft"):
        points={}
        for boundary in (.92,1.):
            d=np.array([boundary-.0001,boundary,boundary+.0001],np.float32)
            mapped=(luma_ray(y+d[:,None]*p,kind=="luma-soft")-y)@p/(p@p)
            points[str(boundary)]={"left":float((mapped[1]-mapped[0])/.0001),
                                   "right":float((mapped[2]-mapped[1])/.0001)}
        values[kind]["local_derivatives"]=points
    return values


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("output",type=Path)
    p.add_argument("--stage11",type=Path)
    p.add_argument("--scene",type=Path)
    p.add_argument("--de00-pairs",type=Path)
    args=p.parse_args()
    cv2.setNumThreads(2)
    args.output.mkdir(parents=True,exist_ok=True)
    if args.de00_pairs:
        pairs=np.loadtxt(args.de00_pairs)
        error=float(np.abs(de00(pairs[:,:3],pairs[:,3:6])-pairs[:,6]).max())
        assert error < .00011,error
        print(f"ΔE00 validation: {len(pairs)} published pairs, max difference {error:.6f}")
    report={"synthetic":synthetic(args.output)}
    if args.scene:
        report["fixtures"]=real_scenes(args)
        assert len(report["fixtures"])==7
    (args.output/"gamut-data.json").write_text(json.dumps(report,indent=2,allow_nan=False))


if __name__=="__main__":
    main()
