# PIC patch for rawler 0.8.0

This is the crates.io 0.8.0 source with its camera and lens data and LGPL-2.1
license. The registry package checksum is
`51cb9d46a5b34946878eb236d1180adec0806eee260738ce299517b083a232e8`.
The upstream test fixture corpus under `data/testdata` is omitted.

The PIC changes are confined to `src/pixarray.rs`, `src/imgop/develop.rs`,
`apply_linearization` in `src/decoders/mod.rs`,
`RawSource::new_on_demand` and `read_range` in `src/rawsource.rs`,
`preview_jpeg` in `src/decoders/{mod,arw,cr2,cr3,raf,rw2}.rs`
and one line in `src/decoders/nef.rs`.
The extra entry point lets full-size Nikon scene development consume the
owned RGB buffer when applying rawler's default crop. Standard rawler
callers keep the upstream allocating path. The consuming path retains the
original vector capacity until the caller drops the result.
`develop_intermediate_owned` also takes the RAW itself, so its photosites are
not copied twice before the demosaic (about 0.1 s for 24 MP).

When updating rawler, check whether upstream provides an equivalent owned
crop. Otherwise reapply these two changes and run PIC's
`owned_rgb_crop_reuses_storage_and_matches_allocating_crop` and
`owned_nef_crop_matches_allocating_crop_pixel_for_pixel` tests. The second
test requires `PIC_TEST_RAW` and `--ignored`.

`src/decoders/nef.rs` reports Nikon High Efficiency and High Efficiency★
compression as `RawlerError::Unsupported` instead of `DecoderFailed`
("possibly corrupt"), so PIC can tell an unsupported codec from a damaged
file (issue #282, candidate 44). Reapply on update unless upstream does the
same, then run PIC's `raw_source` tests (the real-file one needs
`PIC_TEST_RAW` set to an HE/HE★ NEF and `--ignored`).

`src/decoders/mod.rs` builds the DNG LinearizationTable lookup over the
whole `u16` range (`bits.max(16)`) so a decoded sample above
`BitsPerSample` maps to the table's last entry, as the DNG SDK does,
instead of panicking with an out-of-bounds index (issue #290). Reapply on
update unless upstream does the same, then run rawler's
`linearization_tests` (`cargo test --manifest-path
third-party/rawler/Cargo.toml --lib linearization_tests` with a scratch
`CARGO_TARGET_DIR`; delete the `Cargo.lock` it creates there).

`src/rawsource.rs` adds `RawSource::new_on_demand`, which maps a file without
loading it. `RawSource::new` reads the whole file, and a scan only wants a
RAW's size. Reapply on update unless upstream offers the same.

`Decoder::preview_jpeg` (default: none) returns the camera's JPEG that
`preview_image` decodes, undecoded, so PIC can decode it at thumbnail size;
`RawSource::read_range` copies it from a file opened with `new_on_demand`.
Reapply on update unless upstream offers the same, then run PIC's
`raw_thumbnails_match_the_largest_camera_jpeg` (ignored, real files).
