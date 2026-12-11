# Candidate 68 benchmark: editor pan cost, Clarity off vs on (2026-12-11)

Measured to decide whether candidate 68 (LiveGPU frame plan: reuse the Clarity and effect-luminance blur instead of re-blurring on every pan) is worth doing. Outcome: **parked** (issue #302; see `STATUS-completed.md`, "Round eleven: candidate 68").

## Setup

- Build: `target/debug/pic-rs` at `main` @ `d12c9cfe` (no code changes), `PICASA_TRACE=1`, native Wayland (GNOME), throwaway `HOME`/`XDG_*` (the real library is not touched).
- Hardware: AMD Radeon RX 9070 XT (radeonsi, Mesa 26.2.8), GL 4.6 core.
- Photo: `DSC_1277_edit.jpg`, a real 4016×6016 8-bit JPEG (RGBA8 source, R8 clarity textures). No RAW.
- Editor canvas 733×724 logical px. "100%" = the editor zoom slider at its middle (trace scale 0.9309 with the desktop's fractional scaling).
- Clarity 0.6 vs 0. Four sweeps across the middle 60% of both scroll ranges, 60 steps per sweep at ~16 ms per step, ~240 frames per run.

## Method

- **Pan input:** the canvas ScrolledWindow scrollbars are set over AT-SPI (`pyatspi`). A drag also moves these adjustments, and the adjustments drive `LiveGpuCanvas::set_view` and the GL render, so the render path is the same. The drag gesture handler itself is not exercised.
- **GPU time:** the delta of `drm-engine-gfx` in `/proc/PID/fdinfo`, summed per `drm-client-id`, divided by the number of `gpu_draw_submit_ms` trace lines. This includes GTK's own compositing of the window, which is the same in both states.
- **Latency:** `queue_to_after_paint_ms` (from `set_view` to the frame clock's after-paint) and `gpu_draw_submit_ms` (CPU submit) come from the existing `PIC_EDIT_GPU` trace lines.

**Do not inject input with `xdotool`/XTEST on the owner's GNOME Wayland desktop.** Under `GDK_BACKEND=x11`, XWayland asks the RemoteDesktop portal for input access. That left a remote-input session and a pending permission prompt that blocked the owner's mouse. AT-SPI only, as `pan_measure.py` does.

Run (from the repo root, opens one PIC window for ~1 minute):

```
python3 docs/architecture/benchmarks/candidate-68-editor-pan-clarity/pan_measure.py PHOTO OUTDIR
```

(`OUTDIR` gets `app.log`, one log per run and `summary.txt`; `dump` as a third argument only lists the editor's controls.)

## Results (`results/summary.txt`; per-frame trace lines in `results/*.trace.txt`)

| Zoom | Clarity | Frames | GPU per frame | Queue→paint median / p95 | CPU submit median |
|---|---|---|---|---|---|
| Fit | off | 0 | none | none | none |
| Fit | 0.6 | 0 | none | none | none |
| 100% | off (run 1) | 247 | 1.266 ms | 2.509 / 2.851 ms | 0.024 ms |
| 100% | 0.6 (run 1) | 240 | 2.381 ms | 3.543 / 4.789 ms | 0.033 ms |
| 100% | off (run 2) | 239 | 1.276 ms | 2.514 / 2.805 ms | 0.024 ms |
| 100% | 0.6 (run 2) | 241 | 2.357 ms | 3.519 / 4.701 ms | 0.033 ms |

- **Clarity overhead while panning:** +1.1 ms GPU (+1.08 to +1.12 ms) and about +1 ms median, +1.9 ms p95 queue→paint. The two runs agree to within 0.03 ms.
- **No observed dropped frames:** every view change rendered one frame (frames = `view` lines), and p95 queue→paint stays under 5 ms against a 16.7 ms frame at 60 Hz.
- **No unnecessary rendering at Fit or while idle:** at Fit the photo has no scroll range, so there is nothing to pan. 4.5 s at Fit, clarity on or off, produced no frames and no GPU time.
- **Upper bound for 68:** the 1.1 ms also includes the Clarity apply in the main shader (the `uClarityLuma` lookups), which 68 would keep. So the GPU time 68 could recover is less than 1.1 ms per pan frame on this hardware.

## Limitations

- **One GPU, a fast discrete one.** An integrated or older GPU could pay several times more.
- **JPEG only.** A RAW source uses RGBA16F and R16F clarity textures. The clarity pass is capped at 1200 px on the long side, so it should cost about the same, but that was not measured.
- **Clarity only.** The Pencil Sketch and Dream Glow effect-luminance re-blur (the other half of 68) was not measured.
- **Input path.** Pan was driven through the scrollbars, not a pointer drag, as described under "Method".
