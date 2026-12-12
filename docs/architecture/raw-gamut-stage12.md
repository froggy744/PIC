# RAW gamut compression · Stage 1.2

Stage 1.2 tested four alternatives against the existing Scene2 look. **Keep the current renderer.** The soft luminance-ray curve is the strongest candidate for further gamut work. It gives a continuous transition and keeps display luminance fixed. The measured integration after tone made significant chart patches worse, and its perceptual blue hue still moved on synthetic extremes. None of these prototypes is approved for use as a default.

Measured on `feature/raw-color-tone-baseline` after approved baseline commit `0dcfb85f`. The Stage 1.1 corpus, crop registration and masks are reused. The capture experiment differs from the baseline harness only in saving exposed linear sRGB before the look. The reference stock model reproduced the existing Rust images within one 8-bit level at every sample across all seven inputs. A separate [Stage 1.3 evidence note](raw-exposure-stage13.md) records exposure and highlight findings. [Reproduction and metric definitions](../../scripts/raw-fixtures/RAW-STAGE-12.md)

## Cause and alternatives

Scene2 gets each channel’s normalized distance from the brightest channel. For an orange input ordered R > G > B, red is unchanged. Green and blue have positive distances (d_G < d_B), and the linear RGB hue within the red sector is (60°(1-d_G/d_B)). The Scene2 compression function is the identity below its threshold and progressively compresses larger distances. Where it acts, (f(d)/d) is non-increasing, so (f(d_G)/f(d_B)) can increase and the hue moves toward red. Flooring a lower channel can compound the shift. Subsequent sRGB encoding and highlight roll also change measured saturation and display hue. [Existing look](../../src/develop/look.rs) · [ACES reference method and intended AP1 use](https://docs.acescentral.com/rgc/specification/)

| Prototype | What stays fixed | Main trade-off |
| --- | --- | --- |
| Peak ray | One compression gain scales all distances around the brightest channel before the stock tone | The common gain reduces linear channel-ratio distortion until flooring. Luminance can still change and push tone and the upper fit into different regions. |
| Hard luminance ray | Display-linear Y and channel direction around neutral Y, evaluated after tone | Preserves in-gamut input, then puts an out-of-gamut color on a rail. The derivative drops from one to zero at the boundary. |
| Soft luminance ray | The same display-linear Y and channel direction, with one knee beginning at 92% of the allowable radius | Moves some near-boundary in-gamut colors. It is continuous with continuous slope, avoids hard rails, and does not ensure constant perceptual hue. |
| Hard OKLab ray | OKLab lightness and hue, with chroma reduced by bracketed search when out of gamut | Retains in-gamut samples and perceptual hue in the sweep. Physical Y can move. The hard transition and near-blue color difference remain material. |

The soft ray computes the largest normalized distance (d) to either channel rail around neutral Y. For (d leq t), (f(d)=d). For (d>t), (f(d)=t+(1-t)u/(1+u)), with (u=(d-t)/(1-t)) and (t=0.92). It rescales all three channel offsets by (f(d)/d). As the offsets have zero weighted sum, Y stays fixed. The curve matches derivatives at (t) and approaches the outer boundary without hitting it for finite distance. Finite differences measured slopes of 1.001 and 0.998 around 0.92, and 0.250 and 0.249 around 1.0. A smooth curve approaching a finite outer radius needs room before the original boundary to avoid a hard transition.

## Seven RAWs and the chart

Chart scores use the 24 published nominal D50 Lab patches from Stage 1.1. Lower means closer to the nominal target. They are approximate because the lighting and exact chart formulation are unverified. Photographic comparisons are separate. The Canon camera JPEG is deliberately monochrome according to EXIF, while PIC and Darktable show a strong magenta cast and RawTherapee’s default differs substantially. None of those three photographic looks establishes color truth for the Canon.

| Method | Chart ΔE00 mean / median / p95 / max | Chart ΔE76 mean / median / p95 / max | Chart orange ΔE00 | Nikon shirt hue |
| --- | --- | --- | ---: | ---: |
| Current Scene2 | 14.51 / 15.18 / 20.35 / 26.01 | 20.72 / 19.27 / 25.15 / 73.69 | 9.11 | 1.97° |
| Peak ray | 14.99 / 15.29 / 21.73 / 27.30 | 21.57 / 19.41 / 33.58 / 76.22 | 7.63 | 3.92° |
| Hard luminance ray | 16.60 / 17.17 / 25.62 / 27.46 | 25.04 / 22.04 / 61.03 / 76.52 | 24.04 | 5.33° |
| Soft luminance ray | 16.59 / 17.17 / 25.63 / 27.48 | 24.98 / 22.01 / 61.04 / 76.56 | 24.05 | 5.32° |
| Hard OKLab ray | 16.70 / 17.17 / 25.21 / 27.40 | 25.22 / 21.94 / 60.15 / 76.41 | 24.04 | 5.33° |

The peak ray improves orange A2 but worsens blue A3 by 4.95 ΔE00 and orange-yellow F2 by 3.93. The soft luminance ray worsens A2 by 14.94 and F2 by 15.90 even as the Nikon shirt moves toward its camera JPEG hue. A better hue angle on that shirt is insufficient evidence for a general renderer improvement.

The following distances measure change **from Scene2** in the photographic frames. They are not errors against a calibrated target. All variants share the registered sample grid.

| Fixture | Peak ray ΔE00 p95 | Hard luminance p95 | Soft luminance p95 | Hard OKLab p95 |
| --- | ---: | ---: | ---: | ---: |
| Canon EOS 6D | 3.57 | 22.43 | 22.43 | 27.30 |
| Nikon Z 5 ISO 1100 | 0.00 | 0.00 | 0.00 | 0.00 |
| Nikon Z 5 highlight stress | 1.19 | 2.06 | 2.06 | 2.47 |
| Nikon Z 5 orange shirt | 1.05 | 5.08 | 5.07 | 5.08 |
| Fujifilm X-T3 | 3.24 | 3.47 | 3.33 | 4.60 |
| Sony α7 II chart | 0.00 | 0.00 | 0.00 | 0.00 |
| Sony α7 III | 0.00 | 0.40 | 0.44 | 0.41 |

The full-image Sony chart p95 hides small but important target areas. All per-patch scores are in the experiment CSV. High rails on the Canon drop from 25.18% to 0.09% with the soft ray before quantization. Its large distance from Scene2 still needs inspection. A smaller rail count does not demonstrate accurate color or recovered sensor detail.

## Synthetic stress test

The sweep covers 231,120 inputs. The out-of-gamut subset has 115,678 samples. The reference is the numerical, unconstrained display signal after tone. For extreme signed RGB that comparison is a stress diagnostic and can produce very large ΔE76 values outside measurable sRGB.

| Method | Out-of-gamut hue drift p95 (OKLab) | Out-of-gamut ΔE00 mean / median / p95 / max | Out-of-gamut mean signed OKLab chroma change | Max linear Y error | Out-of-gamut low / high rail |
| --- | ---: | --- | ---: | ---: | ---: |
| Scene2 | 53.68° | 11.12 / 7.35 / 36.95 / 51.19 | −0.1753 | 0.27564 | 20.34 / 37.32% |
| Peak ray | 31.90° | 10.83 / 7.14 / 35.61 / 47.72 | −0.1812 | 0.29285 | 19.84 / 36.27% |
| Hard luminance ray | 30.34° | 10.92 / 8.28 / 34.79 / 46.00 | −0.1912 | <0.000001 | 68.26 / 31.74% |
| Soft luminance ray | 30.43° | 11.05 / 8.34 / 34.86 / 46.05 | −0.1922 | <0.000001 | 0.00 / 0.00% |
| Hard OKLab ray | <0.001° | 11.18 / 8.52 / 34.14 / 41.29 | −0.1936 | 0.17008 | 28.66 / 2.89% |

All five preserve the neutral ramp. The soft ray’s in-gamut ΔE00 was 0.0068 mean, zero median and p95, and 1.61 max. The hard luminance and hard OKLab variants preserve those colors to floating-point precision. The soft ray takes highlight high-rail hits from 11.08% to zero on the synthetic highlight set, with p95 ΔE00 3.34 versus 2.41 for stock. For the named bands, soft-ray p95 perceptual hue drift was 54.37° red, 26.62° orange, 14.04° green, 60.21° blue and 2.45° magenta. Those bands include extreme signed inputs. The OKLab method keeps the angle, but its blue p95 ΔE00 rises from 15.89 to 22.71. Hue alone is insufficient.

## Mathematical agreement, time and memory

CIEDE2000 was validated on all 34 Sharma/Wu/Dalal pairs with a worst absolute difference of 0.000049 from the rounded published results. A standalone float compute shader readback used 356,129 inputs, including the synthetic sweeps and a sample of all seven RAWs. [Published ΔE00 validation data](https://www.hajim.rochester.edu/ece/sites/gsharma/ciede2000/)

| Mapping | NumPy CPU median ms on synthetic set | llvmpipe median ms on combined set | Radeon RX 9070 XT median ms on combined set | llvmpipe max ΔE00 vs CPU | Radeon max ΔE00 vs CPU |
| --- | ---: | ---: | ---: | ---: | ---: |
| Scene2 | 34.98 | 1.048 | 0.081 | 0.000056 | 0.000040 |
| Peak ray | 35.61 | 1.029 | 0.075 | 0.000049 | 0.000065 |
| Hard luminance ray | 25.66 | 0.536 | 0.075 | 0.000040 | 0.000046 |
| Soft luminance ray | 23.82 | 0.603 | 0.077 | 0.000039 | 0.000045 |
| Hard OKLab ray | 180.09 | 1.051 | 0.082 | 0.009255 | 0.011213 |

The two shader buffers total 10.87 MiB. Peak host RSS was 117 MiB for llvmpipe and 74 MiB for Radeon. The end-to-end data analysis peaked at 1,529 MiB; it retains comparison arrays and visualizations. These are prototype and offline analysis metrics. The hardware run used radeonsi on the render node and validates shader math there. It does not measure the GTK renderer, texture uploads, slider-to-paint latency or VRAM residency. The CPU and GPU workloads also differ in sample count, so the timing table compares mappings within each column.

## Recommendation for review

Keep Legacy1 and Scene2 output pinned. Carry the soft ray forward as the benchmark for smoothness, neutral preservation and avoiding rails. Investigate how to retain its advantages while controlling perceived hue in blue and the lightness changes introduced by moving gamut mapping after tone. Compare competing placements of the gamut step at fixed exposure, and reject any variant that repeats the chart regressions. Evaluate the exposure anchor separately in Stage 1.3 before judging a new combined rendering. No new look has been integrated.
