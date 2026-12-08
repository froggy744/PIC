# Issue 290: gallery navigation stall investigation

Captured on 2026-12-08 with the 4TBP NFS library, using `PICASA_TRACE=1`, `PIC_STARTUP_TRACE=1` and `RUST_BACKTRACE=full` on commit `3c723263`.

## What happened

The user reported a freeze while testing PIC. The process was still alive when inspected. One folder-navigation request logged `search_close_prepare` for folder 436, photo 50834, followed 35,207 ms later by `search_close_ready` with `revealed=false`. An earlier request completed in 2,837 ms with `revealed=true`.

A debugger snapshot taken during the reported stall placed the GTK main thread in `Gallery::select_photo` (`src/grid/selection.rs`), called by the folder-navigation timeout (`src/window/layout.rs`). That function walks the selection model looking for a photo ID. The timeout runs every 25 ms and may retry up to 800 times (`open_in_folder_should_stop` in `src/window/navigation.rs`). Repeated model searches on the main thread are a plausible cause of the stall, especially when the target is absent, but a single stack sample does not establish how much of the 35 seconds was spent searching or why the target was not revealed.

Later debugger snapshots found the GTK main loop waiting for events. No panic or crash appeared in the captured trace. The user's earlier crash and the DNG linearization panic reported in issue 290 are not explained by this capture; do not treat the navigation finding as a confirmed cause of either.

## Evidence

- Local trace: `reports/freeze-2026-12-08/pic-freeze-trace.log` (lines 10919, 12722, 23722 and 33341 contain the navigation markers).
- First thread capture: `reports/freeze-2026-12-08/pic-freeze-stacks.txt` (main thread at line 637).
- Later captures: `reports/freeze-2026-12-08/pic-freeze-main-2.txt` and `reports/freeze-2026-12-08/pic-freeze-stacks-2.txt`.
- These reports are gitignored local artifacts, not included in the Git commit or accessible through GitHub. They contain local photo paths and diagnostic details.

The scan also logged empty originals and previously failed thumbnail decodes. Some reported files were independently checked on NFS and were empty or lacked a JPEG signature. The capture does not show that those errors caused the navigation stall.

## Next investigation

Measure or instrument the navigation retries and model size, determine why photo 50834 was not revealed, and reproduce the stall on a representative library. If repeated lookup is confirmed as the bottleneck, use a photo-ID lookup kept consistent with model changes and stop retrying when a completed model cannot contain the target. Verify correct selection after refresh, sorting and filtering, as well as responsiveness. Capture a separate crash backtrace if the process terminates.
