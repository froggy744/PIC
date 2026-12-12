#!/usr/bin/env python3
"""Evaluate only exposure placement, using the unchanged diagnostic Scene2 look."""
import argparse
import colorsys
import csv
import json
from pathlib import Path
import re
import runpy
import time

import cv2
import numpy as np
from PIL import Image

here = Path(__file__).parent
gamut = runpy.run_path(str(here / "gamut-stage12.py"))
compare = gamut["comparison"]
LUMA = gamut["LUMA"]
NAMES = ("scene2", "unit", "fixed-minus-half", "fixed-plus-half",
         "robust", "highlight-y", "highlight-rgb", "half-stock")
RELATED = ("DSC_6790", "DSC_6794", "DSC_6795", "DSC_6797")
DAYLIGHT = "Sony_A7II_Chart"
TUNGSTEN = "Sony_A7II_Chart_StdA"
QUANTILES = (5, 25, 50, 75, 85, 95, 98, 99)


def array_lstar(y):
    y = np.maximum(y, 0)
    return np.where(y > (6/29)**3, 116*np.cbrt(y)-16, (29/3)**3*y)


def percentile(data, points=QUANTILES):
    return dict(zip((str(p) for p in points), map(float, np.percentile(data, points))))


def gain_estimates(tiles, pixels):
    y = tiles @ LUMA
    finite = y[np.isfinite(y) & (y > .0001) & (y < 12)]
    if finite.size < 32:
        raise ValueError("the diagnostic expects at least 32 eligible tiles")
    ordered = np.sort(finite)
    median = max(ordered[len(ordered)//2], .002)
    upper = max(ordered[len(ordered)*85//100], .02)
    unconstrained = float(np.sqrt(.23/median*.68/upper))
    p35, p50, p65, p98 = np.percentile(ordered, [35, 50, 65, 98])
    mid = max(float(np.exp(np.mean(np.log(np.maximum([p35,p50,p65],.002))))), .002)
    robust = .18/mid
    peak99 = float(np.percentile(gamut["vivid"](pixels).max(axis=-1),99))
    clip = lambda gain: float(np.clip(gain,.65,2.7))
    stock = clip(unconstrained)
    return {"scene2":stock,"unit":1.0,"fixed-minus-half":2**(-.5),
            "fixed-plus-half":2**.5,"robust":clip(robust),
            "highlight-y":clip(min(robust,.82/max(p98,1e-6))),
            "highlight-rgb":clip(min(robust,.95/max(peak99,1e-6))),
            "half-stock":float(np.sqrt(stock))}, {
            "valid_blocks":int(len(ordered)), "excluded_blocks":int(len(y)-len(ordered)),
            "stock_order_p50":float(median), "stock_order_p85":float(upper),
            "median_term":float(.23/median), "p85_term":float(.68/upper),
            "stock_before_clamp":unconstrained, "tile_luminance":percentile(ordered),
            "core_midpoint":mid,"tile_p98":float(p98),"pixel_peak_after_chroma_p99":peak99,
            "luminance_gain_limit":float(.82/max(p98,1e-6)),
            "peak_gain_limit":float(.95/max(peak99,1e-6))}


def pct(mask):
    return float(mask.mean()*100)


def stock_output(color):
    pre_fit = gamut["tone"](gamut["peak_compress"](color,False))
    peak = pre_fit.max(axis=-1)
    return pre_fit / np.maximum(peak,1)[...,None], peak


def measurements(unexposed, gain, unit_color, unit_intent, display, fixed_highlights, fixed_saturated):
    scene = unexposed*gain
    color = gamut["vivid"](scene)
    pre_mapping = gamut["tone"](color)
    _,peak = stock_output(color)
    light = array_lstar(display@LUMA)
    p05,p95 = np.percentile(light[fixed_highlights],[5,95])
    baseline_valid = (unit_color.min(axis=-1)>=0)&(unit_color.max(axis=-1)<=1)
    display_valid = (unit_intent.min(axis=-1)>=0)&(unit_intent.max(axis=-1)<=1)
    a,b = color[fixed_saturated], display[fixed_saturated]
    sat_intent = pre_mapping[fixed_saturated]
    sat = gamut["delta_metrics"](b,sat_intent) if len(a) else None
    if sat is not None:
        sat["before_negative_pct"] = pct(a.min(axis=-1)<0)
        sat["before_scene_high_pct"] = pct(a.max(axis=-1)>1)
        sat["after_high_pct"] = pct(b.max(axis=-1)>=1-1e-6)
    # Neighbor separation for eligible highlight pairs on the fixed sampling grid.
    h_pairs = fixed_highlights[:,1:] & fixed_highlights[:,:-1]
    contrast = np.abs(light[:,1:]-light[:,:-1])[h_pairs]
    return {
        "gain": gain, "ev":float(np.log2(gain)), "scene_luminance":percentile(scene@LUMA),
        "display_lstar":percentile(light),
        "highlight_band_lstar_p95_minus_p05":float(p95-p05),
        "highlight_neighbor_lstar":gamut["summary"](contrast),
        "display_linear_rails":gamut["rails"](display),
        "encoded_any_255_pct":pct((gamut["encoded"](display)>=254.5/255).any(axis=-1)),
        "scene_negative_pre_gamut_pct":pct(color.min(axis=-1)<0),
        "scene_above_one_pre_gamut_pct":pct(color.max(axis=-1)>1),
        "unit_in_range_to_scene_above_one_pct_of_frame":pct(baseline_valid&(color.max(axis=-1)>1)),
        "unit_in_gamut_to_unmapped_display_above_one_pct_of_frame":
            pct(display_valid&(pre_mapping.max(axis=-1)>1)),
        "upper_fit_required_pct":pct(peak>1+1e-6),
        "saturated_count":int(fixed_saturated.sum()), "saturated":sat}


def rgb8(linear):
    return np.rint(gamut["encoded"](linear)*255).astype(np.uint8)


def warm_masks(root):
    target = compare["load"](root/"refs"/f"{TUNGSTEN}-darktable.png")
    height,width = target.shape[:2]
    xs,ys = [292,317,342,367,391,416], [202,227,253,279]
    boxes = {}
    for row,y in enumerate(ys,1):
        for col,x in enumerate(xs):
            boxes[f"{chr(65+col)}{row}"] = (slice(round((y-5)*height/468),round((y+5)*height/468)),
                                          slice(round((x-5)*width/700),round((x+5)*width/700)))
    return target,boxes


def chart_eval(registered, boxes, masks, nominal, method, patch_rows, name):
    measured = {}
    for patch,crop in boxes.items():
        pixels = registered[crop]
        rgb = pixels[masks[patch]].mean(axis=0)/255
        lab = compare["lab_d50"](rgb[None])[0]
        ref = nominal[patch]
        de76 = float(np.linalg.norm(lab-ref))
        de00 = float(gamut["de00"](lab,ref))
        measured[patch] = (lab,de76,de00)
        patch_rows.append((name,method,patch,*rgb,*lab,de76,de00))
    grays = [measured[k][0] for k in measured if k.endswith("4")]
    neutral = np.array(grays)
    ref_neutral = np.array([nominal[k] for k in measured if k.endswith("4")])
    return {"de76":gamut["summary"]([v[1] for v in measured.values()]),
            "de00":gamut["summary"]([v[2] for v in measured.values()]),
            "neutral_mean_abs_lstar_error":float(np.abs(neutral[:,0]-ref_neutral[:,0]).mean()),
            "neutral_mean_chroma":float(np.linalg.norm(neutral[:,1:],axis=-1).mean()),
            "neutral_mean_a_b":neutral[:,1:].mean(axis=0).tolist(),
            "orange_de00":measured["A2"][2]}


def artificial():
    count = 6144
    rng = np.random.default_rng(13)
    def color(y, hue):
        y = np.asarray(y)
        shape = np.array(colorsys.hsv_to_rgb(hue/360,1,1))
        return (y[:,None]*shape/(shape@LUMA)).astype(np.float32)

    factors = []
    for fraction in (0,.01,.03,.05,.10,.14,.16,.20,.35,.49,.51,.65,.8):
        m = round(count*fraction)
        dark = rng.uniform(.065,.095,count-m).astype(np.float32)
        # Hold the rest of the frame fixed between the neutral and saturated variants.
        bright = rng.uniform(.58,.72,m).astype(np.float32)
        gray = np.repeat(dark[:,None],3,axis=1)
        for label,b in [("neutral-bg",np.repeat(bright[:,None],3,axis=1)),
                        ("yellow-bg",color(bright,60)),
                        ("saturated-red",color(bright,0)),
                        ("saturated-blue",color(bright,240))]:
            frame = np.vstack([gray,b])
            g,details = gain_estimates(frame,frame)
            factors.append({"fraction":fraction,"variant":label,"gains":g,
                            "stock_before_clamp":details["stock_before_clamp"],
                            "tile_p85":details["stock_order_p85"]})
    return factors


def artificial_bracket():
    rng = np.random.default_rng(31)
    base = np.repeat(rng.uniform(.025,.36,6144).astype(np.float32)[:,None],3,axis=1)
    result = []
    for ev in (-1,-.5,0,.5,1):
        frame = base*np.float32(2**ev)
        gains,_ = gain_estimates(frame,frame)
        result.append({"input_ev":ev,"methods":{kind:{"gain":gain,
                       "output_relative_ev":float(ev+np.log2(gain))}
                       for kind,gain in gains.items()}})
    return result


def write_gpu(root, samples):
    # Reuse the Stage 1.2 stock shader, with only one input multiplication.
    kernel = (here/"gamut-stage12.comp").read_text()
    find = "vec3 rgb = scene[i].xyz;"
    assert kernel.count(find) == 1
    (root/"exposure-input-gain.comp").write_text(kernel.replace(find,
                                                  "vec3 rgb = scene[i].xyz * scene[i].w;"))
    rgba = np.concatenate(samples)
    rgba.astype("<f4").tofile(root/"gpu-input.rgba32f")
    cpu = gamut["transform"](rgba[:,:3]*rgba[:,3,None],"scene2")
    gamut["gpu_write"](cpu,root/"scene2-cpu.rgba32f")
    return int(len(rgba))


def verify_readbacks(root):
    expected = np.fromfile(root/"out/scene2-cpu.rgba32f",dtype="<f4").reshape(-1,4)[:,:3]
    rgba = np.fromfile(root/"out/gpu-input.rgba32f",dtype="<f4").reshape(-1,4)
    elapsed = []
    for _ in range(8):
        start = time.perf_counter()
        cpu = gamut["transform"](rgba[:,:3]*rgba[:,3,None],"scene2")
        elapsed.append((time.perf_counter()-start)*1000)
    assert np.array_equal(cpu,expected)
    report = {"cpu_numpy_ms":gamut["summary"](elapsed[1:]),"samples":len(cpu),"gl":{}}
    for backend in ("software","hardware"):
        f = root/backend/"scene2-gl.rgba32f"
        if not f.is_file():
            continue
        gl = np.fromfile(f,dtype="<f4").reshape(-1,4)[:,:3]
        assert gl.shape==cpu.shape and np.isfinite(gl).all(),backend
        difference = np.max(np.abs(gl-cpu),axis=-1)
        de00 = gamut["de00"](gamut["d50_lab"](gl),gamut["d50_lab"](cpu))
        assert difference.max()<1e-5 and de00.max()<.001,backend
        report["gl"][backend] = {"linear_max_channel":gamut["summary"](difference),
                                 "de00":gamut["summary"](de00)}
    (root/"out/exposure-parity.json").write_text(json.dumps(report,indent=2,allow_nan=False))
    print(json.dumps(report,indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage13",type=Path)
    parser.add_argument("stage11",type=Path)
    parser.add_argument("--verify-readbacks",action="store_true")
    args = parser.parse_args()
    if args.verify_readbacks:
        verify_readbacks(args.stage13)
        return
    cv2.setNumThreads(2)
    cv2.setRNGSeed(13)
    root=args.stage13
    output=root/"out"
    output.mkdir(exist_ok=True)
    old=json.loads((args.stage11/"measurements.json").read_text())
    nominal=dict(zip(old[DAYLIGHT]["chart_reference"]["patch_order"],
                     old[DAYLIGHT]["chart_reference"]["nominal_lab"]))
    nominal={k:np.array(v) for k,v in nominal.items()}
    metadata={Path(m["FileName"]).stem:m for m in json.loads((root/"metadata.json").read_text())}
    manifests,patch_rows,samples,related={},[],[],{}
    for file in sorted((root/"scene").glob("*.rgbf32")):
        name=file.stem
        scene=gamut["load_scene"](file)
        sample=scene[::4,::4].copy()
        tiles=np.loadtxt(root/"scene"/f"{name}.summary.csv",delimiter=",",dtype=np.float32)
        pixel_sample=scene.reshape(-1,3)[::17]
        start=time.perf_counter()
        for _ in range(9):
            gains,stats=gain_estimates(tiles,pixel_sample)
        stats["all_estimators_us"]=(time.perf_counter()-start)*1e6/9
        log=(root/"logs"/f"{name}-pic.log").read_text()
        run=re.search(r'gain=([\d.]+) neutral=\[(.*?)\] sensor_ms=([\d.]+)\s+prepare_us=([\d.]+) rebuilt=(\d+) rss_kib=(\d+)',log)
        assert run and abs(float(run[1])-gains["scene2"])<1e-5,(name,gains["scene2"],log)
        stats.update({"production_gain":float(run[1]),"camera_neutral":[float(x) for x in run[2].split(",")],
                      "sensor_ms":float(run[3]),"pixel_prepare_us":float(run[4]),
                      "rebuilt_sensor_sites":int(run[5]),"dump_rss_kib":int(run[6])})
        unit_color=gamut["vivid"](sample)
        unit_intent=gamut["tone"](unit_color)
        y=sample@LUMA
        highlights=y>=np.percentile(y,95)
        peaks=unit_color.max(axis=-1)
        saturated=(peaks>.025)&((peaks-unit_color.min(axis=-1))>.65*peaks)
        stock_image=rgb8(gamut["transform"](scene*gains["scene2"],"scene2"))
        if name in old:
            baseline=np.array(Image.open(args.stage11/"pic"/f"{name}-sampled-stock.png").convert("RGB"))
            error=int(np.abs(stock_image.astype(np.int16)-baseline.astype(np.int16)).max())
            assert error<=1,(name,error)
            stats["stock_max_8bit_levels"]=error
        scenarios,visual={},{}
        chart_setup=None
        if name==DAYLIGHT:
            prior=old[name]
            boxes={p:tuple(slice(*k) for k in prior["regions"][p]) for p in nominal}
            masks=np.load(args.stage11/f"{name}-masks.npz")
            chart_setup=(tuple(prior["size"][::-1]),prior["registration"]["sampled-stock"]["matrix"],boxes,masks)
        if name==TUNGSTEN:
            desk,boxes=warm_masks(root)
            _,valid,reg=compare["align"](stock_image,desk.shape[:2],compare["features"](desk))
            chart_setup=(desk.shape[:2],reg["matrix"],boxes,{p:valid[box] for p,box in boxes.items()})
            stats["chart_registration"]=reg
        if name in RELATED:
            related[name]={}
        for kind,gain in gains.items():
            linear=gamut["transform"](sample*gain,"scene2")
            scenarios[kind]=measurements(sample,gain,unit_color,unit_intent,linear,highlights,saturated)
            full=stock_image if kind=="scene2" else rgb8(gamut["transform"](scene*gain,"scene2"))
            visual[kind]=full
            if chart_setup:
                shape,matrix,boxes,masks=chart_setup
                rgb=gamut["warp"](full,shape,matrix)
                scenarios[kind]["chart"]=chart_eval(rgb,boxes,masks,nominal,kind,patch_rows,name)
            if name in RELATED:
                related[name][kind]=cv2.resize(full,None,fx=.5,fy=.5,interpolation=cv2.INTER_AREA)
            if name=="DSC_6794":
                prior=old[name]
                mask=np.load(args.stage11/f"{name}-masks.npz")
                crop=tuple(slice(*p) for p in prior["regions"]["shirt"])
                registered=gamut["warp"](full,tuple(prior["size"][::-1]),prior["registration"]["sampled-stock"]["matrix"])
                a=registered[crop][mask["shirt"]]/255.
                rgb=a.mean(axis=0)
                scenarios[kind]["shirt"]={"lstar":float(array_lstar(compare["linear"](a)@LUMA).mean()),
                                         "hue":colorsys.rgb_to_hsv(*rgb)[0]*360}
            src=scene.reshape(-1,3)[::223]
            samples.append(np.column_stack([src,np.full(len(src),gain,np.float32)]))
        compare["sheet"](output/f"{name}-exposure.jpg",visual)
        manifests[name]={"metadata":metadata[name],"statistics":stats,"methods":scenarios}
        print(name,"gains",[(k,round(v,3)) for k,v in gains.items()],flush=True)
    if set(related)!=set(RELATED):
        raise ValueError("missing Nikon sequence frames")
    groups=sequence_metrics(related)
    count=write_gpu(output,samples)
    (output/"exposure-data.json").write_text(json.dumps(
        {"fixtures":manifests,"sequence":groups,"artificial":artificial(),"artificial_bracket":artificial_bracket(),"gpu_samples":count},
        indent=2,allow_nan=False))
    with (output/"exposure-chart.csv").open("w",newline="") as stream:
        rows=csv.writer(stream)
        rows.writerow(["fixture","method","patch","r","g","b","L*","a*","b*","de76","de00"])
        rows.writerows(patch_rows)


def sequence_metrics(related):
    master=related["DSC_6794"]["scene2"]
    height,width=master.shape[:2]
    # Register from the top half to emphasize the stationary skyline across the burst.
    ref=compare["features"](master[:height//2])
    records={}
    for name,variants in related.items():
        reg=None if name=="DSC_6794" else compare["align"](variants["scene2"][:height//2],
                                                   master[:height//2].shape[:2],ref)[2]
        crop=np.s_[height*7//100:height*17//100,width*25//100:width*40//100]
        results={}
        for kind,frame in variants.items():
            if reg:
                frame,valid=compare["warp"](frame,(height,width),np.array(reg["matrix"]))
                assert valid[crop].all(),name
            rgb=frame[crop]/255.
            y=compare["linear"](rgb)@LUMA
            results[kind]=float(array_lstar(y).mean())
        records[name]={"sky_mean_lstar":results,"registration":reg,
                       "crop_yx":[[k.start,k.stop] for k in crop]}
    return records


if __name__=="__main__":
    main()
