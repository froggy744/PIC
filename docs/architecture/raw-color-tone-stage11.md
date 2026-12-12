# RAW color and tone · Stage 1.1 baseline

Measured on 2026-12-12 from `187a5d66` on `feature/raw-color-tone-baseline`. This stage adds an opt-in diagnostic and fixture, with no changes to production rendering. The baseline is ready for review before Stage 1.2. [Reproduction, masks and measurement definitions](../../scripts/raw-fixtures/RAW-STAGE-11.md)

## What the baseline covers

Three real Nikon Z 5 scenes cover the reported orange shirt, an ISO 1100 exposure and a highlight-heavy scene. Canon EOS 6D, Fujifilm X-T3 and Sony α7 III scene fixtures broaden the camera coverage. The Sony α7 II ColorChecker adds 24 published nominal target values. The downloaded CC0 RAW and its SHA-256 are in the fixture manifest. The private images and derived visuals are kept outside Git.

Photographic references use Darktable 5.6.1 with the fresh scene-referred sigmoid workflow, RawTherapee 5.13 with Auto-Matched Curve – ISO Low, and the embedded JPEG. The reference renders are interpretations of the scene. ColorChecker distances instead compare with published nominal X-Rite values. The actual chart’s date and capture illumination are unverified, so those distances are an exploratory accuracy check. They do not establish absolute color accuracy for the Nikon or rank the converters as a whole. [Fixture manifest](../../scripts/raw-fixtures/fixtures.json) · [X-Rite reference and formulation caveats](https://babelcolor.com/colorchecker-2.htm)

The four renders share a registered 1,800-pixel long-edge sRGB grid, common overlap and fixed masks. Registration succeeded on all seven files. The worst median feature residual across the experiment was 1.32 pixels. On the shirt it was 0.48 pixels, with at least 1,943 inliers per registration. A single stock-defined fabric mask contains 3,514 pixels. The chart uses the same interior patch masks per rendering.

## Photographic comparison

| DSC_6794 orange shirt | Hue of mean sRGB | Mean L* |
| --- | ---: | ---: |
| PIC Scene2 export | 1.97° | 34.33 |
| Darktable | 7.64° | 35.62 |
| RawTherapee | 3.30° | 51.10 |
| Embedded Nikon JPEG | 7.89° | 48.99 |

On the three Nikon frames, Scene2 mean inset L* was lower than every photographic reference. On Canon, PIC was brighter than every reference. Exposure placement needs a scene and highlight check before a global brightness change. Whole-frame mean hue is retained in the raw data for reproducibility. Local color findings use the shirt or chart masks.

## Single-stage diagnostics

The five variants share the sampled stock grid and keep other stages fixed. They use the current Scene2 sensor frame and never enter production.

| Change from sampled Scene2 | Shirt hue | Shirt L* | Chart mean ΔE76 | Chart orange ΔE76 |
| --- | ---: | ---: | ---: | ---: |
| Sampled stock | 1.97° | 34.32 | 20.72 | 14.18 |
| D65-only camera calibration with the same as-shot neutral | 1.99° | 34.48 | 20.71 | 14.13 |
| Fixed daylight channel gains with the stock transform | 1.42° | 37.14 | 27.63 | 18.17 |
| Exposure anchor bypass | 1.97° | 23.68 | 11.09 | 18.17 |
| Common gamut scale | 3.92° | 34.96 | 21.57 | 10.19 |
| Linear base tone with stock roll and output fit | 1.96° | 39.69 | 24.93 | 14.18 |

- **Gamut compression.** Common scaling recovers 1.95° on Nikon fabric and reduces the Sony orange-patch error by about 4 ΔE76. The whole-chart mean gets worse by 0.85 ΔE76. This is evidence for testing hue preservation with broader gamut targets before choosing the mapping.
- **Camera profile.** D65-only calibration shifts the Nikon shirt by only 0.02°. That single substitution does not explain the remaining gap. Other calibration data or profile methods still need a measured target under known lighting.
- **White balance.** Changing the channel gains alone makes the Nikon shirt redder. On the Sony chart it raises average neutral chroma from 1.71 to 12.39. Keep as-shot gains as the baseline and use neutral patches under measured illuminants for follow-up.
- **Exposure placement.** The chart and Canon scene both hit the anchor’s 2.70× cap. Bypassing the anchor reduces chart mean ΔE76 and neutral lightness error from 14.33 to 7.76, but worsens the chart’s orange patch and darkens the Nikon shirt by 10.64 L*. This supports evaluating the placement heuristic separately from the tone curve.
- **Base tone.** Bypassing the shoulder and S curve raises Nikon shirt L* by 5.37 with negligible hue change, and raises Canon frame p95 L* to 100 from 72.33. This diagnostic motivates preserving highlight detail while adjusting midtones.

| Sony α7 II chart reference rendering | Mean ΔE76 | Orange ΔE76 | Neutral mean absolute ΔL* | Neutral mean chroma |
| --- | ---: | ---: | ---: | ---: |
| PIC Scene2 export | 20.73 | 14.20 | 14.32 | 1.71 |
| Darktable | 10.80 | 9.60 | 6.28 | 2.71 |
| RawTherapee | 14.00 | 12.46 | 9.39 | 2.69 |
| Embedded JPEG | 16.79 | 20.09 | 10.17 | 2.21 |

## Speed, memory and parity

Ryzen 5 5600X, six Rayon threads, optimized debug profile, one fresh test process per fixture. The PIC cache starts empty. OS cache was not flushed. There are seven compute samples per cached row. Native RSS is sampled before the fixture’s PNG exports. Peak RSS includes the full diagnostic.

| Fixture | Sensor ms | First native develop ms | Cached CPU draft median / max ms | Cached CPU native median ms | Native / peak RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Nikon DSC_6794 | 717 | 1,067 | 27.4 / 30.3 | 341.0 | 776 / 1,011 |
| Nikon DSC_1255 | 663 | 993 | 26.5 / 28.4 | 328.8 | 746 / 1,120 |
| Nikon DSC_1284 | 738 | 1,095 | 27.3 / 29.5 | 356.1 | 746 / 1,125 |
| Canon EOS 6D | 595 | 943 | 27.4 / 27.5 | 340.7 | 611 / 807 |
| Fujifilm X-T3 | 853 | 1,234 | 30.5 / 32.4 | 381.9 | 771 / 1,009 |
| Sony α7 III | 577 | 904 | 26.7 / 31.3 | 327.9 | 747 / 955 |
| Sony α7 II ColorChecker | 544 | 872 | 26.8 / 33.9 | 329.0 | 741 / 950 |

- The existing real Nikon preview worker test measured 1,430 ms for its first DSC_1255 edit job, including the display stages and excluding GTK paint. Its test harness does not retain an open editor lease. A later job therefore re-entered sensor decode. The separate opt-in diagnostic holds the lease, and the cached timings above measure only float RAW computation. The real preview and export matched byte for byte on release.
- The two existing GL readback tests passed using Mesa llvmpipe on Xvfb. Synthetic 48×48 RAW float output had mean ΔE00 of 0.0291–0.0355, p99 of 0.0618–0.0838 and maximum channel difference of 0.278 8-bit levels. The synthetic full display readback was within one 8-bit level across the four existing recipes. The shader test observed one camera upload across its slider update. The cached after-paint trace on that small fixture was 1.46 ms. Hardware GL, real-file GPU parity and end-to-end interaction latency remain unmeasured.
- The Legacy1 golden gate passed with the recorded hashes. Public and private fixture bytes matched the pinned hashes. No production rendering or browsing code changed. Embedded-JPEG browsing performance was outside this run.

## Proposed next experiments

1. Start with gamut compression. Compare a hue-preserving candidate against current Scene2 on the Nikon mask, the full Sony chart and synthetic saturated gradients. Carry forward the gain on warm colors only if the other colors, clipping behavior and CPU/GPU parity meet the review criteria. Add another saturated real scene before choosing a candidate.
2. Use a known chart with measured lighting to investigate profiles and white balance separately. Include daylight and tungsten and keep the camera JPEG as a photographic reference.
3. Tune exposure placement and base tone separately. Review midtone placement with shadows, clipping and highlight gradients in the same renders. Establish a saved-Scene2 golden for the chosen compatibility contract before a visible default change.

Stop here for owner review. Any later rendering change must preserve Legacy1 and saved Scene2 behavior, keep existing caching and float development, and use an explicit process upgrade for existing edits.
