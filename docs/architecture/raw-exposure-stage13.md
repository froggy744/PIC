# Exposure placement · Stage 1.3 evidence

Recorded during the gamut investigation for later review. Stage 1.2 leaves the Scene2 exposure anchor and base tone settings fixed. [Stage 1.1 baseline](raw-color-tone-stage11.md)

The baseline computes one scene gain from the as-shot frame summary. It puts the median and 85th percentile near fixed targets and clamps the gain to 0.65–2.70×. Both the Sony chart and Canon EOS 6D reach 2.70×. The Nikon shirt gets 1.89×. [Implementation](../../src/develop/pixel.rs)

| Fixed Stage 1.1 measurement | Default anchor | Unit gain | Interpretation |
| --- | ---: | ---: | --- |
| Sony α7 II nominal chart mean ΔE76 | 20.72 | 11.09 | Exposure and tone contribute to the aggregate chart result |
| Sony α7 II neutral mean absolute ΔL* | 14.33 | 7.76 | Neutral lightness is the main observed change |
| Sony α7 II orange-patch ΔE76 | 14.18 | 18.17 | A lower average can hide a color-patch regression |
| Canon frame pixels with any channel at 255 | 25.33% | 6.01% | The combined anchor and current look place more pixels on an encoded rail |
| Nikon shirt mean L* | 34.32 | 23.68 | Removing automatic gain would further darken the reported sample |

Bypassing the base tone separately, with the original anchor held, raises Canon's p95 L* from 72.33 to 100 and its encoded rail rate from 25.33% to 28.67%. An encoded rail does not identify sensor clipping. Stage 1.3 should separate gain placement, sensor saturation, gamut fitting and tone using RAW-stage measurements and the same masks.

Proposed investigation after gamut review:

1. Record as-shot linear gray and highlight headroom before anchor, after anchor, and after the fixed look.
2. Compare exposure placement on the Sony chart, Canon highlights, and the three Nikon scenes. Add calibrated neutral or exposure series under known illumination.
3. Test placement independently of gamut mapping and the tone curve, then compare interactions once an isolated improvement is understood.

## Stage 1.3 results

This investigation used eleven RAWs. The original seven were retained. Three related Nikon frames add a short backlit sequence, and a second Sony α7 II ColorChecker under illuminant A adds a bright surround and different lighting. The experimental stock gain matches the production matrix within 0.00001× on all eleven inputs. The seven original sample grids reproduce the Stage 1.1 Rust output within one encoded level. No production processing changed. [Reproduction, fixture hashes and metrics](../../scripts/raw-fixtures/RAW-STAGE-13.md)

### Why Scene2 chooses its gain

The 96-column camera-RGB tile grid is transformed with the as-shot white balance and camera profile. Scene2 excludes non-finite tile luminance and values outside (0.0001 < Y < 12). It sorts the remaining values and uses its integer ranks for p50 and p85. It floors them to 0.002 and 0.020, computes (g=sqrt{(0.23/p50)(0.68/p85)}), then clamps to 0.65–2.70×. Each percentile contributes half the correction in EV. The estimator never sees subject identity, a camera ISO term or individual clipped channels. An individual red, green or blue component matters only through tile luminance.

| Fixture | ISO | p50 Y | p85 Y | Unclamped gain | Applied gain |
| --- | ---: | ---: | ---: | ---: | ---: |
| Canon EOS 6D | 400 | 0.070 | 0.166 | 3.67× | 2.70× |
| Nikon Z 5, DSC_1255 | 1100 | 0.213 | 0.304 | 1.56× | 1.56× |
| Nikon Z 5, DSC_1284 | 12800 | 0.227 | 0.385 | 1.34× | 1.34× |
| Nikon Z 5, DSC_6790 | 100 | 0.070 | 0.636 | 1.88× | 1.88× |
| Nikon Z 5, DSC_6794 | 100 | 0.066 | 0.657 | 1.89× | 1.89× |
| Nikon Z 5, DSC_6795 | 100 | 0.051 | 0.595 | 2.28× | 2.28× |
| Nikon Z 5, DSC_6797 | 100 | 0.042 | 0.619 | 2.46× | 2.46× |
| Fujifilm X-T3 | 160 | 0.110 | 0.442 | 1.79× | 1.79× |
| Sony α7 II, daylight chart | 100 | 0.016 | 0.062 | 12.70× | 2.70× |
| Sony α7 II, illuminant A chart | 100 | 0.543 | 0.577 | 0.71× | 0.71× |
| Sony α7 III | 400 | 0.125 | 0.237 | 2.30× | 2.30× |

Two scenes hit the high clamp. The daylight chart’s darker surround dominates p50 and p85 and Scene2 over-brightens the nominal patches. The bright surround on the illuminant-A chart gives the opposite error. The same camera at ISO 100 gets +1.43 EV and −0.50 EV in these two captures. The scene, illumination, framing and capture exposure differ. These figures demonstrate scene dependence and do not isolate an ISO, camera or illuminant effect. Likewise, the three Nikon ISO settings represent different scenes. A causal ISO comparison needs the same scene, exposure series and measured illumination.

### Chart accuracy and exposure trade-offs

The chart scores use the same nominal D50 reference and fixed patches. The capture lighting and exact chart formulation are unverified. Neutral error is mean absolute L* error. Neutral chroma and mean a*/b*, plus all 384 per-patch rows, are in the result files.

| Method | Daylight mean ΔE00 / ΔE76 | Illuminant A mean ΔE00 / ΔE76 | Daylight / illuminant A neutral L* error |
| --- | ---: | ---: | ---: |
| Scene2 | 14.51 / 20.72 | 6.97 / 10.48 | 14.33 / 8.17 |
| Unit gain | 7.18 / 11.09 | 3.68 / 5.81 | 7.76 / 1.34 |
| Fixed −0.5 EV | 13.77 / 19.54 | 6.94 / 10.45 | 16.08 / 8.14 |
| Fixed +0.5 EV | 3.29 / 5.67 | 9.52 / 13.61 | 1.69 / 8.14 |
| Robust midtones | 14.51 / 20.72 | 8.56 / 12.53 | 14.33 / 10.22 |
| Highlight luminance | 12.69 / 18.15 | 8.56 / 12.53 | 12.30 / 10.22 |
| Highlight channel | 6.78 / 9.41 | 8.56 / 12.53 | 5.88 / 10.22 |
| Half Scene2 correction | 5.27 / 7.61 | 3.97 / 6.61 | 4.05 / 3.92 |

The best fixed offset depends on the scene. Half Scene2 reduces both chart errors. Daylight neutral chroma rises from 1.71 to 2.32, and illuminant-A neutral chroma rises from 1.58 to 1.68, despite improved lightness. The measured Nikon shirt gets darker, from L* 34.32 to 28.62. Unit gain darkens it to 23.68. Neither alternative resolves the earlier photographic complaint about the Nikon starting too dark. The target cannot be chosen using chart averages alone.

### Gamut, highlights and subjects

A finite positive gain preserves the sign of each linear channel. Across all variants the negative-channel fraction was unchanged within numerical precision. Its upper effects depend on the look. The first columns below measure otherwise valid **unit-gain unconstrained display colors** whose channels exceed one after raising exposure and evaluating the same tone. The rail columns count final display pixels with one or more linear channels at or near one. Both percentages use the same unwarped sample grid.

| Fixture | Newly above one, Scene2 | Newly above one, half Scene2 | Final upper rail, Scene2 / unit / half Scene2 |
| --- | ---: | ---: | ---: |
| Canon EOS 6D | 18.78% | 5.23% | 25.29 / 5.76 / 11.01% |
| Nikon orange-shirt frame | 1.85% | 1.12% | 1.88 / 0.34 / 1.22% |
| Fujifilm X-T3 | 2.19% | 0.01% | 2.47 / 0.00 / 0.02% |
| Sony α7 III | 3.56% | 1.40% | 3.91 / 2.00 / 3.17% |
| Sony daylight chart | 0.96% | 0.15% | 1.31 / 0.00 / 0.48% |

- On Canon, the maximum-channel limit lowers rails to 0.97% but drops frame median L* from 46.6 to 20.6. The luminance limit leaves 17.34% at the upper rail. In the fixed saturated Canon sample, stock gain raises the pre-gamut fraction with a channel above one from 6.70% to 30.59%. The final upper-rail fraction rises from 5.97% to 26.09%. A luminance-only limiter cannot guarantee room for an individual saturated channel.
- On the Nikon shirt frame, the robust variant drives the gain to 2.70× and puts more highlights into the near-white roll. Its upper rail count falls to 1.11%, but fixed-highlight P95–P05 L* separation falls from 0.27 to 0.03. A lower count can hide flatter highlight detail. Unit gain raises the separation to 3.58. Highlight-luminance limiting raises it to 10.20 while dropping the fabric to L* 18.55.
- Changing exposure alone leaves the shirt hue near 1.97° across the usable renders. No exposure estimator addresses Stage 1.2’s underlying hue error. Saturated-pixel luminance, chroma, hue and rail changes are available in the per-fixture records.
- In a controlled bright-background sweep, increasing the bright share from 14% to 16% moves p85 from 0.095 to 0.587 and drops Scene2 gain from 2.70× to 1.79×. The robust estimate changes only from 2.19× to 2.17× there, but still drops as the bright share moves through its central percentiles. Recoloring the same bright tiles at equal luminance yields the same Scene2 gain. At 3% coverage the channel limiter chooses 1.41× for neutral and 0.65× for extreme blue. This synthetic stress test shows why occupancy and luminance matter directly, while saturation can affect a limiter that inspects channels.

### Consistency across related photographs

All four Nikon sequence frames are ISO 100, 1/500 s and f/8. They were captured within six seconds with moving subjects. The same registered sky patch is used. Background registration used 53–233 inliers and median error of 0.50–0.88 pixels. Remaining cloud or framing variation is part of this real-scene comparison. The separate synthetic bracket applies known linear exposure factors to a fixed scene without sensor clipping.

| Method | Gain spread in real sequence | Registered sky L* spread | Residual EV span across synthetic ±1 EV bracket |
| --- | ---: | ---: | ---: |
| Scene2 | 0.39 EV | 1.82 | 0.25 EV |
| Unit gain | 0.00 EV | 6.44 | 2.00 EV |
| Fixed −0.5 EV | 0.00 EV | 6.56 | 2.00 EV |
| Fixed +0.5 EV | 0.00 EV | 4.53 | 2.00 EV |
| Robust midtones | 0.05 EV | 0.95 | 0.46 EV |
| Highlight luminance | 0.28 EV | 3.40 | 0.46 EV |
| Highlight channel | 0.00 EV | 6.47 | 0.46 EV |
| Half Scene2 correction | 0.19 EV | 4.25 | 1.13 EV |

The robust method’s low sky spread comes with sky L* 98.4–99.4 and a flat highlight band on the main frame. Scene2 provides useful exposure normalization in these tests. Damping the gain reduces frame-to-frame intervention but also weakens that normalization. Fixed gain preserves differences in capture exposure, which distinguishes the controls from deflickering behavior. [Darktable percentile-based deflicker and its intended use](https://docs.darktable.org/usermanual/5.6/en/module-reference/processing-modules/exposure/)

### CPU and GPU verification

- Actual Rust preparation of the Scene2 per-frame pixel parameters took 128–131 µs across the eleven fixtures. The six-thread sensor pass took 536–884 ms. The offline all-estimator calculation took 5.74–7.54 ms per scene in NumPy. This includes the extra sparse channel scan and is not a production implementation of the estimator.
- CPU and GL both processed 852,840 matched samples covering all eleven fixtures and eight gains. Median CPU NumPy time was 145.73 ms. Median shader dispatch and completion was 2.598 ms on llvmpipe and 0.159 ms on an AMD Radeon RX 9070 XT using radeonsi. Max CPU/GPU ΔE00 was 0.0000462 and 0.0000453, respectively. The CPU derives the gains, and the pixel shader checks applying the gain before the unchanged look.
- The shader buffers total 26.03 MiB. Peak host RSS was about 140 MiB for software GL, 82 MiB for Radeon and 854 MiB for complete offline analysis. The timings exclude upload, readback, GTK, interactive latency and VRAM accounting.
- The Legacy1 golden hashes match, the stock look unit tests pass, and a Stage 1.2 dump on the rotated Nikon fixture was reproduced byte for byte. The unapproved gamut experiments remain reproducible and isolated.

### Recommendation for review

Keep Scene2. Carry **half Scene2 correction** forward as a conservative benchmark, with unit gain and the original anchor as controls. It reduced both chart errors and some output rail counts without the darkening of a hard channel cap. The Nikon fabric and sequence show that it still trades away useful starting brightness and normalization. None of the measured alternatives warrants a new default.

If the investigation continues after review, use manual exposure brackets at multiple ISO settings and a matched backlit series from a second manufacturer. Include predetermined subject and highlight crops and a visual review before choosing a gain. Keep the tone curve, gamut mapping, profile and white balance fixed until any gain change is understood.
