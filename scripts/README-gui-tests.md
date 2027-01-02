# PIC isolated GUI regression harness

Run the complete X11 GUI regression suite from the repository root:

```sh
scripts/test-gui.sh
```

The script presents a numbered menu. Choose the full suite or a focused run ending after Startup, Library and ratings, Import, Gallery and viewer, Editing and collage, or Screensaver. Choose Complete Wayland desktop suite to run all 41 UI cases on the Fedora Wayland desktop, followed by the native Fedora Wayland/Vulkan real-photo smoke. To skip the menu, set `PIC_GUI_SUITE` to `all`, `startup`, `library`, `import`, `viewer`, `editing`, `screensaver`, `native`, or `wayland`.

The harness always creates a fresh Xvfb display, wraps the app in a private D-Bus session, and uses temporary `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, and generated photos under `reports/gui-tests/<run-id>/`. It never opens the host library database or uses original photos. Screenshots and application/window-manager/Xvfb diagnostics are saved in that run directory; `latest-report.md` is refreshed after every run.

The full suite requires an X11 window manager so it can validate the fullscreen screensaver. Openbox is discovered automatically and starts only on the harness's Xvfb display with fresh config/data directories. `PIC_GUI_WM_BIN` can select another EWMH-compatible X11 window manager. If no window manager is available, the run is reported BLOCKED. Set `PIC_GUI_REQUIRE_WM=0` only for basic smoke exploration; that run cannot complete fullscreen coverage. No live desktop display is used.

## Fedora

```sh
sudo dnf install xorg-x11-server-Xvfb xdotool ImageMagick dbus-daemon python3-pillow openbox wmctrl
```

## Ubuntu

```sh
sudo apt install xvfb xdotool imagemagick dbus-daemon python3-pil openbox wmctrl
```

The preflight checks `Xvfb`, `xdotool`, ImageMagick `import` and `identify`, `dbus-run-session`, Python 3, Pillow, and the window manager/`wmctrl` needed for fullscreen verification. Missing dependencies generate a BLOCKED report and print the matching package guidance. Release mode is built automatically if `target/release/pic-rs` is absent.

To run with a specific Xvfb or window-manager executable:

```sh
XVFB_BIN=/path/to/Xvfb PIC_GUI_WM_BIN=/path/to/openbox PIC_GUI_REQUIRE_WM=1 scripts/test-gui.sh
```

Test artifacts are intentionally retained. Remove a run directory manually only after reviewing its contents.

The import checkpoint also closes and relaunches PIC, then verifies that the imported catalogue rows and generated gallery remain available. Search, album/favourite workflows, malformed-file handling, accessibility, and multiple display sizes are not yet exercised by this harness.

## Automated native Fedora Wayland/Vulkan smoke test

Choose **8) Complete suite** from the menu, or run it directly:

```sh
PIC_GUI_SUITE=wayland scripts/test-gui.sh
```

This runs all 41 interactive cases on the current Wayland desktop using its XWayland display, followed by the automated native Wayland/Vulkan smoke below. The UI suite covers gallery, filtering, ratings, import, viewer, editing and Undo/Redo, collage, layout controls, and screensaver. The native stage launches PIC with GTK's Wayland backend and checks Vulkan initialization, real-photo import, lightbox zoom, and persistence. Each stage has its own report and the combined run writes `reports/gui-tests/latest-wayland-report.md`.

To run only the native Wayland checks, choose **9) Wayland/Vulkan native smoke only** or run:

```sh
PIC_GUI_SUITE=native scripts/test-gui.sh
```

This separate suite runs the native UI checks automatically in the current Wayland desktop and requests GTK's Vulkan renderer. AT-SPI drives PIC's GTK controls, and a private `ydotoold` socket sends keyboard shortcuts. It imports real photos through PIC's folder chooser, opens a photo in the lightbox, activates 1:1, closes the viewer, restarts PIC, and verifies that the photo rows remain. No terminal answers or manual clicks are required.

By default, the suite imports `/mnt/steam/Wickus`. To test another real photo folder, set `PIC_GUI_NATIVE_PHOTO_DIR`:

```sh
PIC_GUI_NATIVE_PHOTO_DIR="$HOME/Pictures" PIC_GUI_SUITE=native scripts/test-gui.sh
```

The test gives PIC temporary HOME/config/data/cache directories and a temporary database. It reads the chosen photo folder and does not modify the normal PIC library. Before launch it checks that another PIC instance does not own the desktop application bus name; if PIC is already running, the test reports BLOCKED rather than risk using the normal library. Reports and diagnostics are written to `reports/gui-tests/native-<run-id>/`, and `latest-native-report.md` is updated. Screenshot capture is not required; the report records AT-SPI state and GTK transition logs as evidence.

The native suite requires an active Fedora Wayland session, Vulkan-capable GTK 4, `vulkaninfo`, `lspci`, `pkg-config`, Python 3 with `pyatspi`, and `ydotool` plus `ydotoold` with access to `/dev/uinput`. Install `python3-pyatspi` and `ydotool` if they are missing. The script builds `target/release/pic-rs` if needed. For an existing binary, set `PIC_GUI_APP=/path/to/pic-rs`. If Vulkan or automated Wayland input is unavailable, the report is BLOCKED and includes system diagnostics, application logs, and harness output. Test artifacts are retained for inspection.

## AppImage host check (packaged AppImage on this host)

`scripts/appimage-host-check.sh [--release] [--backend x11|wayland|all] [--network-root URI]... FILE.AppImage` runs a packaged AppImage the way only a real host can show, without touching the real library, desktop or display:

- the **bundle rules** (`scripts/check-appimage.sh`; pass `--release` for an AppImage built by the release workflow);
- per backend, in a private D-Bus session and HOME: **x11** under Xvfb, **wayland** natively under headless `mutter --no-x11` (no Xwayland to fall back to);
- a library with one local root on a FUSE drive image (`fuse2fs`, no root needed) and an unreachable NFS share (`192.0.2.1`, RFC 5737): cold start offline (shares are never assumed online before their probe), the dead share reported unreachable from startup (`root_probe`), a drive mounted during startup (right after the first folder read) online with no later mount event, unmount offline, remount online, each from PIC's `PICASA_TRACE` lines;
- GTK main-loop lag while mounting (round trips of `org.gtk.Actions.List`, answered on the GTK thread; fails above 250 ms);
- no GLib/GIO warnings (the libmount bug showed as `Error creating IO channel for /proc/self/mountinfo`);
- on Wayland: GTK's default renderer on a `GdkWaylandToplevel` and its GPU, and the OpenGL renderer through EGL (PIC's editor needs GL).

`--network-root URI` adds a live NFS/SMB share that must come online. Needs `mutter`, `xvfb-run`, `dbus-run-session`, `fuse2fs` (e2fsprogs), Python with PIL and gi. Report in `reports/appimage-host-check/<time>/report.md`, logs per backend beside it. Run it on the newest distro you have against the AppImage you are about to publish: the Ubuntu release runner cannot show what breaks on newer hosts.

## Front-surface interaction checks

`scripts/front-surface-checks/run.sh` starts PIC with `cargo run` (debug build) on its own private Xvfb, D-Bus and AT-SPI bus, against a copy of the newest harness run's temporary library, and checks that the zoom slider, Space, 1:1, Escape and sort reach the surface in front (gallery, viewer, editor, date overview). It judges from `PICASA_TRACE` route lines, the slider's range, value and tooltip, and screenshots, and prints one PASS/FAIL line per check. Run a harness suite once first so a library exists. To compare with another tree, set `PIC_CHECK_REPO` to a worktree of it (the build shares this repository's `target/`). Output: `reports/front-surface-checks/<time>/`.

## Ignored Rust tests (display, OpenGL, real photos)

Inline tests that need a display, OpenGL, real photos or hardware are `#[ignore]`d with a reason string. Run one by name, one per process:

```sh
xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo cargo test --locked <name> -- --ignored --test-threads=1
```

Running several at the same time: give each its own number with `xvfb-run -n <number>` in place of `-a`, which can hand two runs the same display.

- Keep the screen size: Xvfb defaults to 640×480, below the 1050 px sidebar breakpoint, so window tests start with a collapsed sidebar and fail misleadingly.
- Keep `-u WAYLAND_DISPLAY GDK_BACKEND=x11`: on a Wayland session GTK otherwise ignores Xvfb and opens the test windows on the real desktop.
- `selected_photos_drag_onto_an_album_and_clicks_still_work` moves the pointer with `xdotool`: add `PIC_PRIVATE_DISPLAY=1` to the `env` above, and never set it on the real desktop. `scripts/test-wayland-drag.sh TEST-BINARY [TEST-NAME]` runs it (or the named drag test) on native Wayland, in a headless Mutter with its own D-Bus.
- Real-photo tests need `PIC_TEST_EDIT_REFERENCE=/path/to/original`.
- `tests/compact_sidebar_x11_drag.py` is a standalone Python X11 drag repro; run it under Xvfb only.

### Interactive screenshot

The screenshot test starts a private D-Bus session and simulates a portal
that replies before the method returns. Give it fresh directories for the
library, Pictures and GTK settings. Run it alone from the repository root.

```sh
shot_dir=$(mktemp -d) || exit 1
env PIC_SCREENSHOT_TEST_DIR="$shot_dir" XDG_CONFIG_HOME="$shot_dir/config" \
    XDG_DATA_HOME="$shot_dir/data" XDG_CACHE_HOME="$shot_dir/cache" \
    xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo cargo test --locked interactive_screenshot_window -- --ignored --test-threads=1
```

For a real Fedora GNOME Wayland check, use a test library and open
**More photo actions > Take Screenshot...**. Try Now and the 3, 5 and 10 second
timers. Confirm PIC disappears before the desktop picker opens, and stays with
**Include PIC** ticked. Try screen,
window and area selection, then Escape. Check that cancellation restores PIC
silently and that success opens the captured PNG with Draw active. Check the
dimensions on a scaled display, then close the editor and verify one library
entry after a watched-folder refresh. Repeat with the AppImage and check the
camera icon and the pinned action under **Customise toolbar**.
