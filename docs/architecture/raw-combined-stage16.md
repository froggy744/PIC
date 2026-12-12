# Combined rendering experiments · Stage 1.6

Accepted by the owner on 2026-12-12. This closes the RAW colour and tone investigation: Scene2 stays the production process. Exposure placement and highlight treatment are parked in [STATUS](STATUS.md).

**Recommendation: keep Scene2. Do not start a Scene3 process.** None of the nine combinations improves the overall result without a significant regression elsewhere, so no candidate qualifies as a production finalist. The main photographic error these fixtures show is exposure placement, which depends on the scene. A global tone or gamut change moves every photo in the same direction. On the training Nikon frames, Scene2's midtones sit 12–23 L* *below* the camera JPEG. On the unseen portraits they sit 4–7 L* *above* it. The tone changes that fixed the first group made the second worse.

The run is diagnostic only. Production rendering, Legacy1, saved Scene2 edits, camera profiles, white balance, cached sensor stages and embedded-JPEG browsing are unchanged. [Reproduction, inputs and definitions](../../scripts/raw-fixtures/RAW-STAGE-16.md)

## What was tested

Each variant has one exposure, one tone curve, one gamut mapping and one white-blend rule, all frozen before the validation set was rendered (`frozen-parameters.json`, 2026-12-12 19:08, with file hashes; the validation run refuses to start if they change). Every component reproduces its earlier stage exactly. Stock matches the Stage 1.1 images within one 8-bit level. The no-S, sigmoid and rational variants match Stage 1.4, and the soft-ray and hard-OKLab variants match Stage 1.2, within 2e-5 linear.

| Id | Exposure | Tone | Gamut | White blend |
| --- | --- | --- | --- | --- |
| P1 | Scene2 anchor | Scene2 S curve | stock | stock rule |
| P2 | half Scene2 | no S | stock | rule |
| P3 | Scene2 | no S | stock | rule |
| P4 | Scene2 | sigmoid | stock | rule |
| P5 | half Scene2 | sigmoid | stock | rule |
| P6 | Scene2 | rational shoulder | soft luminance ray | rule |
| P7 | Scene2 | rational shoulder | stock | rule |
| P8 | robust midtones | no S | stock | rule |
| P9 | unit gain | no S | stock | rule |

Isolated controls change one factor from P1. X1–X3 change only the exposure (half, robust, unit). X4 changes only the gamut, to the soft ray, and X5 to hard OKLab as the perceptual hue benchmark. X6 combines the rational shoulder with hard OKLab. B3–B7 repeat P3–P7 with only the white-blend weight replaced by Scene2's (the Stage 1.5 restored-blend control), so the blend is tested as an independent factor.

The data are 11 training fixtures with both Sony ColorCheckers, synthetic sweeps, the fixed Stage 1.5 Nikon trace, and a validation set of 13 photographs never used before. That set has six fixture-library files (Canon EOS RP, Nikon D800 and D850, Panasonic G9 ColorChecker scene, Ricoh GR III, the owner's Z 5 DX portrait). It also has seven CC BY-SA Play Raw files: five portraits (darker skin under market tarpaulins, tungsten plus flash indoors, golden hour, indoor home light, overcast festival), one green-glass reflection portrait and one ISO 18000 cat.

## Charts (nominal references, limited)

Mean / median / p95 / max ΔE00, mean ΔE76, neutral mean |ΔL*| and neutral chroma. "Worse" counts patches whose ΔE00 rose by more than 3 from Scene2.

| Variant | Daylight ΔE00 | ΔE76 | Neutral ΔL* / C | Worse >3 | Illuminant A ΔE00 | ΔE76 | Neutral ΔL* / C | Worse >3 |
| --- | --- | ---: | --- | ---: | --- | ---: | --- | ---: |
| P1 | 14.51 / 15.18 / 20.35 / 26.01 | 20.72 | 14.33 / 1.71 | – | 6.97 / 6.51 / 10.30 / 10.78 | 10.48 | 8.17 / 1.58 | – |
| P2 | 7.34 / 7.16 / 10.38 / 11.00 | 9.68 | 6.00 / 2.60 | 0 | 3.57 / 2.67 / 8.60 / 8.92 | 5.83 | 2.60 / 1.80 | 0 |
| P3 | 15.38 / 16.26 / 20.63 / 22.04 | 21.39 | 15.67 / 1.89 | 6 | 4.49 / 4.54 / 8.50 / 9.24 | 7.29 | 5.36 / 1.70 | 0 |
| P4 | 12.92 / 14.66 / 19.10 / 19.63 | 16.42 | 11.63 / 3.22 | 5 | 5.22 / 5.35 / 9.39 / 11.86 | 8.39 | 7.83 / 1.64 | 1 |
| P5 | 6.54 / 6.61 / 9.66 / 10.88 | 8.78 | 5.54 / 2.93 | 0 | 4.25 / 3.40 / 8.84 / 9.79 | 6.92 | 5.04 / 1.72 | 1 |
| P6 | 17.03 / 18.07 / 21.63 / 22.61 | 24.96 | 14.56 / 2.73 | 11 | 4.54 / 4.54 / 7.11 / 9.24 | 6.79 | 5.38 / 1.70 | 0 |
| P7 | 14.56 / 15.80 / 19.91 / 20.75 | 19.32 | 14.56 / 2.73 | 6 | 4.50 / 4.54 / 8.50 / 9.24 | 7.30 | 5.38 / 1.70 | 0 |
| P8 | 15.38 / 16.26 / 20.63 / 22.04 | 21.39 | 15.67 / 1.89 | 6 | 5.59 / 5.89 / 9.19 / 9.94 | 8.74 | 7.08 / 1.65 | 0 |
| P9 | 4.35 / 4.48 / 7.52 / 8.99 | 7.55 | 4.90 / 2.73 | 0 | 5.40 / 4.63 / 10.42 / 10.69 | 7.58 | 3.07 / 1.88 | 3 |

- Stock-exposure variants worsen blue A3 and green D2 by about +4.5 ΔE00 on the daylight chart, because their midtones get brighter. P6 repeats the Stage 1.2 soft-ray regressions: orange A2 +13.5, orange-yellow F2 +11.8.
- Sigmoid darkens the white patch A4 by +2.9 (daylight, P5) and +6.6 (illuminant A, P4) ΔE00: it never maps to display white.
- The half-exposure variants and P9 win on the daylight chart. Most of that comes from neutral lightness. The daylight chart hits the 2.70× anchor cap, so any lower gain helps it. Daylight neutral chroma rises or stays level in every variant except B4 (1.65 against 1.71).
- All 960 patch rows are in `chart-patches.csv`.

## Photographs

### Training (11 fixtures)

Midtone ΔL* against the registered camera JPEG, for the four-frame backlit Nikon sequence and two others. Fixed highlight band: span, upper rail and purple share.

| Variant | Nikon sequence midtone ΔL* vs camera | DSC_6794 highlight span / rail / purple | Sony α7 III midtone ΔL* / span / purple | Canon midtone ΔL* (monochrome reference) |
| --- | --- | --- | --- | --- |
| P1 | −17.5 to −20.5 | 0.27 / 1.88% / 0% | −3.8 / 10.7 / 8.9% | +10.1 |
| P2 | −17.9 to −22.2 | 1.73 / 0.93% / 0% | −10.3 / 18.4 / 25.1% | +4.4 |
| P3 | −12.2 to −15.2 | 0.42 / 1.99% / 0% | −0.5 / 13.9 / 12.4% | +14.5 |
| P4 | −12.5 to −15.5 | 4.31 / 0.49% / 23.1% | −1.3 / 14.1 / 37.4% | +14.4 |
| P5 | −18.6 to −23.2 | 5.72 / 0.35% / 23.0% | −10.3 / 11.1 / 37.1% | +4.2 |
| P6 | −13.8 to −16.6 | 1.69 / 0% / 0.1% | −0.5 / 5.8 / 17.7% | +14.6 |
| P7 | −12.2 to −15.2 | 1.72 / 2.43% / 3.3% | −0.5 / 14.4 / 37.6% | +14.5 |
| P8 | −5.2 to −12.2 | 0.05 / 1.28% / 0% | −11.6 / 17.8 / 28.3% | +7.1 |
| P9 | −23.0 to −28.4 | 4.75 / 0.28% / 3.0% | −18.8 / 18.7 / 37.1% | −4.2 |

P3, P6 and P7 recover 5 L* on the dark Nikon frames, with shadows +2.5 to +3.4 L*. P8 gets closest, but flattens the main frame's highlight band to a 0.05 L* span. On the illuminant-A chart scene and the Canon it moves those frames further from their references.

### Validation (13 unseen files, frozen parameters)

Median over the 12 files with a usable camera JPEG (the Ricoh's embedded preview is a 53 KB thumbnail), and the 11 with a usable skin proxy.

| Variant | Median midtone ΔL* vs camera | Median ΔE00 vs camera | Median skin-proxy ΔE00 | Mean upper rail | Median highlight span |
| --- | ---: | ---: | ---: | ---: | ---: |
| P1 | 5.62 | **5.54** | **7.79** | 2.52% | 15.74 |
| P2 | 4.19 | 6.64 | 10.59 | 2.68% | 16.10 |
| P3 | 9.25 | 7.62 | 8.30 | 2.47% | 15.24 |
| P4 | 8.43 | 6.92 | 8.61 | 0.19% | 10.89 |
| P5 | **3.23** | 7.10 | 10.91 | 1.23% | 13.60 |
| P6 | 9.24 | 7.70 | 8.28 | 0.00% | 9.86 |
| P7 | 9.25 | 7.63 | 8.28 | 2.43% | 12.10 |
| P8 | 9.25 | 7.62 | 8.30 | 2.10% | 16.81 |
| P9 | 5.28 | 8.62 | 18.85 | 3.92% | 12.56 |

- Twelve of the 13 validation files hit Scene2's 2.70× anchor cap. The exception is the D800 sky frame at 0.66×.
- On the portraits Scene2 is already brighter than the camera JPEG: +6.9 L* on the darker-skin market portrait, +4.5 on the festival portrait, +3.5 on the Z 5 DX portrait. The stock-exposure lifts push those to +9.8 to +12.3.
- Half exposure (P2/P5) restores midtone agreement but drops highlights by 8–20 L* against the camera. Whites turn grey: the shirt in the market portrait sits at L* 70–75 instead of 89–91. Skin ΔE00 also gets worse.
- Scene2 has the lowest overall and skin colour error against the camera JPEGs. The camera JPEG is a photographic reference, not ground truth.

### Natural appearance and 100% crops

- **Nikon glare at native resolution.** Sigmoid (P4/P5) outlines every clipped water glint and the swimmer in magenta. P7 and P9 show weaker fringes, and P6 tints the glare pink. P1, P3 and P8 render it white. This is the Stage 1.5 clipped-site residual, now visible at the edges of reconstructed regions.
- **Portrait skin (Z 5 DX, 100%).** The no-S and rational variants brighten skin and flatten its modelling slightly. Sigmoid lowers skin contrast. Unit gain is clearly too dark. No variant is visibly more natural than Scene2.
- **Market portrait (darker skin).** All stock-exposure lifts wash out the face and the white shirt compared with the camera. Half exposure keeps the face but greys the shirt.

The full-frame sheets, the crop sheets, the native crops and an anonymised A–I blind sheet per validation photo are in the private review page. The blind key is stored separately. The blind sheets are for the owner. Nothing here claims a blind judgement.

## Nikon highlight trace (fixed Stage 1.5 masks)

1,563 fixed pink samples within the 6,773-sample highlight band of DSC_6794. Each variant is evaluated with stock reconstruction and with reconstruction bypassed.

| Variant | Fixed mask still purple, stock reconstruction / bypassed | Matched-Y chroma, reconstruction / bypassed | Purple samples with a clipped blue site (non-purple highlights) | Highlight span |
| --- | --- | --- | --- | ---: |
| P1 | 0% / 0% | 0.0000 / 0.0003 | – (40%) | 0.27 |
| P4 | 100% / 100% | 0.0213 / 0.1020 | 95% (24%) | 4.31 |
| B4 | 0% / 0% | 0.0000 / 0.0003 | – | 4.22 |
| P5 | 99% / 99.9% | 0.0219 / 0.1020 | 95% (24%) | 5.72 |
| B5 | 0% / 0% | 0.0003 / 0.0064 | – | 5.64 |
| P6 | 0.5% / 53.9% | 0.0067 / 0.0165 | 100% | 1.69 |
| P7 | 14.4% / 99.0% | 0.0067 / 0.0466 | 99% | 1.72 |
| P9 | 13.0% / 99.8% | 0.0064 / 0.0768 | 96% | 4.75 |

95–100% of each variant's purple samples sit in CFA neighbourhoods with a clipped blue site, against 24–40% of the non-purple highlights. Stock reconstruction removes 59–92% of the matched-luminance residual chroma, and Scene2's white blend hides the rest. On this frame, restoring Scene2's blend weight removes the pink while keeping the separation gain (B4: span 4.22 against 4.31).

**The restored blend is not universally correct.** On the Sony α7 III it cuts highlight span from 14.4 to 8.1 L* for the rational shoulder (P7 to B7) and from 14.1 to 10.3 for sigmoid (P4 to B4). Sigmoid with the stock blend still never reaches white: highlight median L* is 92.6 on the main frame, against 99.9 for Scene2. The synthetic recovery response improves over sigmoid (median coloured L* separation 12.1 / 13.8 at recovery 0 / 1) but stays below Scene2's 6.2 / 20.3 response at full recovery.

## Canon EOS 6D: a separate white-balance question

The Canon cast is not a highlight effect:

- **Whole frame.** Purple covers 98% of the fixed shadow band, 67% of the midtones and 77% of highlights in Scene2. Every tone variant leaves the shadow and midtone shares unchanged. Bypassing reconstruction changes the highlight share by less than 2 points. No site reaches normalised white.
- **WB as recorded.** PIC applies the as-shot levels exactly as the camera recorded them (`WB_RGGBLevelsAsShot` 1725/1024/1024/2085, 4000 K auto WB, matching the decoder). Darktable does the same and is also magenta.
- **RawTherapee.** Its default natural-looking render uses "Camera" WB with multipliers about ×0.48 red and ×0.57 blue relative to the recorded levels. A manual 4000 K WB reproduces most of the magenta. With the plain matrix and camera WB its colours stay natural.
- **LibRaw** (system 0.21 via ctypes) does not read this file's WB at all (all multipliers 1024). It matches PIC within 1% on the Nikon and Sony probes.
- **No colour truth.** The camera JPEG is monochrome (Picture Style Monochrome), so this scene has no colour reference.
- **Raw data.** In PIC's balanced raw data the whole frame has R/G ≈ 2.0–2.5 and B/G ≈ 1.5–1.75, unusual even for a brick-and-wood scene.
- **Conclusion.** The as-shot multipliers, or how this camera's auto-WB record should be read, are the open question. Highlight and tone work cannot address it. Leave the Canon colour out of candidate ranking until a WB-source investigation with a known neutral settles it.

## Consistency, numerics and performance

- **Sequence consistency.** Registered sky L* spread across the four-frame Nikon sequence is 1.82 for Scene2. The others: P2 4.29, P3 2.29, P4 3.25, P5 3.37, P6 1.94, P7 1.94, P8 1.27 (with flat highlights), P9 5.65. The half and unit exposures weaken the normalisation, as Stage 1.3 found.
- **Synthetic sweeps.** Every variant keeps neutrals exactly neutral, black at zero and the neutral ramp monotone. The hard-OKLab benchmarks produce 434–1,451 descending coloured steps, which disqualifies them as renderers. The soft-ray variants have no coloured rails (P6 0%) and no flat steps.
- **CPU/GPU parity.** 326,764 samples per variant. Worst ΔE00 is 0.00011 on llvmpipe (software GL) and 0.00014 on an AMD Radeon RX 9070 XT (radeonsi), excluding the hard-OKLab benchmarks, whose bisection gives 0.0098 on both.
- **Standalone shader dispatch** (median, completion only): 0.54–1.29 ms on llvmpipe and 0.070–0.087 ms on the Radeon. NumPy CPU on the same samples: 32–60 ms (85–96 ms for OKLab). Peak host RSS: 114 MiB software, 73 MiB hardware.
- **Analysis cost.** The offline analysis peaked at 2.6 GiB (training) and 0.9 GiB (validation).
- **Not measured.** Editor slider-to-paint latency, texture upload and VRAM were not measured. No variant was integrated, so those numbers do not exist. Production Scene2 timing is unchanged from Stage 1.1.
- **Compatibility checks.** The Legacy1 golden gate (`raw_renders_match_the_recorded_baseline`), `scene2_validates_on_real_photos`, 5 look, 7 profile, 4 highlight-reconstruction and 4 RAW-source tests all passed, one per process, with `--test-threads=1`.

## Finalists and what remains open

**No production finalist.** Two research leads are worth carrying, and neither is a Scene3 proposal:

1. **No-S tone (P3) only together with a new exposure placement study.** It is the cleanest lift for dark subjects. It keeps highlight neutrality, rails and recovery, and adds no pink. It only helps where Scene2 is too dark, and Scene2's error changes sign between scenes. The anchor's 2.70× cap (hit by 12 of 13 validation files and both difficult training scenes) and its p50/p85 targets are the next thing to examine, against camera JPEGs on a larger portrait set.
2. **Sigmoid with an explicit highlight-colour treatment** (B4/B5 point the way). It gives real highlight separation on backlit frames, but needs white reaching display white, a blend that does not flatten the α7 III highlights, and no magenta fringes at native resolution. Validation ran only P1–P9, so the blend variants are unvalidated.

**Unverified or limited:**

- No sports photographs.
- Only one mixed-light portrait.
- Highest-ISO validation file is a cat (ISO 18000).
- Twelve owner Z5 II portraits were unusable (High Efficiency★, candidate 83).
- The skin mask is an automatic hue proxy.
- Camera JPEGs are a photographic reference, not ground truth.
- Chart illumination and formulation are unverified.
- The blind sheets await the owner's review.
- Editor latency and VRAM were not measured.
