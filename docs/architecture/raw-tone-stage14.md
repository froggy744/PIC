# RAW base tone and highlight roll-off · Stage 1.4

## Existing Scene2 tone mathematics

The cached sensor stages normalize black and white, reconstruct clipped photosites where possible, and demosaic. The frame-derived exposure anchor and user EV then scale the white-balanced, profiled camera-to-linear-sRGB matrix. The tone curve receives those exposed scene values through the following fixed order. [Pixel parameters](../../src/develop/pixel.rs) · [Shared float look](../../src/develop/look.rs) · [GPU entry point](../../src/develop/scene2.frag)

1. Compute linear luminance `Y=dot(w, c)` with (w=(0.2126,0.7152,0.0722)) and increase chroma by setting (v=Y+1.12(c-Y)) channel by channel.
2. Compress the three channel distances from the brightest component of (v) with the existing Scene2 gamut function, then floor negative components to zero. Call this RGB (a), and let `y = dot(w, a)`. The toe and shoulder see **this post-compression luminance**. The gamut function can already have changed luminance before the tone curve runs.
3. Clamp the user’s RAW highlight recovery to `r ∈ [0, 1]`. It sets the knee (k=0.62(1-0.5r)), from 0.62 to 0.31. This is a look-stage control. It is separate from reconstruction of sensor samples ahead of demosaic. The scalar exponential shoulder and S contrast are

   ```text
   S(y;k) = y                                      if y ≤ k
          = k + (1−k) [1 − exp(−(y−k)/(1−k))]      otherwise

   T(y;k) = S + 0.38 S(1−S)(2S−1)
   ```

   (S) and its first derivative agree at the knee. Its second derivative changes from zero to (-1/(1-k)) across the knee. The S stage has derivative (1+0.38(-6S²+6S-1)), between 0.62 and 1.19 over `S ∈ [0, 1]`. Neutral tone is monotone in real arithmetic, starts at black with slope 0.62, has its fixed point at (S=0.5), and tends to one. For (S<0.5) the term darkens the shoulder output. For (S>0.5) it brightens it. For example at (y=0.18) with no recovery it maps to approximately 0.1441.
4. Multiply (a) uniformly by (T/y) for positive (y). At mapped luminance 0.82 start rolling toward the neutral (T):

   ```text
   u = clamp((T−0.82)/0.18, 0, 1)
   w_white = u²(3−2u)
   b = (1−w_white)(a T/y) + w_white T
   ```

   Uniform gain and this blend preserve the intended linear luminance (T) and the direction of the non-neutral RGB offset. The blend reduces its magnitude, so it desaturates. Perceptual hue or encoded RGB hue can move even when the linear RGB direction is unchanged. The smoothstep is C1 at its endpoints.
5. Multiply `b` by `min(1, 1/max(b))` when the peak is positive. The last fit preserves channel ratios and can lower output luminance below (T). The active-fit transition is continuous and can have a slope kink. On a fixed saturated ray it can create a plateau before the white roll begins. Clamp the fitted channels and apply the standard piecewise sRGB transfer. Non-finite input and scenes with no positive light render black.

Neither the transfer nor the final fit provides scene highlight reconstruction. Highlight detail comparisons in this experiment refer to separation of already-developed samples.

## Primary isolated experiments

All real renders reuse the verified Scene2 exposure gain, camera profile, as-shot white balance, chroma boost, gamut compression, upper fit and encoding. The prototypes change the scalar curve or the white-roll start. Parameters were fixed before comparing the eleven fixtures. None of these alternatives is integrated into PIC.

| Experiment | Variable |
| --- | --- |
| Exponential without S contrast | Existing knee and shoulder with the S term removed. Separates the lower-mid darkening from shoulder effects. |
| Identity then rational shoulder | Preserve linear luminance exactly through the existing knee, then (k+(1-k)(y-k)/((1-k)+(y-k))). The first derivative matches at the knee and the tail approaches white more slowly. |
| Filmic rational | Hable-style rational toe and shoulder, factored to avoid subtraction at black. Normalize to asymptotic white and set the curve’s 18% pivot at `0.18 → 0.18`. The resulting scalar is `x(0.15x+0.01785714)/(x(0.15x+0.50)+0.06)` with `x=3.94537248 W`. |
| Log-luminance sigmoid | A log-logistic curve (y^{1.2}/(y^{1.2}+a)), with (a=(0.82/0.18)0.18^{1.2}). It maps 18% to 18% with a softer black slope. |
| Later white roll | Keep the stock curve and shift the smoothstep’s start from 0.82 to 0.90. This isolates highlight desaturation from scalar tone. |

The two global curves use a monotone recovery reparameterization (W=S_{0.62}^{-1}(S_k(y))) so stock recovery is exact in shoulder coordinates. At zero recovery (W=y). Use the logarithm of the remaining shoulder headroom to compute it without taking the logarithm of a value rounded to zero. Synthetic sweeps explicitly exercise recovery 0, 0.5 and 1. It is a benchmark convention and does not propose how to expose a future process.

Sources for curve families are [John Hable’s filmic operators](https://filmicworlds.com/blog/filmic-tonemapping-operators/), [Darktable’s log-logistic sigmoid documentation](https://docs.darktable.org/usermanual/development/en/module-reference/processing-modules/sigmoid/) and [Reinhard et al. on global photographic tone reproduction](https://w3.impa.br/~lvelho/ip02/papers/reinhard/).

## Results on real RAWs

The six methods ran on all eleven existing fixtures. The reconstructed stock images matched the seven original Rust sample grids to within one encoded level. The measured tone-only comparisons use recovery zero, the defaults under investigation. [Reproduction and definitions](../../scripts/raw-fixtures/RAW-STAGE-14.md)

### Nikon darkness has a measurable tone contribution

On DSC_6794, removing the S term raised the same registered shirt region from **L* 34.32 to 39.69**, with the exposure gain held exactly fixed. Midtone-band lightness rose by 5.34 L*, and shadow-band lightness rose by 3.25 L*. The no-S control also lifted the midtone band on the other ten fixtures. Lift varied with scene content. It did not remove the gap to the Nikon embedded JPEG, which measured L* 48.99 on the prior matched shirt mask. All six methods left the shirt hue near 1.96° to 1.97°. The existing gamut issue therefore survives these tone changes.

| DSC_6794 method | Fixed shadow / midtone / highlight median L* | Fixed highlight span L* | Adjacent highlight contrast p95 L* | Final upper rail |
| --- | --- | ---: | ---: | ---: |
| Scene2 | 5.59 / 35.64 / 99.88 | 0.27 | 0.09 | 1.88% |
| Exponential without S | 8.84 / 40.98 / 99.81 | 0.42 | 0.14 | 1.99% |
| Identity then rational shoulder | 8.84 / 40.98 / 97.13 | 1.72 | 0.97 | 2.43% |
| Filmic rational | 10.19 / 42.15 / 88.60 | 5.28 | 2.44 | 0.36% |
| Sigmoid | 6.00 / 40.79 / 92.48 | 4.30 | 3.30 | 0.49% |
| Later white roll | 5.59 / 35.64 / 99.88 | 0.27 | 0.09 | 5.91% |

On this backlit frame all three global or rational-shoulder alternatives increase near-white separation at zero EV. At +1 EV the stock highlight band is effectively flat. Sigmoid still has a 2.12 L* span and the rational shoulder 0.75. At −2 EV, stock has a larger band span than either, 19.11 L* versus 11.30 and 15.68. The benefit depends on where the highlights land. The metric cannot distinguish optical texture from noise in a captured highlight.

Other fixtures show costs that the Nikon shirt conceals:

- In the ISO 12800 Nikon fixture, stock highlight span is 13.96 L*. It drops to 8.23 with filmic and 8.94 with sigmoid. On Canon, the corresponding numbers are 26.94, 11.18 and 11.94. A longer high-exposure tail does not imply more contrast through every highlight range.
- In the Fujifilm X-T3 scene, the rational shoulder raises the midtone band from 46.11 to 50.65 L*, but reduces the fixed highlight span from 1.75 to 1.38. On the Sony α7 III, it increases the fixed highlight span from 10.65 to 14.42 while increasing upper-rail pixels from 3.91% to 5.30%.
- Filmic and sigmoid reveal visible pink in water and sky highlights on the main backlit Nikon frame. In the fixed highlight band, p95 OKLab chroma rises from 0.0001 in stock to 0.0512 in filmic and 0.0452 in sigmoid. About 23% of the band is in the purple quadrant above 0.02 chroma for either alternative, up from zero. The stock roll neutralizes those highlights. Lower tone luminance delays that effect, despite the unchanged roll threshold. The experiment does not locate the source of the original chroma.
- Delaying the white roll raises upper-rail pixels in all four backlit Nikon frames. In DSC_6794 the rail count rises by 4.04 percentage points with no meaningful gain in highlight separation. A lower percentage of pixels blending toward white does not prove better saturation handling. The later blend causes the unchanged upper fit to do more work.

### Chart color, luminance and chroma

The two charts are a diagnostic against nominal D50 values under different captures and surrounds. The photographs, shadow measurements and highlight benchmarks remain independent checks.

| Method | Sony daylight mean ΔE00 / ΔE76 | Sony illuminant A mean ΔE00 / ΔE76 | Daylight neutral chroma |
| --- | ---: | ---: | ---: |
| Scene2 | 14.51 / 20.72 | 6.97 / 10.48 | 1.71 |
| Exponential without S | 15.38 / 21.39 | 4.49 / 7.29 | 1.89 |
| Identity then rational shoulder | 14.56 / 19.31 | 4.50 / 7.30 | 2.73 |
| Filmic rational | 11.81 / 14.93 | 5.86 / 9.05 | 3.10 |
| Sigmoid | 12.93 / 16.42 | 5.22 / 8.39 | 3.22 |
| Later white roll | 14.10 / 19.85 | 6.97 / 10.48 | 1.94 |

Filmic and sigmoid improve both mean chart scores while increasing daylight neutral chroma and reducing local contrast in some real highlights. Pure gray remains neutral in the synthetic tests. Real near-neutral colors can change in chroma as their brightness and white blending change.

Pre-fit luminance agreed with the intended tone to within 0.00000018 throughout the real sample set. That equality does not hold after output fit. For example, the Canon baseline p95 loss from fitting was 0.418 in linear Y. The late roll increased it to 0.504. The Sony α7 III fixed saturated sample had p95 OKLab hue change from stock of 1.25° for no-S and 2.82° for rational, filmic and sigmoid. The stock gamut math is unchanged, but scaling, white blending and fitting leave different perceived colors. On the Canon saturated sample, sigmoid changes mean OKLab chroma by +0.0149 relative to stock even though p95 hue moves by only 0.07°.

### Ramps, color gradients and recovery

Each recovery setting tested 4,097 neutral steps, 61,440 color-gradient samples, and neutral and chromatic exposure brackets. All curves preserved black and neutral channels. There were no descending steps larger than 0.0001 L* on any fixed colored ramp. Monotone output can still contain flat regions. For the stock knee, measured slopes immediately before and after were 1.15720 and 1.15699. At the upper-fit transition on one fixed saturated ray, they were 1.13817 and effectively zero. The virtual brackets show how that plateau looks on real exposures under the same renderer.

| Method | Neutral T at Y=0.01 / 0.18 / 1 / 4, recovery off | Colored steps effectively flat, recovery off | Median colored L* separation Y≈1→4, recovery off / full |
| --- | --- | ---: | ---: |
| Scene2 | 0.006 / 0.144 / 0.893 / 1.000 | 20.64% | 6.20 / 20.25 |
| Exponential without S | 0.010 / 0.180 / 0.860 / 1.000 | 21.25% | 8.78 / 21.37 |
| Identity then rational shoulder | 0.010 / 0.180 / 0.810 / 0.962 | 7.77% | 18.40 / 9.67 |
| Filmic rational | 0.012 / 0.180 / 0.551 / 0.831 | 14.67% | 6.09 / 2.65 |
| Sigmoid | 0.007 / 0.180 / 0.632 / 0.901 | 12.22% | 11.77 / 7.04 |
| Later white roll | 0.006 / 0.144 / 0.893 / 1.000 | 22.55% | 10.89 / 21.59 |

The alternate shoulder and global curves did **not** reproduce the existing recovery’s improvement in the Y≈1→4 colored interval. This is an explicit reason for review before any new process. The current recovery slider stays untouched. The virtual EV brackets cover all eleven recorded grids and cannot evaluate sensor clipping or changes in ISO noise.

### Numerical agreement and performance

The same 458,135 real and synthetic samples ran on CPU NumPy and independent OpenGL shaders. The compared shader dispatches used llvmpipe software GL and a Radeon RX 9070 XT on radeonsi. Benchmarks include dispatch and synchronization to completion, excluding transfers and GTK. CIEDE2000 uses the implementation validated against the published pairs in Stage 1.2.

| Method | CPU NumPy median ms | llvmpipe median ms | Radeon median ms |
| --- | ---: | ---: | ---: |
| Scene2 | 65.32 | 1.312 | 0.093 |
| Exponential without S | 60.89 | 1.325 | 0.091 |
| Identity then rational shoulder | 59.67 | 1.270 | 0.095 |
| Filmic rational | 62.52 | 1.327 | 0.088 |
| Sigmoid | 67.30 | 1.458 | 0.090 |
| Later white roll | 65.03 | 1.336 | 0.100 |

Worst CPU/GPU ΔE00 across all six variants was 0.000149 on software GL and 0.000168 on Radeon. The test allocated 13.98 MiB across the two explicit shader buffers. Peak host RSS was 119 MiB software and 74 MiB hardware, and the full offline analysis peaked at 837 MiB. These do not measure VRAM, production editor latency or hardware frame presentation. Legacy1 golden outputs, five stock look tests and the real Scene2 CPU preview/export parity test passed.

## Recommendation for review

Keep Scene2. Carry these candidates into a later combined **test matrix**, with stock, isolated tone, isolated exposure or gamut, and combined cases all labeled separately:

1. **No-S with Half Scene2 exposure**, plus unit gain and robust-midtones controls. It is the cleanest low-mid lift and retains the stock shoulder and the direction of the existing recovery effect. Test whether it offsets the darker Nikon subjects measured under Half Scene2 without exacerbating saturated rails or over-brightening chart neutrals.
2. **Sigmoid with stock and Half Scene2 exposure**, plus no-S as a control. It yields a softer black than no-S, improves both mean chart scores in isolation and retains more contrast in bright backlit brackets. Require the comparison to reveal its weaker recovery response, the Nikon highlight cast, and reduced highlight contrast in the Canon and high-ISO Nikon scenes.
3. **Rational shoulder with stock exposure, with the experimental soft luminance ray as a separate gamut factor.** It has a useful luminance-preserving range and wider separation in high-EV brackets. Check whether the soft ray can reduce the increased rails without reintroducing the Sony patch regressions from Stage 1.2. Use hard OKLab as a perceptual hue benchmark. No gamut prototype is approved for production.

Use the filmic curve as a reference for stronger compression. Its cost in several highlight bands makes it a lower priority for combined testing. The late roll alone raises the rail count and offers no useful Nikon midtone or highlight separation gain. No combined renderer was implemented in Stage 1.4.
