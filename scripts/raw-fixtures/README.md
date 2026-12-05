# RAW fixtures and golden baseline (candidate 45, issue #282)

Committed here: the fixture manifest (`fixtures.json`: file, source URL, licence, sha256), the download script, and gate A1's inputs and recorded hashes. **No RAW photo is committed.**

On a new computer:

1. Run `scripts/raw-fixtures/fetch.py`. Public CC0 files from raw.pixls.us go into `~/.local/share/pic-raw-fixtures` (or `$PIC_RAW_FIXTURES`).
2. Copy the four private Nikon photos (owner's own; sources in `fixtures.json`) into that folder's `private/`, then rerun `fetch.py`. It reports each file as `ok`, `MISSING` or `SHA256 MISMATCH`.
3. Run gate A1:
   ```
   PIC_RAW_FIXTURES=$HOME/.local/share/pic-raw-fixtures cargo test --locked -- --ignored --test-threads=1 raw_renders_match_the_recorded_baseline
   ```

`golden.tsv` was recorded on 2026-12-05 at commit `73327dbc`, before any engine change. **Never re-record it to make a failing test pass.** A difference means the change altered pixels: stop and investigate. Only an owner-approved, deliberate change to Legacy1 output may be re-recorded (`PIC_RAW_GOLDEN_RECORD=1`), in a commit of its own that says why.
