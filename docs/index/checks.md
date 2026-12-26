# Checks: tests, traces, CI, traps

Commands and rules are in `AGENTS.md`; the variables are in `docs/development/TRACING.md`. This page is what to know when choosing a check.

## Which check

- Pure decision modules have inline table tests: `cargo test --locked <module>::tests -- --test-threads=1`.
- Display tests are `#[ignore]`d. `gtk::init()` works on one thread per process, so run each by name in its own process, with the Xvfb command in `scripts/README-gui-tests.md`.
- Widget ownership: `scripts/check-presentation-owners.sh` (no build).
- Fails on `main` already: "Known check failures" in `docs/architecture/STATUS.md`.
- Interaction scripts on a private Xvfb display: `scripts/front-surface-checks/run.sh`, `scripts/library-switch-checks/run.sh`, `scripts/browse-scope-checks/`.
- UI changes: also check compact mode, keyboard, scrolling, window resize and each gallery layout the change touches. A small GTK repro does not replace the real app.

## Measuring scrolling

- `PIC_SCROLL_FRAME_TRACE`: per-frame `interval_ms`, layout, `window=WxH` and scroll `value` after each paint. Cheap; use it for honest frame-rate numbers.
- `PIC_SCROLL_TRACE`: wheel/touchpad input routing.
- `PIC_THUMBNAIL_TRACE_URI=<substring>`: per-thumbnail pipeline stages; `/` matches everything and is useful to count decodes.
- `PIC_HONEYCOMB_MASK_TRACE`, `PICASA_TRACE_SCROLL_STACKS`.
- `PIC_SCROLL_BENCH=folder|photos` (+ optional `PIC_SCROLL_BENCH_RATE=<notches/s>`, default 12): scripted wheel scroll of the Folder view or All Photos on the live app (it waits up to 2 minutes for that view to be on screen) through the real wheel glide (cold, warm, cold2 phases marked `PIC_SCROLL_BENCH phase=`), then closes the window. Combine with `PIC_SCROLL_FRAME_TRACE=1`. Run it once with the pointer resting on the photos and once without, because pointer effects only show with a pointer over the window.
- `PIC_HONEYCOMB_RENDER_MODE=live|gsk` (Honeycomb render path).
- **Measuring scroll performance:** `PICASA_TRACE` prints per tile bind/assign and itself inflates frame times; it once made zoom steps look like 70-120 ms that were 21-32 ms without it. Use `PIC_SCROLL_FRAME_TRACE` alone, or Sysprof: `sysprof-cli --gtk --use-trace-fd --no-perf <file>.syscap -- ./target/debug/pic-rs` records GTK's per-frame phase marks (update, layout, Validate CSS, snapshot, render, presentation). Stop the capture with SIGINT to `sysprof-cli`. The `.syscap` MARK frames can be read with a small script: 256-byte header, 24-byte frame headers, type 10 = mark.

## CI path filters

Read the `paths:` of a workflow for the exact list. Never trigger one.

| Workflow | Watches | Runs |
|---|---|---|
| `presentation-owners-check.yml` | every `src/**/*.rs`, the script | the owner guard |
| `editor-quality.yml` | `src/edit/**`, `window/operation_progress.rs` | `edit::` tests, GPU parity (`gtk_gl_area_*`) |
| `selection-infobar-check.yml` | `infobar.rs`, `grid/selection.rs`, `window/build.rs`, `css/base.css` | full suite, InfoBar display test |
| `compact-sidebar-check.yml` | `window/layout.rs`, `sidebar_presentation.rs`, `sidebar_widgets.rs`, `build.rs`, `settings.rs`, sidebar CSS | static guards, `tests/compact_sidebar_x11_drag.py` |
| `nef-quality-harness.yml` | `thumbnail.rs`, `thumbnail/{viewer,raw_quality}.rs`, `develop.rs`, `develop/**` | RAW and NEF cache tests |
| `scrapbook-skin-check.yml` | `themes/scrapbook/**`, theme, Home and metadata panel files | theme tests |
| `screensaver-check.yml` | `screensaver.rs`, `screensaver/**`, `main.rs`, `window/toolbar.rs` | `screensaver::` |
| `collage-sidebar-check.yml` | `collage/editor.rs` | `collage::`, resize display test |
| `gpu-packaging-validation.yml`, `appimage-release.yml` | manual; release and packaging scripts | packaging |

## Traps

- **`include!` files share one flat module.** `grid/view.rs` is part of `grid`, not `grid::view`. The root files are `db.rs`, `grid.rs`, `lightbox.rs`, `thumbnail.rs`, `window.rs`, `window/build.rs` and `edit/editor.rs`. A name must be unique across the whole group.
- **Not compiled:** `src/db/migration.rs` and `src/thumbnail/texture.rs` are in Git but no file declares them. Edits there do nothing.
- **Work that ends later and then writes to the library:** the user may have switched library meanwhile, and ids repeat between libraries. Keep `db::connection_path` from the start and compare it at the end; write to that library, or drop the result. Examples: `record_erased` (`window/photo_actions.rs`), `register_elsewhere` (`window/local_import.rs`), Locate in `window/build.rs`.
- **A handler inside a dialog holds the dialog weakly** (`dialog.downgrade()`): a strong clone in a child's handler keeps the closed dialog, and all it shows, in memory until PIC quits. Test it like `a_closed_print_dialog_frees_its_page_images` (`window/print.rs`).
- **Search, do not read through:** `window/build.rs`, `edit/editor.rs`, `edit/live_gpu.rs`, `window/photo_actions.rs`.
- **An installed Flatpak PIC shares the application ID.** While it runs, `cargo run` hands over to it and exits without output. Run `pgrep -af pic-rs` first.
