# Camera profiles and white balance · Stage 1.5

**Keep Scene2’s production calibration.** The pink highlights in the Stage 1.4 probes are imbalanced before the profile. Green and blue sensor sites are affected by clipping. Reconstruction reduces that imbalance and leaves a residual that Scene2 neutralizes with its white blend. Filmic and sigmoid expose the residual because their lower mapped luminance reaches a much smaller blend weight.

The diagnostics cover all eleven prior RAWs, both Sony ColorCheckers, synthetic color gradients, and controlled Bayer clipping. [Reproduction and definitions](../../scripts/raw-fixtures/RAW-STAGE-15.md)

## Calibration provenance and order

1. All eleven non-DNG fixture matrices match Rawler’s camera database. Five model records supply A and D65 XYZ-to-camera entries. There is no per-matrix measurement provenance in these files. The entries cannot be attributed to the vendor’s own JPEG rendering from this evidence. [Nikon Z 5](../../third-party/rawler/data/cameras/nikon/z5.toml) · [Canon 6D](../../third-party/rawler/data/cameras/canon/6d.toml) · [Fujifilm X-T3](../../third-party/rawler/data/cameras/fuji/x-t3.toml) · [Sony α7 II](../../third-party/rawler/data/cameras/sony/a7m2.toml) · [Sony α7 III](../../third-party/rawler/data/cameras/sony/a7m3.toml)
2. Rawler’s DNG decoder separately reads embedded ColorMatrix1/2 and their illuminants. Scene2 uses XYZ-to-camera entries, leaves its forward-matrix slot empty, and has no HueSatMap or LookTable on this path. DNG provenance was inspected in source. The eleven fixtures do not include DNG. [Rawler DNG loading](../../third-party/rawler/src/decoders/dng.rs) · [Adobe DNG specification](https://helpx.adobe.com/camera-raw/desktop/dng-and-file-formats/digital-negative.html)
3. The camera neutral is green gain divided by each valid recorded channel gain. Green is one. Invalid or missing WB uses the profile’s D65 neutral when available, then unity. Nikon’s as-shot gains were [1.83984, 1.00000, 1.34570]. Reconstruction uses the recorded balance when comparing sensor colors. Subsequent editor WB adjustments do not trigger reconstruction. [WB implementation](../../src/develop/profile.rs) · [Sensor stages](../../src/develop/sensor.rs)
4. The source-white solver inverts the estimated XYZ-to-camera matrix, transforms the neutral, recomputes chromaticity and updates the interpolation. It uses McCamy CCT for linear interpolation in reciprocal temperature and takes the nearest calibration outside the available range. The Nikon white was (0.34544, 0.35549) with A weight 0.235. The Sony daylight chart used A weight 0.252 and the illuminant-A chart reached the A endpoint. The displayed Kelvin estimator differs from the one used for interpolation.
5. The imager divides camera RGB by the channel neutral, then the balanced-to-XYZ matrix uses inverse(M) × diag(neutral) to restore camera coordinates. Bradford adapts the estimated source white to D65, and a scalar normalizes its luminance. XYZ converts to linear Rec.2020 and then to linear sRGB for the look. The adjacent basis changes compose. Exposure applies once after calibration. The independent XYZ calculation matched all eleven balanced-to-sRGB matrices within 1.06e-7. Exposed samples matched earlier production-derived grids within 1.91e-6 linear. [Profile and white adaptation](../../src/develop/profile.rs) · [Exposure ordering](../../src/develop/pixel.rs)
6. Synthetic white reaches working-space [1,1,1] within float rounding. The rounded D65 chromaticity and stored sRGB matrix differ slightly. Unit neutral becomes approximately [0.999841, 1.000023, 1.000240] after sRGB conversion. Its spread of about 0.0004 is much smaller than the real highlight imbalance. No change was made.
7. Up to 8.20% of sampled real pixels contain a negative linear-sRGB channel before the look. Stock gamut compression and its floor remove negatives in these samples. Extreme synthetic camera colors can also produce signed Rec.2020 or sRGB. The calibration preserves signed values through those basis changes.

## Nikon pixel trace

On DSC_6794, 1,563 of 6,773 fixed bright-band samples met the sigmoid pink criterion. Each row in the sample trace maps to a centered 5×5 CFA neighborhood beneath the demosaiced sample. The default crop starts at (12, 8). The comparison group contains the remaining bright-band samples.

| Local sensor measure | Pink sample | Bright control |
| --- | ---: | ---: |
| Green site at or above normalized white | 100.00% | 100.00% |
| Blue site at or above normalized white | 94.88% | 23.93% |
| Red site at or above normalized white | 26.49% | 21.90% |
| Median R / G / B counts at or above white | 0 / 12 / 5 | 0 / 12 / 0 |
| Green changed during reconstruction | 99.74% | 90.94% |

The file reports raw black 1008 and white 15520. The median normalized green neighborhood mean of 1.05947 corresponds to about 16383 counts, the 14-bit maximum. PIC’s reconstruction threshold is 0.98. These CFA results describe neighborhoods because an RGB pixel mixes adjacent sensor sites. The paired demosaics run the same Rawler operations and crop.

| Stage, fixed pink mask | Median RGB |
| --- | --- |
| Camera RGB, reconstruction bypassed | 0.7476 / 1.0595 / 1.0488 |
| Camera RGB, stock reconstruction | 0.7456 / 1.3285 / 1.0851 |
| As-shot WB, reconstruction bypassed | 1.3754 / 1.0595 / 1.4114 |
| As-shot WB, stock reconstruction | 1.3719 / 1.3285 / 1.4602 |
| Camera transform, before exposure | 1.3636 / 1.2697 / 1.5266 |
| Stock exposure gain 1.8941× | 2.5828 / 2.4050 / 2.8914 |
| Chroma boost and gamut compression | 2.5916 / 2.3978 / 2.9365 |
| Stock tone before white blend | 1.0218 / 0.9745 / 1.1640 |
| Final stock linear RGB | 0.9983 / 0.9982 / 0.9983 |
| Filmic diagnostic | 0.7747 / 0.7320 / 0.8769 |
| Sigmoid diagnostic | 0.8587 / 0.8144 / 0.9698 |

The imbalance is measurable in WB-balanced camera RGB before profiling. Stock reconstruction reduces R/G and B/G from 1.297 and 1.332 to 1.014 and 1.089. After the same profile and exposure, median OKLab chroma at matched Y=0.5 is 0.09183 without reconstruction and 0.01959 with it. Stock chroma and gamut take that residual to 0.02186. Exposure scales the signal. Gamut compression has little effect at these particular coordinates. Unequal clipping followed by WB is a known source of false highlight color. [Darktable highlight reconstruction explanation](https://docs.darktable.org/usermanual/5.8/en/module-reference/processing-modules/highlight-reconstruction/)

**The white-blend intervention isolates why the probes look pink.** Median blend weight was 99.97% in stock, 0% in filmic and 2.42% in sigmoid. Restoring only the stock blend fraction to each probe, with its scalar tone held, removes the pink classification from all 1,563 selected samples. Keeping filmic and bypassing reconstruction instead raises matched-luminance median chroma to 0.10196. Forcing either calibration endpoint while retaining the recorded neutral leaves over 98% of these filmic outputs pink.

The clipped sites cannot reveal the exact original spectrum. The controlled Bayer ramp confirms the mechanism with a known neutral. At level 1.18, a true balanced [1.18,1.18,1.18] records as [1.18,1.00,1.18] after WB. Actual reconstruction reaches [1.18,1.156,1.18]. The fully clipped neutral plateaus return a neutral estimate without recovering the original brightness.

This result does not generalize to every pink highlight. The Canon EOS 6D scene has widespread purple while no recorded site reaches normalized white. Some sites cross PIC’s 0.98 threshold. The Nikon saturation diagnosis is unsupported there, and that scene has no controlled color reference.

## Both Sony charts

The two references use nominal D50 values with unverified capture illumination and chart formulation. All variants hold exposure, gamut compression and base tone fixed. Endpoint matrices re-solve adaptation against the same recorded neutral. The nominal gains-only control keeps the stock matrix fixed and tests sensitivity to the diagonal gains. [ColorChecker reference limits](https://babelcolor.com/colorchecker-2.htm)

| Control | Daylight ΔE00 / ΔE76 | Illuminant A ΔE00 / ΔE76 |
| --- | ---: | ---: |
| Stock Scene2 | 14.51 / 20.72 | 6.97 / 10.48 |
| Reconstruction bypass | 14.51 / 20.72 | 6.97 / 10.48 |
| A endpoint only | 14.71 / 21.22 | 6.97 / 10.48 |
| D65 endpoint only | 14.48 / 20.71 | 7.54 / 12.42 |
| Nominal white gains only | 17.78 / 27.63 | 9.27 / 15.31 |

Gains-only substitution raises mean neutral chroma from 1.71 to 12.39 in daylight and from 1.58 to 16.71 in illuminant A. The independent math checks and the controls provide no basis for changing the calibration in this investigation. They do not establish absolute spectral accuracy for every camera or light.

## Unsupported files and verification

Unknown camera modes and unsupported codecs are eligible for embedded-JPEG fallback when one can be obtained. Sensor layouts Scene2 cannot develop return to the existing Legacy1 source-selection route. Missing or singular calibration after successful sensor decode gives a Scene2 transform error. Malformed input and cancellation remain errors on that route. [RAW source handling](../../src/thumbnail/raw_source.rs) · [Scene2 adapter](../../src/thumbnail/viewer.rs)

Seven profile, four reconstruction and four RAW-source classification tests passed. The real HE★ fallback and native DX test and Legacy1 golden hashes also passed. No production rendering, cache or browsing route changed.

## Stage 1.6 candidates retained for review

- No S contrast with Half Scene2 exposure.
- Sigmoid with stock and Half Scene2 exposure.
- Rational shoulder with soft luminance-ray gamut compression.
- Stock and appropriate isolated controls, including robust midtones and unit gain.

Carry forward the Nikon highlight mask, reconstruction-bypass trace and restored-white-blend control. Evaluate residual highlight chroma alongside highlight separation in later combinations. No combined candidate was implemented or tested here.
