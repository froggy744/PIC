# RAW camera calibration and highlight provenance

This is an opt-in, read-only diagnostic on the eleven fixtures from Stage 1.3. It records the existing calibrated stock render and a diagnostic copy that bypasses only PIC’s CFA highlight reconstruction. The copy uses the same normalization, CFA demosaic and crops as Scene2. Both copies use the stock exposure anchor, matrices, gain and look for the primary comparison. Filmic and sigmoid are used only to reveal the upstream highlight color, never as a proposed profile change.

## Reproduce

Use the scratch copies and outputs from [Stage 1.3](RAW-STAGE-13.md) and the Stage 1.1 chart masks and nominal references. Preserve the fixture hashes. Generated traces contain pixels from private images and should stay outside Git.

```bash
mkdir -p "$PIC_STAGE15"/{capture,out,logs}
cargo test --locked --no-run
# Set PIC_TEST_BIN to the executable Cargo printed.
for raw in "$PIC_STAGE13"/inputs/*; do
  name="$(basename "$raw")"
  PIC_RAW_BASELINE_INPUT="$raw" PIC_RAW_BASELINE_OUTPUT="$PIC_STAGE15/capture" \
    RAYON_NUM_THREADS=6 xvfb-run -a -s "-screen 0 1920x1080x24" \
    env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo \
    "$PIC_TEST_BIN" raw_profile_stage15_capture --ignored --test-threads=1 --nocapture \
    > "$PIC_STAGE15/logs/$name.log" 2>&1 || break
done
OPENBLAS_NUM_THREADS=1 /usr/bin/time -v python3 -I scripts/raw-fixtures/profile-stage15.py \
  "$PIC_STAGE15" "$PIC_STAGE13" "$PIC_STAGE11"
```

Suggested focused verification uses the commands in [GUI test instructions](../README-gui-tests.md) for ignored real-photo tests. Run `develop::profile::tests`, `develop::highlights::tests`, the RAW-source classification tests, the Legacy1 golden gate, and the existing `scene2_validates_on_real_photos` test. Use `--test-threads=1` throughout.

## What the capture records

- Rawler camera-table matrix entries, the as-shot coefficients and green-normalized sensor neutral, solved source white, the balanced-to-Rec.2020 and balanced-to-sRGB matrices, and the original gain. Independently reconstruct the matrix from reported XYZ-to-camera entries, source white and Bradford constants. Reproduce the Stage 1.3 exposed float grid without a second exposure or white balance.
- The diagnostic D65-only and A-only cases use the same camera neutral and rest of the look, with the selected endpoint matrix and the resulting source-white adaptation. The gains-only cases substitute a nominal white’s camera neutral in the diagonal division and leave the stock matrix fixed. These are sensitivity controls. They are not physical profiles for arbitrary lighting.
- For the traced upright Nikon Z 5, use the same every-fourth sample from the 1,800-pixel grid. For each sample map the default crop back to the Bayer sensor. Report all sensor-channel counts and mean levels in its centered 5×5 CFA window. Count samples at the 0.98 reconstruction threshold separately from sites at or above normalized white. An observed change means a recorded site differs by more than `1e-6`; a reconstructed update can leave a value effectively unchanged.
- Fix the highlight band to the top five percent of stock post-gamut luminance. In that band, classify a probe pixel as purple when sigmoid’s displayed OKLab has positive a, negative b and chroma above 0.02. Use the same mask for every stage and counterfactual, and report the complementary highlight control. The diagnostic can keep filmic or sigmoid’s luminance and restore only the white blend fraction measured under Scene2. This isolates how much of the visible color is exposed by the roll-off behavior.
- Camera-RGB channels are sensor coordinates. The WB-balanced red/green/blue ratios are used to locate imbalances **before** calibration. OKLab metrics apply only after the camera matrix. Where indicated, normalize each positive-luminance RGB to the same linear Y=0.5 so gain or brightness does not masquerade as increased chroma.
- Test two types of synthetic input. Real decoded matrices process neutral and saturated gradients without artificial clipping. A separate known synthetic Bayer scene uses each color's specified input, the real Z 5 neutral, and independently clips each photosite to one before running the real reconstruction routine. It tests neutral and saturated gradients, including cases where all channels are clipped. Ground-truth ratios there do not substitute for knowing the original color of the real scene.
- Both Sony charts use their existing registered patch masks and nominal published D50 values. The field illumination and exact chart formulation remain unverified. A smaller chart error in a single endpoint or gains-only control is not enough to adopt a profile.

## Outputs

- `profile-data.json` contains matrices, settings, all-fixture distributions and the per-stage trace.
- `DSC_6794-traced-pixels.csv` ties selected output pixels to their CFA neighborhoods, WB, matrices, exposure and output controls.
- `profile-chart-patches.csv` records all chart patches for stock and the diagnostic controls.
- `synthetic-cfa.csv` in the capture directory records known input ratios, clipping and actual reconstruction.
- The two Nikon contact sheets show the stock look, the earlier tone probes, and the two diagnostic interventions.
