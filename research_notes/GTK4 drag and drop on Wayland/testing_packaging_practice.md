# GTK4 drag and drop on Wayland: testing, packaging and practice

Compiled 2026-12-20. Method: source trees were cloned and read, nothing was run. No compositor was started and no pointer tool was used, so every "works" below means "the code or a project's own test does this", not "reproduced here".
Versions read: Mutter 50.6 and GNOME Shell 50.6 (tags, Oct 2026), GTK 4.22.5 (tag, Sep 2026), Nautilus main a471b1b (2026-12-19), gtk4-rs main eb8bd1c (2026-12-15, 0.12.0-alpha), KWin main d38cc4f (2026-12-20), Weston main 13ee732 (2026-12-17), Sway main c7aa14e (2026-12-20), wlrctl c6bc608 (2026-09-02), xdg-desktop-portal main 383383e (2026-12-18), libei a9bf31d (2026-07-30), WayDriver 0.3.10 (2026-07-03).

## How can real pointer drags be automated on native Wayland in isolation?

### Takeaway
Use headless Mutter in a private D-Bus session and private `XDG_RUNTIME_DIR`, driven through `org.gnome.Mutter.RemoteDesktop`. It supports press, move and release; GTK's own suite does a complete drag and drop this way; and headless Mutter opens no hardware input. The safety condition is the private bus: the same D-Bus interface exists in the developer's real GNOME session.

### Comparison

| Option | Press / move / release across a drag | Isolated from real session | Setup effort |
|---|---|---|---|
| `mutter --headless` + Mutter RemoteDesktop D-Bus | Yes. Proven with a GTK4 DragSource and DropTarget in GTK's own test | Yes, if bus and runtime dir are private | Low to medium. PipeWire + WirePlumber are started in GTK's script |
| `gnome-shell --headless` + same D-Bus | Same Mutter code (inference) | Same condition | Medium. Full shell brings overview, animations, services |
| WayDriver (Rust crate over headless Mutter) | Yes, `drag_to`, with its own end-to-end drop test | Yes, creates its own bus and runtime dir | Low to medium. Young, single-author project |
| libei via Mutter `ConnectToEIS` | Yes by protocol; no drag example found | Same as the Mutter it connects to | High. No ready CLI; needs an ei client |
| Headless Sway + virtual pointer | Protocol yes; `wlrctl` no; `swaymsg` press/release yes (deprecated) | Yes when forced to the headless backend | Medium |
| Headless Weston | Only with Weston's internal test plugin | Yes | High; not intended for outside use |
| KWin `--virtual` | Yes in KWin's own C++ test; for outside clients via EIS or fake input | Yes, with private bus | High |
| `ydotool` | Yes (`0x40` down, `0x80` up) | **No. It drives the real pointer** | Low, but unsuitable |
| dogtail + gnome-ponytail-daemon | Yes, has drag helpers | Only if run in a separate session | Medium to high |

### Cited Findings

**Headless Mutter + RemoteDesktop (recommended)**
- GTK 4.22.5 has a complete DnD test, `dnd_tests()`: press at (100,100), wait, move to (120,150), expect `drag-begin`, open a second window with a `GtkDropTarget`, release, expect the dropped value `'abc'` — [headless-input-tests.py](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/testsuite/headless/headless-input-tests.py)
- Its launcher gives the exact setup — [run-headless-input-tests.sh](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/testsuite/headless/run-headless-input-tests.sh). Condensed:
  ```sh
  export GTK_A11Y=none
  dbus-run-session sh <<EOF
  export XDG_RUNTIME_DIR="$(mktemp -p $(pwd) -d xdg-runtime-XXXXXX)"
  pipewire & sleep 2
  wireplumber & sleep 2
  mutter --headless --virtual-monitor 1024x768 --no-x11 --wayland-display gtk-test2 & sleep 2
  export WAYLAND_DISPLAY=gtk-test2 GDK_BACKEND=wayland
  python3 headless-input-tests.py
  EOF
  ```
- The client sequence (same Python file) is: `RemoteDesktop.CreateSession()`; `ScreenCast.CreateSession({'remote-desktop-session-id': SessionId})`; `RecordMonitor('Meta-0', {})` to get a stream path; `session.Start()`; then `NotifyPointerMotionAbsolute(stream, x, y)` and `NotifyPointerButton(0x110, True/False)` — [headless-input-tests.py](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/testsuite/headless/headless-input-tests.py)
- Timing details that test encodes: send one dummy key press and a pointer move first to "work around lack of initial devices"; wait about 1 s after mapping or "pointer coords will be off"; wait 150 ms after the press because of `MIN_TIME_TO_DND`; maximise the window so window coordinates equal global ones — [headless-input-tests.py](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/testsuite/headless/headless-input-tests.py)
- `MIN_TIME_TO_DND` is 100 ms: `GtkDragSource` starts only when the threshold is passed AND that timer has expired — [gtkdragsource.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdragsource.c). Default threshold is 8 px — [gtksettings.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtksettings.c)
- The interface has button, relative and absolute motion, axis, touch down/motion/up, keyboard, and `ConnectToEIS` — [org.gnome.Mutter.RemoteDesktop.xml](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/data/dbus-interfaces/org.gnome.Mutter.RemoteDesktop.xml)
- Isolation evidence: in headless mode Mutter creates its seat as `meta-headless-seat0` with the flag `META_SEAT_NATIVE_FLAG_NO_LIBINPUT`, so it does not read physical devices — [meta-backend-native.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/src/backends/native/meta-backend-native.c)
- Options in 50.6 include `--headless`, `--virtual-monitor WxH[@R]`, `--wayland-display`, `--no-x11` — [meta-context-main.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/src/core/meta-context-main.c). GTK CI also uses the wrapper form `dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1024x768 -- <command>` — [run-tests.sh](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/.gitlab-ci/run-tests.sh)
- `gnome-shell` 50.6 is also run with `--headless` in its own tests — [tests/meson.build](https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/50.6/tests/meson.build)

**WayDriver (Rust)**
- Starts headless Mutter, a private D-Bus and PipeWire per session, finds widgets through AT-SPI, and sends real Wayland input. Mutter is the only backend. Announced 2026-04-28, no replies before auto-close — [GNOME Discourse](https://discourse.gnome.org/t/waydriver-playwright-style-functional-testing-for-gtk-apps/34836)
- 0.3.10, 2026-07-03, Apache-2.0. `cargo add waydriver waydriver-compositor-mutter waydriver-input-mutter waydriver-capture-mutter` — [docs.rs](https://docs.rs/crate/waydriver/latest)
- `drag_to` warms the pointer onto the source, presses, waits 60 ms, makes 3 interpolated moves with 60 ms pauses, then releases. Comments say GTK's DragSource "won't begin a drag from a bare warp onto the centre" and back-to-back synthetic events can coalesce — [locator.rs](https://github.com/BohdanTkachenko/waydriver/blob/main/crates/waydriver/src/locator.rs)
- Its e2e test drags a GTK4 source to a target and waits for a "dropped" line — [e2e.rs](https://github.com/BohdanTkachenko/waydriver/blob/main/crates/waydriver-e2e/tests/e2e.rs)
- Plain `click()` uses the AT-SPI action, not pointer input; `hover` and `drag_to` use real pointer events — [AGENTS.md](https://github.com/BohdanTkachenko/waydriver/blob/main/AGENTS.md)

**libei / libeis**
- libei is the client library, libeis the server side inside the compositor, and liboeffis helps talk to the XDG RemoteDesktop portal. Intended for xdotool/XTEST-like emulation. The compositor can filter or discard events — [libei README](https://gitlab.freedesktop.org/libinput/libei/-/blob/main/README.md)
- Its bundled tools are demo clients, demo servers and debug tools; no general xdotool-like command is in the tree — [libei/tools](https://gitlab.freedesktop.org/libinput/libei/-/tree/main/tools)
- Mutter hands out an EIS file descriptor through `ConnectToEIS` on a RemoteDesktop session — [RemoteDesktop.xml](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/data/dbus-interfaces/org.gnome.Mutter.RemoteDesktop.xml)

**Weston**
- The headless backend runs in memory — [weston.man](https://gitlab.freedesktop.org/wayland/weston/-/blob/main/man/weston.man)
- `weston_test` has `move_pointer` and `send_button`, but says these "should never ever be used outside of running weston's tests" and that the module "should never be installed" — [weston-test.xml](https://gitlab.freedesktop.org/wayland/weston/-/blob/main/protocol/weston-test.xml)

**Sway / wlroots**
- wlroots selects backends with `WLR_BACKENDS` (`headless` is valid) and `WLR_HEADLESS_OUTPUTS` — [env_vars.md](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/docs/env_vars.md)
- The virtual pointer protocol has separate motion, absolute motion and button press/release requests — [wlr-virtual-pointer XML](https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/blob/master/unstable/wlr-virtual-pointer-unstable-v1.xml). Sway implements it — [input-manager.c](https://github.com/swaywm/sway/blob/master/sway/input/input-manager.c)
- `wlrctl pointer` offers only `click`, `move`, `scroll`; `click` sends press then release at once, so **wlrctl cannot hold a button for a drag** — [pointer.c](https://git.sr.ht/~brocellous/wlrctl/tree/master/item/pointer.c)
- Sway can do it itself: `seat <seat> cursor set <x> <y>`, `cursor press button1`, `cursor move <dx> <dy>`, `cursor release button1`. The move/set form is marked deprecated in favour of the virtual-pointer protocol — [sway-input.5](https://github.com/swaywm/sway/blob/master/sway/sway-input.5.scd)

**KWin**
- `--virtual` renders to a virtual framebuffer, with `--width`, `--height`, `--socket` — [main_wayland.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/main_wayland.cpp)
- KWin tests pointer, subsurface and touch drags in C++ from inside the test harness — [dnd_test.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/autotests/integration/dnd_test.cpp)
- It exposes `connectToEIS` on session-bus object `/org/kde/KWin/EIS/RemoteDesktop` — [eisbackend.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/plugins/eis/eisbackend.cpp)

**ydotool**
- Works by creating a kernel uinput device through `ydotoold`, which needs `/dev/uinput`, usually root — [README](https://github.com/ReimuNotMoe/ydotool/blob/master/README.md). Button codes can be split: `0x40` down, `0x80` up — [tool_click.c](https://github.com/ReimuNotMoe/ydotool/blob/master/Client/tool_click.c)

**dogtail / ponytail / qecore**
- `gnome-ponytail-daemon` bridges dogtail to Mutter's screen-cast and remote-desktop APIs, using `RecordWindow` so coordinates are window-relative. On GNOME 41+ it needs Shell introspection, enabled through `global.context.unsafe_mode = true` — [README](https://gitlab.gnome.org/ofourdan/gnome-ponytail-daemon/-/blob/master/README.md)
- dogtail has `press`, `release`, `drag`, `drag_node_to_node`, `drag_with_trajectory` (single window only on Wayland) and `drag_with_trajectory_global` (between windows, coordinates must be estimated); relative motion is unavailable on Wayland — [rawinput.py](https://gitlab.com/dogtail/dogtail/-/blob/master/dogtail/rawinput.py)
- `qecore-headless` is misleadingly named: "the name is historical"; it configures, starts and can stop GDM sessions — [qecore README](https://gitlab.com/dogtail/qecore/-/blob/master/README.md)

### Inferences
- The largest safety risk is bus choice, not the compositor. `org.gnome.Mutter.RemoteDesktop` is also offered by the real session, so a script run on the normal session bus would move the developer's pointer. A test should refuse to run unless `DBUS_SESSION_BUS_ADDRESS` and `XDG_RUNTIME_DIR` are the ones it created.
- `ydotool` would not reach a headless Mutter at all (no libinput there) and would reach the real session. It should be ruled out.
- A plain `mutter` is enough for an in-app drag. `gnome-shell --headless` adds cost and only matters for shell behaviour such as overview or dock targets.
- The existing xdotool script can be translated step by step: mousemove, mousedown, mousemove, mouseup map to the absolute-motion and button calls. Keep at least 100 ms after press and several intermediate moves.
- Headless Sway is a useful second opinion on a different compositor, not a replacement: users on GNOME run Mutter.
- Local fact (repository read): `scripts/appimage-host-check.sh` already starts `mutter --headless --wayland --no-x11 --virtual-monitor 1920x1080 --wayland-display <socket>` inside a private D-Bus session, so most of the compositor setup exists. It has no pointer injection. The existing "wayland" GUI suite is documented as running its 41 UI cases over XWayland on the live desktop, so it neither covers native Wayland drags nor is isolated.

### Gaps
- None of this was executed on the target machine. Whether PipeWire and WirePlumber are strictly required for pointer-only use (the stream path is needed for absolute motion) was not established; GTK's script starts both.
- WayDriver's images are Fedora 42-based; no evidence was found that it was tested against Mutter 50.
- No source was found showing a GTK4 drag driven by libei, by headless Sway, or by KWin `--virtual`.

## How do GTK itself and GNOME apps test drag and drop?

### Takeaway
GTK has one real end-to-end pointer DnD test on headless Mutter. Mutter tests the protocol with its own virtual devices. Among the apps checked, none has an automated DnD test.

### Cited Findings
- GTK's end-to-end test is the Python one above, registered as suite `headless`; it is skipped under the address sanitizer — [testsuite/headless/meson.build](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/testsuite/headless/meson.build)
- It uses a string value between two windows of one process, not files or a custom type — [headless-input-tests.py](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/testsuite/headless/headless-input-tests.py)
- GTK's other DnD programs are manual: `testdnd2.c`, `testlist3.c`, `imagednd.c` — [gtk/tests](https://gitlab.gnome.org/GNOME/gtk/-/tree/4.22.5/tests)
- Mutter's `dnd-tests.c` injects through `ClutterVirtualInputDevice` inside the compositor, covering feedback order, reused icon surface and touch DnD on one surface — [dnd-tests.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/src/tests/dnd-tests.c)
- Nautilus has display tests (files view, sidebar, window slot and others), but a search of its test directory found no "drag" or "dnd" — [nautilus/test](https://gitlab.gnome.org/GNOME/nautilus/-/tree/main/test)

### Inferences
- Accepted practice is: test app logic behind the drop handler directly, and keep one or two real-gesture tests. There is no established GNOME app pattern to copy; GTK's script is the best model.

### Gaps
- Only Nautilus's test directory was searched. Loupe, Music and others were read for their drag code, not their tests.

## What differs for Flatpak and AppImage?

### Takeaway
A drag inside one app process does not depend on packaging for its data: GTK hands the value over directly. Packaging matters for files dropped from other apps (Flatpak, through the file transfer portal) and for which GDK backend runs (AppImage, where a common packaging script forces X11).

### Cited Findings

**In-app drags**
- For a local drag, `gdk_drop_read_value_async` takes the value straight from the source's content provider and falls back to a stream only if that type is unsupported — [gdkdrop.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/gdkdrop.c)
- On Wayland GTK always offers a private local-DnD MIME type as well as any serialisable ones — [gdkdrag-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrag-wayland.c)

**File transfer portal**
- Toolkits should use `application/vnd.portal.filetransfer`. The data is a key from `StartTransfer`; the receiver calls `RetrieveFiles`. Files are exported through the document portal as needed, and access does not last across sessions. `writable` defaults to false, `autostop` to true — [FileTransfer.xml](https://github.com/flatpak/xdg-desktop-portal/blob/main/data/org.freedesktop.portal.FileTransfer.xml)
- An unsandboxed receiver gets the original paths unchanged; for a sandboxed one, files are added to the document store only "as needed by app" — [file-transfer.c](https://github.com/flatpak/xdg-desktop-portal/blob/main/document-portal/file-transfer.c)
- GTK4 does this automatically for `GFile` and `GdkFileList`, in both directions, and also accepts an older mistaken type `application/vnd.portal.files` from GTK 4.6-era Flatpaks — [filetransferportal.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/filetransferportal.c)
- GTK registers this only if portals should be used and `org.freedesktop.portal.Documents` already has an owner on the bus; it does not auto-start it — [filetransferportal.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/filetransferportal.c)
- Outside a sandbox GTK also uses portals when they are activatable on the bus. `GDK_DEBUG=portals` / `no-portals` force it — [gdk.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/gdk.c), [running.md](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/docs/reference/gtk/running.md)
- Amberol (Rust) treats an empty `FileList` as "Unable to access dropped files" and shows a toast — [window.rs](https://gitlab.gnome.org/World/amberol/-/blob/main/src/window.rs)
- Flatpak guidance: Wayland-capable apps use `--socket=wayland` with `--socket=fallback-x11`; limit static filesystem access — [Flatpak docs](https://docs.flatpak.org/en/latest/sandbox-permissions.html)

**AppImage and backend choice**
- GDK tries Wayland before X11 on Linux by default — [gdkdisplaymanager.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/gdkdisplaymanager.c). `GDK_BACKEND` takes an ordered list, `*` means the rest — [running.md](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/docs/reference/gtk/running.md)
- `linuxdeploy-plugin-gtk` writes `export GDK_BACKEND=x11 # Crash with Wayland backend on Wayland` into the AppImage hook — [linuxdeploy-plugin-gtk.sh](https://github.com/linuxdeploy/linuxdeploy-plugin-gtk/blob/master/linuxdeploy-plugin-gtk.sh)
- GTK has deprecated its X11 backend — [GTK NEWS](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/NEWS)
- With XWayland, the compositor translates between X11 and Wayland drags; Mutter has a dedicated implementation — [meta-xwayland-dnd.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/src/wayland/meta-xwayland-dnd.c)

**Open GTK bugs that depend on the GTK or backend shipped**
- #8594 (2026-12-03, open): GTK 4.24.2 on Wayland segfaults when something is dragged in from another process; reported on Arch with Sway — [issue](https://gitlab.gnome.org/GNOME/gtk/-/issues/8594)
- #8573 (2026-11-24, open): Wayland send handlers do not set the pipe non-blocking, which can freeze the UI for payloads over 64 KiB (checked by the reporter in 4.24.1; labelled LLM Assisted) — [issue](https://gitlab.gnome.org/GNOME/gtk/-/issues/8573)
- #8201 (2026-05-12, open): on X11 with GTK 4.18.5 under KDE, a file drop never emits `drop`; the same build works on Wayland — [issue](https://gitlab.gnome.org/GNOME/gtk/-/issues/8201)
- #8143 (2026-04-15, open): after many cancelled drags `drag-cancel` may not be emitted — [issue](https://gitlab.gnome.org/GNOME/gtk/-/issues/8143)

### Inferences
- The three package kinds can run different GTK versions: native packages use the distribution's, Flatpak its runtime's, AppImage the bundled one. A drag bug can therefore be real in one package only. Reports should record GTK version and GDK backend.
- A selection-to-album test needs to run once natively. Testing it again per package adds little; a smoke test of external file drop is what differs, mainly for Flatpak.
- In a bare `dbus-run-session`, `org.freedesktop.portal.Documents` probably has no owner, so a headless file-drop test would exercise `text/uri-list`, not the portal path. That test cannot prove the Flatpak case.
- With `--filesystem=host`, most dropped files should keep their real path because the portal exports only as needed. Files outside that grant would arrive as document-portal paths that do not last across sessions, so a photo library should not store them as permanent locations.
- Local fact (repository read): the Flatpak build passes `--socket=wayland`, `--socket=fallback-x11` and `--filesystem=host`. A search of the scripts found no line forcing `GDK_BACKEND` in the AppImage, so GDK's default (Wayland first) should apply. The built AppImage was not inspected.

### Gaps
- Whether #8594 affects GTK 4.22.5 was not established. Only the reporter's version is known.
- No authoritative AppImage documentation on drag and drop was found.

## How do established GTK4 apps separate dragging a selection from a selection box, and what feedback do they give?

### Takeaway
The rule is where the press lands: on an item means drag, on empty space means selection box. Nautilus enforces this by switching the selection box off while an item is pressed, because GTK's own arbitration has an open bug. The GNOME HIG has almost nothing on drag and drop.

### Cited Findings

**The conflict in GTK**
- GTK's built-in selection box starts as soon as the pointer passes the drag threshold, with no minimum time, and claims the sequence — [gtklistbase.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtklistbase.c). `GtkDragSource` also needs 100 ms — [gtkdragsource.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdragsource.c)
- #5670, open since 2023-03-16: "Rubberband selection starting instead of drag and drop if mouse starts moving too soon" — [issue](https://gitlab.gnome.org/GNOME/gtk/-/issues/5670)

**Nautilus**
- On item press it disables the selection box and re-enables it on release or stop. Its comment calls this "a temporary workaround" and cites #5670 — [nautilus-list-base.c](https://gitlab.gnome.org/GNOME/nautilus/-/blob/main/src/nautilus-list-base.c)
- The drag source sits on each cell. In `prepare` it selects the pressed item if it was not selected, claims the sequence, and builds a `GdkFileList` from the whole selection. So pressing an unselected item drags that item alone — same file
- A press on empty space clears the selection unless Ctrl or Shift is held — same file
- Drag icon: up to 4 stacked thumbnails at 64 px — [nautilus-dnd.c](https://gitlab.gnome.org/GNOME/nautilus/-/blob/main/src/nautilus-dnd.c) — with a count badge when more than one item is dragged — [nautilus-ui-utilities.c](https://gitlab.gnome.org/GNOME/nautilus/-/blob/main/src/nautilus-ui-utilities.c)
- Sidebar: rows that cannot take the drop are updated during the drag, the target row is highlighted, and hovering opens a location after a delay (not Trash or Starred) — [nautilus-sidebar.c](https://gitlab.gnome.org/GNOME/nautilus/-/blob/main/src/nautilus-sidebar.c)

**Other apps**
- Loupe (Rust): drags only when the image is not scrollable and the input is not a touchscreen; otherwise it denies the sequence so scrolling works. The icon is a thumbnail with rounded corners and shadow — [image_view.rs](https://gitlab.gnome.org/GNOME/loupe/-/blob/main/src/widgets/image_view.rs)
- GNOME Music: the dragged song row itself is the icon, with the hotspot where it was grabbed — [songwidget.py](https://gitlab.gnome.org/GNOME/gnome-music/-/blob/main/gnomemusic/widgets/songwidget.py)
- Fotema (Rust photo app): no drag source or drop target was found in its source — [repository](https://github.com/blissd/fotema)

**Toolkit feedback and HIG**
- GTK sets the drop-active state on the accepting widget, styled with `:drop(active)` — [gtkdroptargetasync.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdroptargetasync.c)
- `GtkDropControllerMotion` is the documented tool for UI changes during a drag such as scrolling or expanding — [GTK DnD docs](https://docs.gtk.org/gtk4/drag-and-drop.html). GTK list widgets autoscroll while a drag is over them — [gtklistbase.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtklistbase.c)
- HIG: Esc should cancel a pointer operation in progress, "for example, while dragging and dropping a file or drawing a shape" — [Pointer & touch](https://developer.gnome.org/hig/guidelines/pointer-touch.html)
- HIG: every action should also be possible by keyboard, and drag-and-drop "may require more thought" — [Keyboard](https://developer.gnome.org/hig/guidelines/keyboard.html)
- A search of the HIG source (2026-06-20) for "drag" found no dedicated page and nothing on drag icons, count badges, drop highlights or selection boxes. The only other hits were drag handles for reorderable lists and dragging windows by the header bar — [hig-www](https://gitlab.gnome.org/Teams/Design/hig-www)

### Inferences
- A test should include a fast press-and-move (under 100 ms) as well as a slow one. The fast one is where a selection box can win by mistake; a test with generous pauses would never see it.
- Useful minimum cases: drag from a selected photo drops the whole selection; drag from empty space draws a box and drops nothing; Esc cancels; after a cancelled drag a normal click still works.
- HIG's keyboard rule implies an "Add to album" menu or shortcut should exist beside the drag.
- Local fact (repository read): the app's drag starts only from an already selected photo, claims the press in the capture phase, and uses a thumbnail plus count as icon. That avoids #5670 by design, but differs from Nautilus, where an unselected item can be dragged directly.

### Gaps
- Comments on #5670 could not be read (API needs login), so any maintainer plan is unknown.
- No GNOME design document explaining Nautilus's choices was found.

## What known pitfalls apply to gtk4-rs?

### Takeaway
For in-app drags, use a `#[derive(glib::Boxed)]` type and set the drop target to that exact type. Most reported trouble comes from type mismatch or from writing a custom `ContentProvider` subclass.

### Cited Findings
- Issue #1442 (open, 2023): a `BoxedAnyObject` struct could not be received. The reporter's working solution was a `glib::Boxed` type with `ContentProvider::for_value(&x.to_value())` and `DropTarget::set_types(&[T::static_type()])`. A maintainer said `BoxedAnyObject` should also work if `set_types` names it — [#1442](https://github.com/gtk-rs/gtk4-rs/issues/1442)
- Issue #1671 (closed, 2024-04): a custom `ContentProvider` without its own `value()` segfaulted when dropped on a widget in the same process; the reporter confirmed PR #1672 fixes it — [#1671](https://github.com/gtk-rs/gtk4-rs/issues/1671)
- `DropTarget::new(glib::Type::BOOL, …).formats()` crashed in early versions; closed 2022-02-07 — [#872](https://github.com/gtk-rs/gtk4-rs/issues/872)
- `DropTarget::value_as::<T>()` panics if the value has another type — [drop_target.rs](https://github.com/gtk-rs/gtk4-rs/blob/main/gtk4/src/drop_target.rs)
- `FileList::from_array` needs feature `v4_8`; `files()` does not — [file_list.rs](https://github.com/gtk-rs/gtk4-rs/blob/main/gdk4/src/auto/file_list.rs)
- `connect_prepare` returns `Option<ContentProvider>`; `None` means no drag starts — [drag_source.rs](https://github.com/gtk-rs/gtk4-rs/blob/main/gtk4/src/auto/drag_source.rs), [gtkdragsource.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdragsource.c)
- `GtkDropTarget` accepts by GType from the drop's formats, and delivers data only once fully transferred; `GtkDropTargetAsync` is for custom handling — [gtkdroptarget.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdroptarget.c), [GTK DnD docs](https://docs.gtk.org/gtk4/drag-and-drop.html)

### Inferences
- A custom boxed type has no registered serialiser, so it works only inside one process. That suits selection-to-album. Dragging photos out to a file manager would need a second provider with a `FileList`, joined with `ContentProvider::new_union`.
- Because an in-app drop never serialises, a passing in-app test says nothing about dropping files from another app.
- `DropTarget::value()` can be empty during hover for external drops, since data arrives late. Use `value.get::<T>()` with error handling rather than `value_as`.
- Local fact (repository read): the app uses `PhotoDrag(Vec<i64>)` deriving `glib::Boxed` and `DropTarget::new(PhotoDrag::static_type(), COPY)`, with gtk4 0.10.3. This is the pattern that worked in #1442.

### Gaps
- Issues were found by searching titles and text for DropTarget, DragSource, ContentProvider and FileList on GitHub; gtk-rs discussions and chat were not searched.
- Bindings were read from main (0.12.0-alpha), not from 0.10.3. The calls named exist on main; small differences in 0.10 are possible.
