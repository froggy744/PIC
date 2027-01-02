# PIC — Development Rules for Coding Agents

PIC is a native Linux photo manager/editor (Rust, GTK4 `v4_12` + libadwaita `v1_5`, SQLite via `rusqlite` bundled, RAW via `rawler`). Single binary crate `pic-rs`, edition 2021, no workspace. AppImage/Flatpak distribution.

Engineering priorities, in order: photographic image quality, responsiveness on large libraries, non-destructive editing (edits are stored as `EditRecipe` recipes applied at display/export time; originals are never modified or deleted), and CPU/GPU visual parity. Follow native GTK4/libadwaita conventions and preserve working features. **Never assume a feature, dependency, or GPU path exists — inspect the code.**

All facts below were verified from `Cargo.toml`, `build.rs`, `.cargo/config.toml`, `.github/workflows/`, and `scripts/`.

## Build & run

- Linker is forced to `clang` + **mold** by `.cargo/config.toml`; builds fail without both installed.
- `build.rs` **requires** `libsmbclient-dev` and `libnfs-dev` (it `pkg_config::probe`s them and panics otherwise). `turbojpeg` additionally needs `cmake` and `nasm`. Full dependency list: the `apt-get install` step in `.github/workflows/`.
- `build.rs` compiles `native/private_smb.c` + `native/private_nfs.c` into a static lib linked with `-Wl,--exclude-libs,ALL` so static TurboJPEG symbols cannot override GTK's shared JPEG ABI. Do not "fix" this by exporting those symbols; `scripts/check-appimage.sh` (rules in `scripts/appimage-bundle-rules`, run by `appimage-release.yml`) fails on exactly that regression (`jpeg_*` symbols) and enforces a GLIBC ceiling (≤ 2.39).
- `build.rs` stages `themes/` and `images/` into the profile dir (`target/debug`) after every build; the app resolves these relative to the working directory (`resolve_runtime_dir` in `src/css/mod.rs`), so **always run from the repository root**.
- `dev` profile is already tuned (`opt-level=1` for the crate, `opt-level=3` for all dependencies). Do not add ad-hoc optimization flags.

## Commands

- Compile check: `cargo check` (CI uses `cargo check --locked`).
- Full test suite: `cargo test --locked -- --test-threads=1`. `--test-threads=1` is **mandatory**: the inline unit tests share GTK/GLib globals.
- Single module: `cargo test --locked edit::render::tests -- --test-threads=1`.
- Single test: `cargo test --locked -- --test-threads=1 <exact_test_name>`.
- Format check: `cargo fmt --all -- --check` (17 older files differ; known). Never run `cargo fmt` without `--check`: it rewrites those too. Format only your own files: `rustfmt --edition 2021 --config skip_children=true <files>`.
- Manual GUI run: `cargo run` from the repo root.
- Presentation-owner guard: `scripts/check-presentation-owners.sh` (no build needed; `--self-test` proves its rules). Run it after changing sidebar, Properties, InfoBar, front-surface, zoom slider or window session (`src/window/session_state.rs`) wiring.

## Testing quirks

- All Rust tests are inline `#[cfg(test)]` modules in `src/`.
- Running an `#[ignore]`d test (display, OpenGL, real photos, hardware): use the exact Xvfb command in `scripts/README-gui-tests.md`, "Ignored Rust tests"; its flags prevent misleading failures and windows on the real desktop.
- Full GUI regression harness: `scripts/test-gui.sh` (see `scripts/README-gui-tests.md`). Private Xvfb display, private D-Bus, temporary `HOME`/`XDG_*` — it never touches your real library. Select a suite via `PIC_GUI_SUITE=all|startup|library|import|viewer|editing|screensaver|native|wayland`. Artifacts land in `reports/gui-tests/` (gitignored). Full-screen coverage needs an EWMH window manager (openbox), otherwise the run reports BLOCKED.
- Before chasing a failure or warning, check "Known check failures" in `docs/architecture/STATUS.md`; anything listed there is known and left alone.

## CI

Workflows in `.github/workflows/` are path-scoped: each runs `cargo check --locked` plus targeted tests when its `paths:` filter matches. Read those filters to see what a change triggers. Inspect a workflow's inline scripts before running any of them locally; some build real GTK windows.

## Tracing & diagnostics

Opt-in environment variables read at runtime. Never remove them. `PICASA_TRACE` is the master switch for diagnosing slowness; the full list is in `docs/development/TRACING.md`.

## Architecture

- Single entrypoint `src/main.rs` declaring every module; feature areas are directories under `src/`, mapped in `AUDIT-INDEX.md`.
- **Decision and adapter pairs:** in `src/window/`, `x.rs` is a pure module that decides (table tests, no GTK) and `x_widgets.rs` is its one GTK adapter, the only writer of those widgets. Put a new rule in the pure module.
- Module layout is mixed and **intentional**: `db`, `grid`, `lightbox`, `thumbnail` use `<name>.rs` + sibling `<name>/` directory; `edit` and `collage` use `<name>/mod.rs`. Match the style you are already in; never convert one style to the other.
- **`edit::render::render_decoded` (`src/edit/render.rs`; `apply_recipe` is its short form for tests) is the single rendering chokepoint.** Thumbnails, lightbox, main viewer, export, print, collage, and filter preview tiles all flow through it, so an edit appears identically everywhere. The editor's live preview deliberately skips the overlay step and draws on a canvas layer. Add rendering here, not in a caller.
- **The viewer at Fit never waits for a RAW develop when the camera JPEG is large enough**: the wheel and arrow keys wait for the photo. An edited RAW shows its camera JPEG in the colours of the small stored develop (`src/thumbnail/recolour.rs`), so it is very close to Edit, not pixel-identical. Do not put the develop back at Fit, and do not store larger pictures per edited RAW (owner, 2026-12-28).
- **A RAW's camera JPEG never gets the RAW stage of its edit** (Exposure, Warmth, Tint, negative Highlights): use `EditRecipe::display_stage()` on any stand-in, or it turns white.
- **`db::album_membership` (`src/db/albums.rs`) is the single album membership predicate.** Manual albums read `album_photos`; Smart Albums (`albums.rules` JSON, `filters::AlbumRules`) reuse the metadata filter predicate. Every album photo or count query goes through it. Smart Albums are read-only photo sources: list destinations with `db::manual_albums`. See `docs/metadata-filters.md`.
- Exports write a new file and rebuild orientation-normalised EXIF with an sRGB ICC profile; a source ICC profile is never copied verbatim.
- Export runs on plain `std::thread`s, so `render_for_export` intentionally accepts only plain Rust values and rejects GTK objects (`PhotoObject` is neither `Send` nor `Sync`).
- Runtime themes are discovered folders under `themes/<id>/` (docs: `docs/THEMES.md`); platform typography lives outside the theme folders.
- Packaging entry point: `./scripts/PIC-build-linux-one-script.sh local` (add `--appimage-only` or `--flatpak-only`). Only run when packaging is actually the task.
- `.deb`/`.rpm`/Arch packages: follow `docs/build/linux.md`, ".deb, .rpm and Arch packages".
- Automatic package test: `./scripts/test-native-packages.sh --packages dist/vX.Y.Z-packages --distro ubuntu` (throwaway container, temporary `HOME`; omit `--distro` for all three; screenshots in `reports/package-tests/`).
- ARM64 `.deb`: to connect to the owner's M1 Mac and its Debian 13 VM, install a build there or test it, follow `docs/build/arm64-vm-test.md`.
- Trying the `.deb` by hand on Ubuntu 24.04: use the owner's `pic-ubuntu` toolbox, from the repo root. It shares the real home folder, so PIC there can open the **real library**: close any other PIC first, and agents must not start it without the owner's OK.
  - Create it if missing: `toolbox create --distro ubuntu --release 24.04 pic-ubuntu`
  - Install: `toolbox run -c pic-ubuntu sudo apt-get update`, then `toolbox run -c pic-ubuntu sudo apt-get install -y ./dist/vX.Y.Z-packages/pic-rs_X.Y.Z-1_amd64.deb`
  - Only for v1.0.9 and older packages, which do not ask for these themselves, once per new toolbox: `toolbox run -c pic-ubuntu sudo apt-get install -y gsettings-desktop-schemas libegl1 libgles2`. Without `libegl1`, GTK prints `libEGL not available` and OpenGL cannot be used; with `libegl1` but no `libgles2`, PIC does not start (`Couldn't open libGLESv2.so.2`). Without the schemas, restoring the sidebar on Wayland prints `attempt to allocate AdwBin ... with width -2147482283`; that is the missing package, not a PIC bug (see "Open follow-ups" in `docs/architecture/STATUS.md`).
  - Update: close PIC, then run the two Install commands with the new `.deb`; it replaces the installed version, so do not uninstall first. The new version number must be higher. Check what is installed: `toolbox run -c pic-ubuntu dpkg-query -W pic-rs`
  - The `.deb` must be made from an AppImage built on Ubuntu 24.04 (glibc 2.39 or older). One made from a Fedora-built AppImage (packaged with `--allow-new-glibc`) does not install here. Check first: `toolbox run -c pic-ubuntu dpkg-deb -f ./path/to/file.deb Depends` must not ask for a `libc6` newer than 2.39.
  - Between releases, make that `.deb` with `scripts/build-ubuntu-deb.sh --version X.Y.Z` (builds the last commit in a throwaway Ubuntu 24.04 container; only when packaging is the task). A release uses the GitHub-built AppImage.
  - Start: `toolbox run -c pic-ubuntu pic-rs`
  - Uninstall: `toolbox run -c pic-ubuntu sudo apt-get remove -y pic-rs`

## Working rules

- Before editing: `git status --short --branch`, then read the relevant code. Fix root causes, not symptoms. Stay strictly within the requested scope; no unrelated refactoring, cleanup, or new dependencies.
- Many source files have CRLF or mixed per-line endings. Edit in a way that keeps each line's ending (the Edit tool does; a plain Python read/write converts the whole file to LF).
- **NEVER run or trigger GitHub Actions**: do not dispatch, re-run or watch workflow runs (`gh workflow run`, `gh run rerun`, `gh run watch`, `workflow_dispatch`, `act`, etc.). A push also triggers workflows, so every commit you push (including merge commits; the pushed head commit decides) must contain `[skip ci]` in its message. Run the equivalent `cargo` checks locally instead.
- **Releases:** only when the owner asks for one by name. Follow "Making a release" in `docs/architecture/STATUS.md` step by step. Its AppImage build is the one exception to the GitHub Actions rule above: dispatch it, watch it, and cancel the duplicate that publishing starts.
- Never modify, revert, or discard another agent's uncommitted changes without explicit approval. Do not switch branches, commit, merge, push, rebase, or reset without explicit authorisation.
- **NEVER delete the `marketing/video-style` branch**, local or on GitHub, even though it is merged into `main` (owner, 2026-12-21).
- Prefer `cargo check` for compile verification. Run targeted tests only; run the full suite at most once per task and only when justified. Never run test loops or benchmarks without approval. Report pre-existing failures/warnings instead of investigating them.
- **Use `cargo run` to try a change** (owner, asked repeatedly): once `cargo check` passes, start `cargo run` from the repo root so the owner can try it at once, instead of building something else first. Write the tests with the change, but build and run them once, after the owner's try and before committing.
- Do not run `cargo build`/`--release`, packaging scripts, or clean rebuilds unless explicitly requested. Do not launch multiple PIC instances.
- Never claim visual parity, export fidelity, or GPU correctness from a successful compile or GUI launch alone — use the smallest targeted test that verifies the behaviour.
- Report concisely: what changed, how it was verified, and the state of the branch/uncommitted changes. Then stop.

## Finding code and docs

Before investigating or changing a feature, look it up in `AUDIT-INDEX.md` (short: one row per feature, with the file to start in). Then read that area's map in `docs/index/` for the neighbouring files, rules and tests. To find a word in all of them: `grep -rn "<word>" AUDIT-INDEX.md docs/index`. The source wins over the index. A change that adds, renames or deletes a `src/` file updates its row in the same change.

| I need... | Read |
|---|---|
| Where a feature lives | `AUDIT-INDEX.md` |
| What a domain term means | `GLOSSARY.md` |
| Which check to run, CI filters, traps | `docs/index/checks.md` |
| Open bugs, parked and proposed refactors, known test failures, release steps | `docs/architecture/STATUS.md` |
| Why something was built this way | `docs/architecture/STATUS-completed.md`: over 2,000 lines, so `grep -n` the candidate number or topic and read only that section |
| Trace variables | `docs/development/TRACING.md` |
| Themes and CSS | `docs/THEMES.md` |
| GUI and display tests | `scripts/README-gui-tests.md` |

Read `STATUS.md` before proposing or continuing a candidate (a refactor that deepens a module) or fixing a listed bug, and update it when a candidate starts or merges or a bug is fixed.
