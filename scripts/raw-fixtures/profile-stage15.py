#!/usr/bin/env python3
"""Trace stock Scene2 calibration and the Stage 1.4 pink-highlight probe."""
import argparse
import csv
import json
from pathlib import Path
import runpy

import cv2
import numpy as np

tone = runpy.run_path(str(Path(__file__).with_name("tone-stage14.py")))
gamut, exposure = tone["gamut"], tone["exposure"]
compare = exposure["compare"]
LUMA = gamut["LUMA"]
MAIN = "DSC_6794"
BRADFORD = np.array([[.8951,.2664,-.1614],[-.7502,1.7135,.0367],[.0389,-.0685,1.0296]])
SRGB_TO_XYZ = np.array([[.4124564,.3575761,.1804375],[.2126729,.7151522,.0721750],
                        [.0193339,.1191920,.9503041]])
REC2020_TO_XYZ = np.array([[.6369580,.1446169,.1688810],[.2627002,.6779981,.0593017],
                          [0.,.0280727,1.0609851]])


def xyz(xy):
    x,y=xy
    return np.array([x/y,1.,(1-x-y)/y])


def mccamy(xy):
    x,y=xy
    n=(x-.3320)/(.1858-y)
    return float(np.clip(449*n**3+3525*n**2+6823.3*n+5520.33,2000,12500))


def independently_check(profile):
    # An XYZ transform is equivalent to the Rec.2020 path because both
    # linear basis conversions are adjacent before the look.
    whitexy=profile["inferred_white_xy"]
    cct=mccamy(whitexy)
    a_weight=np.clip((1/cct-1/6504)/(1/2856-1/6504),0,1)
    matrices=profile["xyz_to_camera"]
    assert set(matrices)=={"A","D65"}
    m=(a_weight*np.array(matrices["A"])+(1-a_weight)*np.array(matrices["D65"])).reshape(3,3)
    n=np.array(profile["as_shot_neutral"])
    cam_to_xyz=np.linalg.inv(m)
    white=cam_to_xyz@n
    white_xy=white[:2]/white.sum()
    scale=(BRADFORD@xyz([.3127,.3290]))/(BRADFORD@xyz(whitexy))
    adapt=np.linalg.solve(BRADFORD,np.diag(scale)@BRADFORD)
    balanced=adapt@cam_to_xyz@np.diag(n)/white[1]
    working=np.linalg.solve(REC2020_TO_XYZ,balanced)
    direct=np.linalg.solve(SRGB_TO_XYZ,balanced)
    stock=np.array(profile["balanced_to_srgb"])
    working_difference=abs(working-np.array(profile["balanced_to_rec2020"])).max()
    direct_difference=abs(direct-stock).max()
    white_residual=abs(white_xy-whitexy).max()
    assert max(working_difference,direct_difference,white_residual)<1e-5
    return {"interpolation_kelvin_mccamy":cct,"illuminant_A_mired_weight":float(a_weight),
            "white_xy_residual":float(white_residual),"rec2020_max_matrix_error":float(working_difference),
            "linear_srgb_max_matrix_error":float(direct_difference),
            "xyz_to_camera_condition":float(np.linalg.cond(m))}


def array(profile,key):
    return np.array(profile[key],np.float32)


def pink(rgb,threshold=.02):
    lab=gamut["oklab"](rgb)
    return (lab[...,1]>0)&(lab[...,2]<0)&(np.linalg.norm(lab[...,1:],axis=-1)>threshold)


def at_luminance(rgb, target=.5):
    y=rgb@LUMA
    return rgb*np.divide(target,y,out=np.zeros_like(y),where=y>1e-7)[...,None]


def rgb_stats(rgb, measured=True):
    if len(rgb)==0:
        return {"count":0}
    result={"count":len(rgb),"median_rgb":np.median(rgb,axis=0).tolist(),
            "negative_channel_pct":float(100*np.mean((rgb<0).any(axis=-1))),
            "above_one_pct":float(100*np.mean((rgb>1).any(axis=-1)))}
    if measured:
        lab=gamut["oklab"](rgb)
        result["oklab_chroma"]=gamut["summary"](np.linalg.norm(lab[...,1:],axis=-1))
        result["pink_pct"]=float(100*np.mean(pink(rgb)))
    else:
        q=rgb/np.maximum(rgb[...,1:2],1e-7)
        result["median_r_over_g_b_over_g"]=np.median(q[...,::2],axis=0).tolist()
    return result


def roll_with_stock_weight(inside,method):
    # Keep the diagnostic tone and only substitute the stock blend fraction.
    _,v,pure,_,_,_=tone["tone_rgb"](inside,method,diagnostics=True)
    weight=tone["tone_rgb"](inside,"scene2",diagnostics=True)[5]
    b=pure+weight[...,None]*(v[...,None]-pure)
    return b/np.maximum(1,b.max(axis=-1,keepdims=True))


def controls(camera,without,profile):
    stock_m=array(profile,"balanced_to_srgb")
    neutral=array(profile,"as_shot_neutral")
    gain=np.float32(profile["gain"])
    balanced=camera/neutral
    unrecovered=without/neutral
    linear=balanced@stock_m.T
    bypass=unrecovered@stock_m.T
    a,d65=array(profile,"balanced_to_srgb_endpoint_A_D65")
    return balanced,unrecovered,{"stock":linear*gain,"reconstruction-bypass":bypass*gain,
                                  "A-only":(balanced@a.T)*gain,"D65-only":(balanced@d65.T)*gain,
                                  "D65-gains-only":((camera/array(profile,"neutral_for_D65"))@stock_m.T)*gain,
                                  "A-gains-only":((camera/array(profile,"neutral_for_illuminant_A"))@stock_m.T)*gain}


def selected_trace(camera,without,balanced,bypass_balanced,variants,mask):
    linear=variants["stock"]
    bypass=variants["reconstruction-bypass"]
    inside=tone["prepare"](linear)
    inside_bypass=tone["prepare"](bypass)
    stock,t,scaled,rolled,peak,white=tone["tone_rgb"](inside,"scene2",diagnostics=True)
    filmic,tf,film_scaled,film_rolled,film_peak,film_white=tone["tone_rgb"](inside,"filmic",diagnostics=True)
    sigmoid,ts,sig_scaled,sig_rolled,sig_peak,sig_white=tone["tone_rgb"](inside,"sigmoid",diagnostics=True)
    arrays={"camera_unreconstructed":without,"camera_reconstructed":camera,
            "wb_balanced_unreconstructed":bypass_balanced,"wb_balanced_reconstructed":balanced,
            "matrix_exposed_unreconstructed":bypass,"matrix_exposed_reconstructed":linear,
            "vivid":gamut["vivid"](linear),"gamut_reconstructed":inside,
            "gamut_unreconstructed":inside_bypass,
            "stock_scaled_no_white_blend":scaled,"stock_after_white_before_fit":rolled,
            "stock_output":stock,"filmic_before_white":film_scaled,"filmic_output":filmic,
            "sigmoid_before_white":sig_scaled,"sigmoid_output":sigmoid,
            "filmic_with_stock_white_weight":roll_with_stock_weight(inside,"filmic"),
            "sigmoid_with_stock_white_weight":roll_with_stock_weight(inside,"sigmoid"),
            "filmic_bypass_reconstruction":tone["tone_rgb"](inside_bypass,"filmic"),
            "sigmoid_bypass_reconstruction":tone["tone_rgb"](inside_bypass,"sigmoid")}
    for kind in ("A-only","D65-only","D65-gains-only","A-gains-only"):
        arrays["filmic_"+kind]=tone["tone_rgb"](tone["prepare"](variants[kind]),"filmic")
    summary={}
    for key,value in arrays.items():
        selected=value[mask]
        camera_space=key.startswith(("camera_","wb_"))
        report=rgb_stats(selected,not camera_space)
        if not camera_space and len(selected):
            report["chroma_at_matched_Y"]=rgb_stats(at_luminance(selected))
        summary[key]=report
    weights={key:float(np.median(a[mask])) if mask.any() else None
             for key,a in {"stock_white_fraction":white,"filmic_white_fraction":film_white,
                           "sigmoid_white_fraction":sig_white,"stock_target_Y":t,
                           "filmic_target_Y":tf,"sigmoid_target_Y":ts}.items()}
    return summary,weights,arrays


def chart_run(name,stage13,stage11,old,variants,nominal,rows):
    modes={("nominal-gains-only" if name==exposure["DAYLIGHT"] else "A-gains-only"):
           variants["D65-gains-only" if name==exposure["DAYLIGHT"] else "A-gains-only"]}
    tags={key:variants[key] for key in ("stock","reconstruction-bypass","A-only","D65-only")}
    tags.update(modes)
    images={k:exposure["rgb8"](tone["tone_rgb"](tone["prepare"](a),"scene2")) for k,a in tags.items()}
    chart=tone["chart_context"](name,stage13,stage11,old,images["stock"],nominal)
    shape,matrix,boxes,masks=chart
    result={}
    for mode,rgb in images.items():
        warp=gamut["warp"](rgb,shape,matrix)
        result[mode]=exposure["chart_eval"](warp,boxes,masks,nominal,mode,rows,name)
    return result,images


def sensor_mask_summary(table, mask):
    data=table[mask.reshape(-1)]
    result={"samples":len(data)}
    for field in ("near_white","at_white","changed"):
        values=np.stack([data[f"{field}_{k}"] for k in "rgb"],axis=1)
        result[field+"_neighborhood_pct"]=(100*np.mean(values>0,axis=0)).tolist()
        result[field+"_median_counts"]=np.median(values,axis=0).tolist()
        result[field+"_any_pct"]=float(100*np.mean((values>0).any(axis=1)))
    for stage in ("pre_mean","post_mean"):
        result[stage]=[float(np.median(data[f"{stage}_{k}"])) for k in "rgb"]
    return result


def trace_csv(out, table, mask, a, profile):
    y,x=np.where(mask)
    index=np.linspace(0,len(x)-1,min(len(x),40),dtype=int)
    gain=float(profile["gain"])
    fields=["camera_unreconstructed","camera_reconstructed","wb_balanced_unreconstructed",
            "wb_balanced_reconstructed","matrix_exposed_reconstructed","gamut_reconstructed",
            "stock_scaled_no_white_blend","stock_output","filmic_output","sigmoid_output"]
    with (out/"DSC_6794-traced-pixels.csv").open("w",newline="") as f:
        writer=csv.writer(f)
        writer.writerow([*table.dtype.names,"exposure_gain",
                         *[f"matrix_unexposed_{c}" for c in "rgb"],
                         *[f"{name}_{c}" for name in fields for c in "rgb"]])
        ncols=mask.shape[1]
        for row in index:
            i,j=int(y[row]),int(x[row])
            meta=table[i*ncols+j]
            unexposed=a["matrix_exposed_reconstructed"][i,j]/gain
            writer.writerow([*meta.tolist(),gain,*unexposed,
                             *[float(c) for k in fields for c in a[k][i,j]]])


def photo_sheet(root,linear,unreconstructed):
    inside=tone["prepare"](linear)
    stock=exposure["rgb8"](tone["tone_rgb"](inside,"scene2"))
    filmic=exposure["rgb8"](tone["tone_rgb"](inside,"filmic"))
    sigmoid=exposure["rgb8"](tone["tone_rgb"](inside,"sigmoid"))
    weight=exposure["rgb8"](roll_with_stock_weight(inside,"filmic"))
    bypass=exposure["rgb8"](tone["tone_rgb"](tone["prepare"](unreconstructed),"filmic"))
    a={"Scene2 control":stock,"Filmic diagnostic":filmic,"Sigmoid diagnostic":sigmoid,
       "Filmic + original white blend":weight,"Filmic, reconstruction bypassed":bypass}
    compare["sheet"](root/"DSC_6794-trace.jpg",a)
    h,w=stock.shape[:2]
    crop=np.s_[h*8//100:h*51//100,w//20:w*63//100]
    compare["sheet"](root/"DSC_6794-highlight-crop.jpg",a,crop)


def synthetic(profile):
    y=np.geomspace(.001,4,128).astype(np.float32)
    gray=np.repeat(y[:,None],3,axis=1)
    directions=np.array([[1.,.1,.1],[1.,.4,.025],[.1,1.,.1],
                         [.015,.05,1.],[1.,.05,1.]],np.float32)
    balanced=np.concatenate([gray,*[y[:,None]*p for p in directions]])
    result={}
    for label,key in (("Scene2","balanced_to_srgb"),("Rec.2020","balanced_to_rec2020")):
        rgb=balanced@array(profile,key).T
        result[label]={"neutral_max_spread":float(np.ptp(rgb[:128],axis=-1).max()),
                       "negatives_pct":float(100*np.mean((rgb<0).any(axis=-1))),
                       "sweep_sample_count":len(rgb)}
        if label=="Scene2":
            after=tone["prepare"](rgb)
            result[label]["after_gamut_negatives_pct"]=float(100*np.mean((after<0).any(axis=-1)))
    return result


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root",type=Path)
    parser.add_argument("stage13",type=Path)
    parser.add_argument("stage11",type=Path)
    args=parser.parse_args()
    cv2.setNumThreads(2)
    cv2.setRNGSeed(15)
    out=args.root/"out"
    out.mkdir(exist_ok=True)
    old=json.loads((args.stage11/"measurements.json").read_text())
    old_prof=json.loads((args.stage13/"out/exposure-data.json").read_text())["fixtures"]
    chart=old[exposure["DAYLIGHT"]]["chart_reference"]
    nominal={k:np.array(v) for k,v in zip(chart["patch_order"],chart["nominal_lab"])}
    results,rows={},[]
    for path in sorted((args.root/"capture").glob("*-profile.json")):
        profile=json.loads(path.read_text())
        name=path.name.removesuffix("-profile.json")
        camera=gamut["load_scene"](path.with_name(f"{name}-camera-stock.rgbf32"))
        without=gamut["load_scene"](path.with_name(f"{name}-camera-no-rebuild.rgbf32"))
        balanced,bypass,variants=controls(camera[::4,::4],without[::4,::4],profile)
        saved=gamut["load_scene"](args.stage13/"scene"/f"{name}.rgbf32")[::4,::4]
        difference=float(abs(variants["stock"]-saved*profile["gain"]).max())
        assert difference<2e-5,(name,difference)
        assert abs(profile["gain"]-old_prof[name]["statistics"]["production_gain"])<2e-5
        inside=tone["prepare"](variants["stock"])
        y=inside@LUMA
        high=y>=np.percentile(y,95)
        m=high&pink(tone["tone_rgb"](inside,"sigmoid"))
        stockpink=high&pink(tone["tone_rgb"](inside,"scene2"))
        analysis={"camera":profile,"independent_matrix":independently_check(profile),
                  "capture_verification_max_linear":difference,"synthetic_gradients":synthetic(profile),
                  "scene_linear":rgb_stats(variants["stock"].reshape(-1,3)),
                  "after_gamut":rgb_stats(inside.reshape(-1,3)),
                  "high_samples":int(high.sum()),"stock_pink_high_pct":float(100*stockpink.sum()/high.sum()),
                  "sigmoid_pink_high_pct":float(100*m.sum()/high.sum())}
        if m.any():
            traces,weights,a=selected_trace(camera[::4,::4],without[::4,::4],balanced,bypass,variants,m)
            analysis["pink_mask"]={"samples":int(m.sum()),"trace":traces,"weights":weights}
        if name==MAIN:
            assert m.any()
            table=np.genfromtxt(path.with_name(f"{name}-cfa.csv"),delimiter=",",names=True)
            assert len(table)==m.size
            assert np.array_equal(table["grid_y"].astype(int),np.indices(m.shape)[0].ravel()*4)
            assert np.array_equal(table["grid_x"].astype(int),np.indices(m.shape)[1].ravel()*4)
            analysis["pink_mask"]["local_cfa"]=sensor_mask_summary(table,m)
            analysis["neutral_high_controls_local_cfa"]=sensor_mask_summary(table,high&~m)
            analysis["pink_mask"]["unexposed_matrix_rgb"]=rgb_stats(a["matrix_exposed_reconstructed"][m]/profile["gain"])
            trace_csv(out,table,m,a,profile)
            _,_,full=controls(camera,without,profile)
            photo_sheet(out,full["stock"],full["reconstruction-bypass"])
            del full
            np.savez_compressed(out/f"{name}-masks.npz",highlights=high,sigmoid_pink=m)
        if name in (exposure["DAYLIGHT"],exposure["TUNGSTEN"]):
            _,_,full=controls(camera,without,profile)
            result,images=chart_run(name,args.stage13,args.stage11,old,full,nominal,rows)
            analysis["nominal_chart"]=result
            compare["sheet"](out/f"{name}-calibration-controls.jpg",images)
            del full,images
        results[name]=analysis
        print(name,"profile check",analysis["independent_matrix"]["linear_srgb_max_matrix_error"],
              "pink",round(analysis["sigmoid_pink_high_pct"],2),flush=True)
    assert len(results)==11
    (out/"profile-data.json").write_text(json.dumps(results,indent=2,allow_nan=False))
    with (out/"profile-chart-patches.csv").open("w",newline="") as f:
        writer=csv.writer(f)
        writer.writerow(["fixture","method","patch","r","g","b","L*","a*","b*","de76","de00"])
        writer.writerows(rows)


if __name__=="__main__":
    main()
