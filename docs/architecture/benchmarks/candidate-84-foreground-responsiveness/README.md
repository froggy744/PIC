# Candidate 84: foreground responsiveness during background work (2026-12-12)

Live driver for the measurements in `docs/architecture/STATUS-completed.md` under 84.

- `c84.py` runs PIC with `cargo run` (debug) on the owner's Wayland desktop, with a private HOME and XDG library.
  - It timestamps stderr lines (`PICASA_TRACE`) on arrival.
  - Every 100 ms it samples per-thread CPU and `schedstat` run-queue wait, context switches, RSS and HWM, sysfs `gpu_busy_percent`, and fdinfo `drm-engine-gfx` and VRAM.
  - It pings the GTK main loop every 20 ms with an AT-SPI D-Bus property read, which the app answers on its main context.
- Input is AT-SPI only: actions, values and table `select_all`. Never XTEST or ydotool.
- `scenario.py` drives the sessions:
  - one background load per session: export or print of the whole selection;
  - Exposure sweeps on a Scene2 RAW: 150 steps at 30 Hz, in bursts until the load ends;
  - viewer navigation.
- `analyze.py` summarises a run directory.
- The runs used two temporary, uncommitted hooks:
  - `PIC_C84_AUTONAV_MS`: steps the viewer like the Right arrow, which can't be injected safely here.
  - `PIC_C84_EXPORT_DIR`: answers the folder chooser.

  Re-add them to repeat the export and viewer runs. GTK's chooser opens on Recent, and AT-SPI can't navigate it.
- The library: 11 RAW fixtures plus 50 Z 5 NEFs, seeded into the private `library.db` like the GUI harness does.
- Final round (`final.py`): main against the single pool, with and without the fixed malloc mmap threshold, 3 export repetitions each, plus print, transition, join, repeated exports and one GL-renderer comparison. Each run restarts from the snapshot library, leftover instances are killed, and a failed run is retried once. Keep the desktop awake while it runs (for example `gnome-session-inhibit --inhibit idle`): with a blanked screen GTK draws nothing, and the driver never finds the Edit button.
- `shim/shim.c`: an `LD_PRELOAD` tracer for large `malloc`/`mmap`/`munmap` calls with their callers. It showed the main-thread mappings in slider pauses come from GTK's Vulkan renderer.
