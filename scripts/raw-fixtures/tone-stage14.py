#!/usr/bin/env python3
"""Isolated Scene2 tone/white-roll experiments. No application code is used or changed."""
import argparse
import colorsys
import csv
import json
from pathlib import Path
import runpy
import time

import cv2
import numpy as np
from PIL import Image

here = Path(__file__).parent
exposure = runpy.run_path(str(here / "exposure-stage13.py"))
gamut, compare = exposure["gamut"], exposure["compare"]
LUMA = gamut["LUMA"]
NAMES = ("scene2", "no-s", "rational-shoulder", "filmic", "sigmoid", "late-roll")
KNEE = np.float32(.62)
FILMIC_SCALE = np.float32(3.9453724810630257)
SIGMOID_A = np.float32((.82/.18)*.18**1.2)


def shoulder(y, knee):
    span = 1-knee
    return np.where(y <= knee, y, knee-span*np.expm1(-np.maximum(y-knee,0)/span))


def recovery_warp(y,knee):
    log_headroom = np.log(1-knee)-np.maximum(y-knee,0)/(1-knee)
    zero_headroom = np.log(np.float32(1-KNEE))
    warped = np.where(log_headroom >= zero_headroom, -np.expm1(log_headroom),
                      KNEE+(1-KNEE)*(zero_headroom-log_headroom))
    return np.where((y <= knee)|(knee == KNEE),y,warped)


def curve(y,recovery,method):
    knee = KNEE*(1-.5*np.clip(recovery,0,1))
    if method == "rational-shoulder":
        delta=np.maximum(y-knee,0)
        span=1-knee
        return np.where(y<=knee,y,knee+span*delta/(span+delta))
    if method in ("filmic","sigmoid"):
        x=recovery_warp(y,knee)
        if method=="filmic":
            x=x*FILMIC_SCALE
            return x*(.15*x+np.float32(.017857142857))/(x*(.15*x+.50)+.06)
        a=x**np.float32(1.2)
        return a/(a+SIGMOID_A)
    s=shoulder(y,knee)
    if method=="no-s":
        return s
    return s+.38*s*(1-s)*(2*s-1)


def prepare(scene):
    return gamut["peak_compress"](gamut["vivid"](scene),False)


def tone_rgb(inside,method,recovery=np.float32(0),diagnostics=False):
    y=inside@LUMA
    t=curve(y,recovery,method)
    gain=np.divide(t,y,out=np.zeros_like(t),where=y>0)
    a=inside*gain[...,None]
    start=np.float32(.90 if method=="late-roll" else .82)
    w=np.clip((t-start)/(1-start),0,1)
    white=w*w*(3-2*w)
    rolled=a+white[...,None]*(t[...,None]-a)
    peak=rolled.max(axis=-1)
    fitted=rolled/np.maximum(peak,1)[...,None]
    if diagnostics:
        return fitted,t,a,rolled,peak,white
    return fitted


def lstar(y):
    return exposure["array_lstar"](y)


def fixed_masks(y):
    a,b,c,d=np.percentile(y,[10,40,60,95])
    return y<=a,(y>=b)&(y<=c),y>=d


def diagnostics(inside,baseline,result,curve_y,ideal,rolled,peak,white):
    y=inside@LUMA
    display=result@LUMA
    render=lstar(display)
    shade,mid,highlight=fixed_masks(y)
    span=lambda z: float(np.percentile(z,95)-np.percentile(z,5))
    stat={"display_lstar":exposure["percentile"](render),
          "fixed_band_median_lstar":{
              "shadow":float(np.median(render[shade])),
              "midtone":float(np.median(render[mid])),
              "highlight":float(np.median(render[highlight]))},
          "highlight_span_lstar":span(render[highlight]),
          "shadow_span_lstar":span(render[shade]),
          "pre_fit_luminance_abs_error":gamut["summary"](np.abs((rolled@LUMA)-curve_y)),
          "final_fit_luminance_loss":gamut["summary"](np.maximum(curve_y-display,0)),
          "upper_fit_pct":exposure["pct"](peak>1+1e-6),
          "roll_engaged_pct":exposure["pct"](white>0),
          "linear_rails":gamut["rails"](result),
          "encoded_any_255_pct":exposure["pct"]((gamut["encoded"](result)>=254.5/255).any(axis=-1)),
          "vs_scene2":gamut["delta_metrics"](result.reshape(-1,3),baseline.reshape(-1,3))}
    if y.ndim==2:
        pairs=highlight[:,1:]&highlight[:,:-1]
        stat["highlight_neighbor_lstar"]=gamut["summary"](np.abs(render[:,1:]-render[:,:-1])[pairs])
    bright=inside.max(axis=-1)
    saturated=(bright>.025)&((bright-inside.min(axis=-1))>.65*bright)
    if saturated.any():
        stat["saturated_count"]=int(saturated.sum())
        stat["saturated_vs_pure_luminance_scale"]=gamut["delta_metrics"](result[saturated],ideal[saturated])
        stat["saturated_vs_scene2"]=gamut["delta_metrics"](result[saturated],baseline[saturated])
    return stat


def chart_context(name,stage13,stage11,old,stock,nominal):
    if name==exposure["DAYLIGHT"]:
        prior=old[name]
        boxes={p:tuple(slice(*s) for s in prior["regions"][p]) for p in nominal}
        masks=np.load(stage11/f"{name}-masks.npz")
        return tuple(prior["size"][::-1]),prior["registration"]["sampled-stock"]["matrix"],boxes,masks
    if name==exposure["TUNGSTEN"]:
        target,boxes=exposure["warm_masks"](stage13)
        _,valid,reg=compare["align"](stock,target.shape[:2],compare["features"](target))
        return target.shape[:2],reg["matrix"],boxes,{k:valid[box] for k,box in boxes.items()}
    return None


def real_fixtures(stage13,stage11,out):
    old=json.loads((stage11/"measurements.json").read_text())
    stock_data=json.loads((stage13/"out/exposure-data.json").read_text())["fixtures"]
    chart=old[exposure["DAYLIGHT"]]["chart_reference"]
    nominal={k:np.array(v) for k,v in zip(chart["patch_order"],chart["nominal_lab"])}
    fixtures,samples,patch_rows={},{},[]
    for path in sorted((stage13/"scene").glob("*.rgbf32")):
        name=path.stem
        gain=stock_data[name]["methods"]["scene2"]["gain"]
        scene=gamut["load_scene"](path)*gain
        samples[name]=scene.reshape(-1,3)[::91].copy()
        inside=prepare(scene)
        sample=inside[::4,::4]
        base=tone_rgb(sample,"scene2")
        stock=exposure["rgb8"](tone_rgb(inside,"scene2"))
        check=None
        if name in old:
            expected=np.array(Image.open(stage11/"pic"/f"{name}-sampled-stock.png").convert("RGB"))
            check=int(np.abs(stock.astype(np.int16)-expected.astype(np.int16)).max())
            assert check<=1,(name,check)
        ctx=chart_context(name,stage13,stage11,old,stock,nominal)
        views,measurements={},{}
        for method in NAMES:
            d=tone_rgb(sample,method,diagnostics=True)
            metrics=diagnostics(sample,base,*d)
            img=stock if method=="scene2" else exposure["rgb8"](tone_rgb(inside,method))
            views[method]=img
            if ctx:
                shape,matrix,boxes,masks=ctx
                registered=gamut["warp"](img,shape,matrix)
                metrics["chart"]=exposure["chart_eval"](registered,boxes,masks,nominal,method,patch_rows,name)
            if name=="DSC_6794":
                prior=old[name]
                crop=tuple(slice(*p) for p in prior["regions"]["shirt"])
                reg=gamut["warp"](img,tuple(prior["size"][::-1]),prior["registration"]["sampled-stock"]["matrix"])
                mask=np.load(stage11/f"{name}-masks.npz")["shirt"]
                a=reg[crop][mask]/255.
                metrics["shirt"]={"lstar":float(lstar(compare["linear"](a)@LUMA).mean()),
                                  "hue":colorsys.rgb_to_hsv(*a.mean(axis=0))[0]*360}
            measurements[method]=metrics
        compare["sheet"](out/f"{name}-tone.jpg",views)
        fixtures[name]={"gain":gain,"stock_max_8bit_levels":check,
                        "metadata":stock_data[name]["metadata"],"methods":measurements}
        print(name,"evaluated",flush=True)
    with (out/"tone-chart-patches.csv").open("w",newline="") as stream:
        rows=csv.writer(stream)
        rows.writerow(["fixture","method","patch","r","g","b","L*","a*","b*","de76","de00"])
        rows.writerows(patch_rows)
    return fixtures,samples


def synthetic(out):
    ramp=np.r_[0,np.geomspace(1e-6,32,4096)].astype(np.float32)
    gray=np.repeat(ramp[:,None],3,axis=1)
    levels=np.geomspace(.002,16,256).astype(np.float32)
    hues=range(0,360,6)
    directions=np.array([colorsys.hsv_to_rgb(h/360,1,1) for h in hues],np.float32)
    directions/= (directions@LUMA)[:,None]
    saturation=np.array([.45,.8,1.,1.25],np.float32)
    rgb=levels[None,None,:,None]*(1+(directions[:,None,None,:]-1)*saturation[None,:,None,None])
    gradients=rgb.reshape(-1,3)
    bracket_values=np.array([.02,.08,.18,.5,.8,1.5,3.],np.float32)
    ev=np.arange(-2.,2.1,.5,dtype=np.float32)
    neutral_bracket=np.repeat((bracket_values[:,None]*2**ev).reshape(-1,1),3,axis=1)
    # Include bracketed near-neutral, skin, red and blue scene colors in GPU sweeps.
    swatches=np.array([[.18,.18,.18],[.35,.17,.10],[.55,.05,.02],[.07,.08,.8]],np.float32)
    color_bracket=(swatches[:,None,:]*(2**ev)[None,:,None]).reshape(-1,3)
    source=np.concatenate([gray,gradients,neutral_bracket,color_bracket])
    with_recovery=np.concatenate([source,source,source])
    rec=np.repeat(np.array([0,.5,1],np.float32),len(source))
    result,panels={},{}
    for method in NAMES:
        regs={}
        for r in (0,.5,1):
            y=np.repeat(ramp[:,None],3,axis=1)
            d=tone_rgb(prepare(y),method,np.float32(r),True)
            display=d[0]@LUMA
            ycurve=curve(ramp.astype(np.float64),r,method)
            assert not (np.diff(ycurve)<-1e-9).any(),(method,r)
            assert np.min(np.diff(display))>=-1e-6,(method,r,np.min(np.diff(display)))
            # For saturated fixed RGB rays, count flat and descending luminance steps.
            col=tone_rgb(prepare(gradients),method,np.float32(r),True)
            colored_lstar=lstar(col[0]@LUMA).reshape(len(hues),len(saturation),len(levels))
            steps=np.diff(colored_lstar,axis=-1)
            idx=np.searchsorted(levels,[1.,2.,4.,8.])
            sections=colored_lstar[:,:,idx]
            regs[str(r)]={
                "black_output":d[0][0].tolist(),
                "max_neutral_channel_spread":float(np.ptp(d[0],axis=-1).max()),
                "neutral_monotone_min_step":float(np.diff(display).min()),
                "colored_negative_steps_over_1e4":int((steps<-1e-4).sum()),
                "colored_flat_steps_under_1e4_pct":float((np.abs(steps)<1e-4).mean()*100),
                "colored_lstar_mean_at_1_2_4_8":sections.mean(axis=(0,1)).tolist(),
                "median_color_lstar_difference_1_to_4":float(np.median(sections[:,:,2]-sections[:,:,0])),
                "neutral_T_at_points":curve(np.array([0,.01,.02,.08,.18,.5,.62,.8,1.,2.,4.,8.]),r,method).tolist(),
                "rail":gamut["rails"](col[0])}
        result[method]={"recoveries":regs,
                        "neutral_brackets_lstar":lstar(tone_rgb(prepare(neutral_bracket),method)@LUMA)
                                             .reshape(len(bracket_values),len(ev)).tolist(),
                        "colored_brackets_lstar":lstar(tone_rgb(prepare(color_bracket),method)@LUMA)
                                             .reshape(len(swatches),len(ev)).tolist()}
        sample_indices=[list(hues).index(h) for h in (0,30,60,120,180,240,300)]
        display=tone_rgb(prepare(gradients),method).reshape(len(hues),4,len(levels),3)
        panels[method]=np.repeat(exposure["rgb8"](display[sample_indices,2,:,:]),22,axis=0)
    compare["sheet"](out/"synthetic-saturated.jpg",panels)
    with (out/"tone-ramps.csv").open("w",newline="") as stream:
        writer=csv.writer(stream)
        writer.writerow(["post_gamut_y","recovery","method","display_linear_y"])
        for method in NAMES:
            for r in (0,.5,1):
                writer.writerows(zip(ramp,np.full(len(ramp),r),[method]*len(ramp),curve(ramp,r,method)))
    return result,with_recovery,rec,{"neutral_ramp":len(ramp),"color_gradient":len(gradients),
                                   "neutral_bracket":len(neutral_bracket),"color_bracket":len(color_bracket)}


def write_gpu(out,source,rec):
    # Reuse the tested Stage 1.2 shader's exact gamut fragment.
    shared=(here/"gamut-stage12.comp").read_text().split("vec3 tone(vec3 rgb)",1)[0]
    suffix=(here/"tone-stage14.glsl").read_text()
    np.column_stack([source,rec]).astype("<f4").tofile(out/"gpu-input.rgba32f")
    results={}
    for i,method in enumerate(NAMES):
        (out/f"{method}.comp").write_text(shared+f"\n#define TONE_MODE {i}\n"+suffix)
        runs=[]
        for _ in range(8):
            start=time.perf_counter()
            linear=tone_rgb(prepare(source),method,rec)
            runs.append((time.perf_counter()-start)*1000)
        gamut["gpu_write"](linear,out/f"{method}-cpu.rgba32f")
        results[method]=gamut["summary"](runs[1:])
    return results


def highlight_color(stage13,out):
    """Measure visible chroma in the same post-gamut high-luminance band."""
    stock=json.loads((stage13/"out/exposure-data.json").read_text())["fixtures"]
    stats={}
    for path in sorted((stage13/"scene").glob("*.rgbf32")):
        gain=stock[path.stem]["methods"]["scene2"]["gain"]
        inside=prepare(gamut["load_scene"](path)[::4,::4].copy()*gain)
        fixed=inside[fixed_masks(inside@LUMA)[2]]
        stats[path.stem]={}
        for method in NAMES:
            display=tone_rgb(fixed,method)
            lab=gamut["oklab"](display)
            chroma=np.linalg.norm(lab[:,1:],axis=-1)
            stats[path.stem][method]={"oklab_chroma":gamut["summary"](chroma),
                                      "purple_quadrant_over_0.02_chroma_pct":exposure["pct"](
                                          (lab[:,1]>0)&(lab[:,2]<0)&(chroma>.02))}
    (out/"tone-highlight-color.json").write_text(json.dumps(stats,indent=2,allow_nan=False))


def smoothness_metrics():
    h=1e-4
    result={}
    for name in NAMES:
        checks={}
        for rec in (0.,.5,1.):
            knee=float(KNEE)*(1-.5*rec)
            x=np.array([knee-h,knee,knee+h])
            left,right=np.diff(curve(x,rec,name))/h
            checks[str(rec)]={"input_knee":knee,"slope_left":float(left),"slope_right":float(right)}
        # This chromatic ray is in gamut below the fit transition and holds RGB ratios.
        ray=np.array([3.,.45,.14])
        ray/=ray@LUMA
        onset=1/ray.max()
        lower,upper=0.,1.
        for _ in range(40):
            midpoint=(upper+lower)/2
            if curve(np.array(midpoint),0.,name) < onset:
                lower=midpoint
            else:
                upper=midpoint
        center=(lower+upper)/2
        values=tone_rgb(np.array([center-h,center,center+h])[:,None]*ray,name)@LUMA
        left,right=np.diff(values)/h
        result[name]={"scalar_knee":checks,"saturated_fit":{
            "input_y_at_fit":center,"output_y_at_fit":onset,
            "slope_left":float(left),"slope_right":float(right)}}
    return result


def virtual_brackets(stage13,out):
    """Apply test EV steps around each fixed stock anchor. No sensor re-capture."""
    stock=json.loads((stage13/"out/exposure-data.json").read_text())["fixtures"]
    with (out/"tone-virtual-raw-brackets.csv").open("w",newline="") as stream:
        rows=csv.writer(stream)
        rows.writerow(["fixture","virtual_ev","method","shadow_lstar","midtone_lstar","highlight_lstar",
                       "highlight_span_lstar","upper_rail_pct"])
        for path in sorted((stage13/"scene").glob("*.rgbf32")):
            gain=stock[path.stem]["methods"]["scene2"]["gain"]
            source=gamut["load_scene"](path)[::4,::4].copy()*gain
            masks=fixed_masks(prepare(source)@LUMA)
            for ev in (-2,-1,0,1,2):
                inside=prepare(source*np.float32(2.**ev))
                for method in NAMES:
                    result=tone_rgb(inside,method)
                    light=lstar(result@LUMA)
                    high=light[masks[2]]
                    p5,p95=np.percentile(high,[5,95])
                    rows.writerow([path.stem,ev,method,
                                   *(float(np.median(light[m])) for m in masks),
                                   float(p95-p5),exposure["pct"](result.max(axis=-1)>=1-1e-6)])


def verify(root):
    summary={}
    for backend in ("software","hardware"):
        report={}
        for method in NAMES:
            a=np.fromfile(root/"out"/f"{method}-cpu.rgba32f",dtype="<f4").reshape(-1,4)[:,:3]
            b=np.fromfile(root/backend/method/"scene2-gl.rgba32f",dtype="<f4").reshape(-1,4)[:,:3]
            assert a.shape==b.shape and np.isfinite(b).all(),(backend,method)
            diff=np.max(np.abs(a-b),axis=-1)
            de00=gamut["de00"](gamut["d50_lab"](a),gamut["d50_lab"](b))
            assert diff.max()<1e-5 and de00.max()<.001,(backend,method,float(diff.max()),float(de00.max()))
            report[method]={"count":len(a),"linear_max_channel":gamut["summary"](diff),
                            "de00":gamut["summary"](de00)}
        summary[backend]=report
    (root/"out/tone-parity.json").write_text(json.dumps(summary,indent=2,allow_nan=False))
    print(json.dumps({b:{k:round(v["de00"]["max"],7) for k,v in a.items()}
                      for b,a in summary.items()},indent=2))


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("root",type=Path)
    p.add_argument("--stage13",type=Path)
    p.add_argument("--stage11",type=Path)
    p.add_argument("--verify",action="store_true")
    p.add_argument("--real-ev-brackets",action="store_true")
    p.add_argument("--smoothness",action="store_true")
    p.add_argument("--highlight-color",action="store_true")
    args=p.parse_args()
    if args.verify:
        verify(args.root)
        return
    if args.smoothness:
        (args.root/"out").mkdir(parents=True,exist_ok=True)
        (args.root/"out/tone-smoothness.json").write_text(json.dumps(smoothness_metrics(),indent=2))
        return
    if args.highlight_color:
        if args.stage13 is None:
            p.error("--stage13 is required for highlight color")
        (args.root/"out").mkdir(parents=True,exist_ok=True)
        highlight_color(args.stage13,args.root/"out")
        return
    if args.real_ev_brackets:
        if args.stage13 is None:
            p.error("--stage13 is required for virtual RAW brackets")
        (args.root/"out").mkdir(parents=True,exist_ok=True)
        virtual_brackets(args.stage13,args.root/"out")
        return
    if not (args.stage13 and args.stage11):
        p.error("both earlier scratch directories are required to generate the experiment")
    cv2.setNumThreads(2)
    cv2.setRNGSeed(14)
    out=args.root/"out"
    out.mkdir(parents=True,exist_ok=True)
    fixtures,samples=real_fixtures(args.stage13,args.stage11,out)
    assert len(fixtures)==11
    synth,colors,recovery,counts=synthetic(out)
    photo=np.concatenate(list(samples.values()))
    times=write_gpu(out,np.concatenate([colors,photo]),
                    np.concatenate([recovery,np.zeros(len(photo),np.float32)]))
    (out/"tone-data.json").write_text(json.dumps(
        {"fixtures":fixtures,"synthetic":synth,"synthetic_counts_per_recovery":counts,
         "matched_cpu_ms":times,"gpu_samples":len(colors)+len(photo)},indent=2,allow_nan=False))


if __name__=="__main__":
    main()
