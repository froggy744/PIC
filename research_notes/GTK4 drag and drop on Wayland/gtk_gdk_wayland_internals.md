# GTK4/GDK drag and drop on Wayland: internals, known bugs, differences from X11

Method: read the GTK 4.22.5 release source, git history up to `main` of 2026-12-18, Mutter 50.0 to 50.6 and `main`, KWin/wlroots/sway master, the Wayland core protocol XML, and the GNOME issue tracker. **Nothing was run.** "Inference" sections are code reading, not observed behaviour. Target machine checked locally: gtk4 4.22.5-3.fc44, mutter 50.6-2.fc44, GNOME session.

Source shorthand used in links: GTK at tag 4.22.5, Mutter at tag 50.0 unless stated.

## 1. How does gdk/wayland implement drags, which serial is needed, and can an early claim or a late start break it?

### Takeaway
GDK calls `wl_data_device.start_drag` with the serial of the last button press. Claiming the press in GTK does not touch that serial, and waiting for the threshold is the normal path. The real hazard is a release that reaches the compositor before `start_drag`: Mutter then ignores the request silently, and GTK believes the drag is still running (open GTK bug).

### Cited Findings
**Start**
- `_gdk_wayland_surface_drag_begin` creates the `wl_data_source`, offers mime types, calls `set_actions`, records the drag on the seat (`gdk_wayland_seat_set_drag`), then `wl_data_device_start_drag(..., _gdk_wayland_seat_get_implicit_grab_serial(seat, device, NULL))`. It always returns a drag; it has no way to learn that the request was refused. — [gdkdrag-wayland.c 4.22.5](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrag-wayland.c)
- For a mouse the serial is `pointer_info.press_serial`, written only on a button *press* in the pointer button handler; touch uses `touch_down_serial`, tablets their own `press_serial`. No gesture state is consulted. — [gdkseat-wayland.c 4.22.5](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkseat-wayland.c)
- Protocol: "the client must have an active implicit grab that matches the serial". It does not say what happens if not. — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- The serial lookup for tablets and touch was fixed in 4.13.4 (so stable 4.14); commit 0c19ef6c2c "Fixes serial lookups for DnD, for other devices than pointers (e.g. tablets, or touch)". 4.12.5 still passes NULL, which falls back to the mouse serial. — [commit 0c19ef6c2c](https://gitlab.gnome.org/GNOME/gtk/-/commit/0c19ef6c2c)

**What compositors do with a bad or late serial**
- Mutter checks the serial *and* that a button is still pressed (`require_pressed = TRUE`); on failure `data_device_start_drag` just `return`s, with no `cancelled` event. Same in 50.0 and in current `main`. — [Mutter 50.0 data-device](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.0/src/wayland/meta-wayland-data-device.c), [pointer grab check](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.0/src/wayland/meta-wayland-pointer.c), [Mutter main](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/wayland/meta-wayland-data-device.c)
- KWin calls `source->dndCancelled()` in that case. — [KWin input.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/input.cpp)
- Sway destroys the source ("Ignoring start_drag request: could not validate pointer or touch serial"). — [sway seat.c](https://github.com/swaywm/sway/blob/master/sway/input/seat.c)
- wlroots requires `button_count == 1`, so a drag with a second mouse button held is refused. — [wlr_seat_pointer.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/types/seat/wlr_seat_pointer.c)
- This is GTK issue #8143 ("After many cancelled drags, drag-cancel is not emitted"), **open**. The reporter found it "is caused by the mouse button getting released before the drag starts" and that it is "almost impossible to reproduce on fast/modern hardware". X11 and Win32 have a sibling race just *after* the start. — [#8143](https://gitlab.gnome.org/GNOME/gtk/-/issues/8143)
- MR !9950 "GdkDrag: fix some DnD race conditions" proposes cancelling from an idle when no button is down. Its change is **not in 4.22.5, nor in `main` as of 2026-12-18**. Reviewers noted it cannot cover the case where the release event has not reached GTK yet, and a GTK/Mutter developer suggested compositors should send `cancelled`. — [!9950](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/9950)

**GtkDragSource and gestures (same on every backend)**
- A drag starts on a motion update only when the threshold is passed *and* 100 ms (`MIN_TIME_TO_DND`) have elapsed since the press. Present in 4.12.5 through `main`. — [gtkdragsource.c 4.22.5](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdragsource.c)
- `drag_begin` order: `prepare`, `gdk_drag_begin`, `gtk_widget_reset_controllers(widget)`, `drag-begin`, default icon if none. — same file
- `GtkGestureClick` past the drag threshold only emits `stopped`; on button release it still emits `released` unless the sequence was denied. After a reset, a release with no tracked press emits `unpaired-release`. — [gtkgestureclick.c 4.22.5](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkgestureclick.c)

**Offer, actions, finish**
- Target side: `status()` sends `wl_data_offer.set_actions` then `accept`. `finish(action)` with a non-zero action sends both again and then `wl_data_offer.finish`; with no action it only destroys the offer. — [gdkdrop-wayland.c 4.22.5](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrop-wayland.c)
- Protocol: for v3+ objects, `accept` and `set_actions` decide the final result; if nothing is accepted the source gets `cancelled`. `finish` after a NULL accept or without an action is a protocol error. — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- If a drop was performed and the offer is then destroyed without `finish`, Mutter cancels the source. — [Mutter data-offer](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.0/src/wayland/meta-wayland-data-offer.c)
- Every Wayland cancel arrives in GTK as `GDK_DRAG_CANCEL_ERROR`; X11 distinguishes e.g. `NO_TARGET`. Success emits `dnd-finished`. — [gdkdrag-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrag-wayland.c), [gdkdrag-x11.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/x11/gdkdrag-x11.c)
- During a Wayland drag the client gets `wl_data_device` events *instead of* pointer events; wheel scrolling during a drag is impossible. Closed, "needs serious wayland protocol work". — [#7725](https://gitlab.gnome.org/GNOME/gtk/-/issues/7725)

### Inferences
- **Early claim + later start is safe.** The serial comes from GDK seat state, and the grouped drag source shares the claim. Nothing Wayland-specific here.
- **Silently refused drag: consequences for this design (GNOME).** `drag-begin` runs, then neither `drag-end` nor `drag-cancel`. The app has no handlers for them, so nothing visibly sticks. But `seat->drag` stays set until a later in-app drag completes. `data_device_enter` passes `seat->drag` to every new drop, so a *file dragged in from a file manager* would meanwhile look like a local photo drag: the window's FileList `accept` would refuse it, and dropping it on an album would deliver the **old photo ids**. Rare, but it is a wrong-data outcome, not just a cosmetic one.
- **Detection idea (untested):** in that refused case the button release still reaches GTK, and since the click gesture was reset it should arrive as `unpaired-release`. After a successful start the compositor consumes the release. So: keep the `gdk::Drag` from `drag-begin`, clear it in `drag-end`/`drag-cancel`, and if `unpaired-release` fires while it is still held, call `drag.drop_done(false)` (public; on Wayland it clears `seat->drag`). Bindings exist: `DragExt::drop_done` in gdk4 0.10.3, `connect_unpaired_release` in gtk4 0.10.3. Emitting the drag's `cancel` signal instead would also run GtkDragSource's own cleanup.
- **Flick shorter than 100 ms:** no drag starts on any platform, and `released` fires, so the current code treats the flick as a click and selects only that photo. If unwanted, clear the held press in the gesture's `stopped` handler (check the double-click path, which reuses it) or test the distance in `released`.

### Gaps
- Whether GTK receives the release as `unpaired-release` in the refused case is not tested.
- GitLab did not expose the formal open/closed state of !9950; "unmerged" rests on the code in `main`.

## 2. How are in-process custom GTypes carried? Does `contains_type` work in `accept`? Is an offer with no mime types rejected?

### Takeaway
They work. GTK always offers a private mime type, recognises its own drag, merges the source's GTypes into the drop's formats, and reads the value directly from the content provider. No serializer, mime type or pipe is needed.

### Cited Findings
- The source always offers `application/x-gtk-local-dnd` first, then any serializable mime types. So the Wayland offer is never empty, even for an unserializable GType. — [gdkdrag-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrag-wayland.c), [gdkdrop-wayland.h](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrop-wayland.h)
- The receiving side skips this "magic" type when building formats, and creates the drop with `seat->drag`. — [gdkseat-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkseat-wayland.c)
- Setting the `drag` property on a `GdkDrop` adds `gdk_drag_get_formats(drag)` (including GTypes) to the drop's formats, before any event is emitted. — [gdkdrop.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/gdkdrop.c)
- For a local drag, `accept` is always sent with the private mime type. — [gdkdrop-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrop-wayland.c)
- `GtkDropTarget` calls `gdk_content_provider_get_value` on the local drag, synchronously, so `drop` fires in the same dispatch. — [gtkdroptarget.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdroptarget.c)
- The default `accept` checks that actions intersect and that a GType matches; connecting a handler to `accept` takes part in the same signal. — same file
- Mutter does not inspect an empty type list (only a FIXME) and does not check that the accepted mime type was offered. — [Mutter data-device](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.0/src/wayland/meta-wayland-data-device.c), [data-offer](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.0/src/wayland/meta-wayland-data-offer.c)

### Inferences
- `drop.formats().contains_type(CustomType)` in the window-level `accept` works for local Wayland drags, as on X11. The exception is the stale-drag case in section 1, where it returns true for foreign drags as well.
- Other applications see only the private mime type, cannot read anything useful, and should refuse. Dropping there ends as a cancel.
- Issue #8573 (blocking write for payloads above 64 KiB) does not affect this design: no pipe is used.

### Gaps
- None significant.

## 3. Does "first motion returns no action" exist on Wayland? What happens on a quick flick and drop?

### Takeaway
Yes, the cause is shared GTK code, not X11. But on Wayland the empty first answer is normally spent at the drag's origin, not on the target. A different race remains: the target's acceptance must reach the compositor before the button release does, otherwise the drop is cancelled.

### Cited Findings
- `gdk_drop_emit_enter_event` ignores its x/y arguments and creates `GDK_DRAG_ENTER` at **(0, 0)**. Same in 4.12.5, 4.22.5 and `main`. — [gdkdrop.c 4.22.5](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/gdkdrop.c), [4.12.5](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.12.5/gdk/gdkdrop.c)
- GTK picks the widget at that position. If no drop target there sets a status, `gtk_drop_end_event` sends `gdk_drop_status(drop, 0, 0)`. — [gtkmain.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkmain.c), [gtkdrop.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdrop.c)
- X11: the first `XdndPosition` on a surface is turned into that enter event, and only later ones into motion. — [gdkdrop-x11.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/x11/gdkdrop-x11.c)
- Wayland: `wl_data_device.enter` gives the same (0, 0) enter event; `motion` gives correct coordinates. A change of selected action also triggers an extra motion event at the real pointer position. — [gdkseat-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkseat-wayland.c)
- Mutter sends `enter` for the surface under the pointer when the grab starts (`need_initial_focus`), then `motion` for each pointer movement. — [Mutter data-device](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.0/src/wayland/meta-wayland-data-device.c)
- On release Mutter sends `drop` only if the source currently has an accepted target *and* a non-zero action; otherwise the drag is cancelled. wlroots applies the same test. — same file; [wlr_drag.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/types/data_device/wlr_drag.c)
- When the app returned no action, the Wayland `GdkDrop` resets its actions to the source's full set, so a later COPY is possible. — [gdkdrop-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrop-wayland.c)

### Inferences
- **The X11 observation is explained:** position 1 becomes enter at (0, 0), answered with 0; position 2 becomes motion, answered with COPY. A single-jump synthetic drag therefore needs at least two positions over the target.
- **Wayland, drag within one window (this design):** enter is sent at the start over the gallery. A single later jump to an album row is already a motion event and gets COPY. Crossing from another window or surface behaves like X11: enter alone is not enough, one more motion is needed.
- **Quick flick and drop on Wayland:** (a) under 100 ms: no drag. (b) released before `start_drag` arrives: refused, section 1. (c) released before GTK's reply to the last motion arrives: the compositor still holds the previous answer. Previous none -> cancelled, no `drop`, icon snaps back. Previous COPY but now over a non-album row -> `drop` is delivered at the new position; the app's handler re-checks the row and returns false, which cancels correctly. This window is about one main-loop turn, longer if the UI thread is busy.
- **How to shrink race (c):** accept broadly and decide late, i.e. return COPY everywhere in the list and refuse in `drop`. Cost: the cursor no longer shows "no drop" over invalid rows. Alternatively keep motion handlers cheap and the main thread free while dragging.
- **Auto-scroll bug, both platforms:** the tick callback moves the list and updates the highlight, but discards the returned action. With a still pointer no motion event follows, so the compositor keeps the old answer. If the last real motion was over a non-album row and scrolling brings an album under the pointer, the row is highlighted but a release is cancelled. Fix: when the row changes in the tick, call `target.current_drop()` then `drop.status(actions, preferred)` with COPY or empty (public in gdk4 0.10.3). GDK's docs allow calling it again later.
- On a maximized window (0, 0) is a real widget at the top left rather than the shadow area, so that widget may see a brief enter/leave.

### Gaps
- Not run on a live Wayland session; timing of race (c) is not measured.
- No GTK issue was found that names the (0, 0) enter coordinates as a bug.

## 4. Known issues and their status

### Takeaway
For mouse drags inside one window, 4.22.5 on Mutter 50.6 has one relevant open bug (#8143). Older versions down to the 4.12 minimum have icon, cursor, tablet, popover and KWin problems that are already fixed upstream.

### Cited Findings
"Fixed in" is the first release tag containing the commit (4.13.x shipped as 4.14, 4.21.x as 4.22).

| Problem | Status | Fixed in | Source |
|---|---|---|---|
| Release before drag start: no `drag-cancel`/`drag-end` | **Open**, includes 4.22.5 | - | [#8143](https://gitlab.gnome.org/GNOME/gtk/-/issues/8143), [!9950](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/9950) |
| Crash when dragging text/images *into* a GTK4 window from another process, with a graphics tablet plugged in (4.24.2, sway) | **Open**, reported 2026-12-03; 4.22.5 unknown | - | [#8594](https://gitlab.gnome.org/GNOME/gtk/-/issues/8594) |
| Memory corruption/crash from GtkDragSource's 100 ms timer | Fixed | 4.22.5 and 4.23.1 | [#8191](https://gitlab.gnome.org/GNOME/gtk/-/issues/8191), [backport !10188](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/10188) |
| Icon slides away on redraw, hotspot drifts (Wayland + Vulkan) | Fixed | 4.22.0 | [#8079](https://gitlab.gnome.org/GNOME/gtk/-/issues/8079), [398c1f9a45](https://gitlab.gnome.org/GNOME/gtk/-/commit/398c1f9a45) |
| Hotspot ignored with Vulkan | Fixed | 4.16.0 | [#6972](https://gitlab.gnome.org/GNOME/gtk/-/issues/6972) |
| Hotspot ignored with Wayland + GL | Fixed in Mutter; GL redraw drift fixed in GTK 4.11.1 | 2023 | [mutter#2622](https://gitlab.gnome.org/GNOME/mutter/-/issues/2622), [54e36f6b73](https://gitlab.gnome.org/GNOME/gtk/-/commit/54e36f6b73) |
| Drag cursor offset | Fixed in Mutter | 50.0 | [Mutter NEWS](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/NEWS) |
| Drag-surface leaks | Fixed | 4.18.2 | [c901a75b38](https://gitlab.gnome.org/GNOME/gtk/-/commit/c901a75b38) |
| Wrong cursor during drag (cursor-shape protocol) | Fixed in Mutter; GTK uses shapes for all DnD cursors | Mutter !4368 (2025-03-31); GTK 4.18.3 | [mutter#4010](https://gitlab.gnome.org/GNOME/mutter/-/issues/4010), [688cb5b564](https://gitlab.gnome.org/GNOME/gtk/-/commit/688cb5b564) |
| Second drag floods criticals on KWin (no `leave` after drop) | Fixed | GTK 4.20.1; KWin sends `leave` from Plasma 6.5 | [#6666](https://gitlab.gnome.org/GNOME/gtk/-/issues/6666), [!8894](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/8894) |
| GtkDropTarget `leave` missing, then emitted too often | Fixed (development-series regression) | 4.22.0 | [62dd8fc002](https://gitlab.gnome.org/GNOME/gtk/-/commit/62dd8fc002), [12c7cb825a](https://gitlab.gnome.org/GNOME/gtk/-/commit/12c7cb825a) |
| Drop coordinates wrong over popovers | Fixed for GTK4 | 4.13.4 | [988b9de210](https://gitlab.gnome.org/GNOME/gtk/-/commit/988b9de210) |
| Drag from a popover could drop on its modal parent | Fixed | 4.13.4 | [d78475372f](https://gitlab.gnome.org/GNOME/gtk/-/commit/d78475372f) |
| Tablet/touch drags used the mouse serial | Fixed | 4.13.4 | [0c19ef6c2c](https://gitlab.gnome.org/GNOME/gtk/-/commit/0c19ef6c2c) |
| Touch drag never gets a target until it leaves and re-enters the window | Fixed in Mutter ("DND data offers on touch", !5057) | Mutter 50.2 | [mutter#4791](https://gitlab.gnome.org/GNOME/mutter/-/issues/4791), [#8277](https://gitlab.gnome.org/GNOME/gtk/-/issues/8277), [Mutter NEWS](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/NEWS) |
| Tablet drags across surfaces | Fixed in Mutter (!5043) | Mutter 50.2 | [Mutter NEWS](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/NEWS) |
| DND sometimes fails with reused data sources | Fixed in Mutter (!5009) | Mutter 50.1 | [Mutter NEWS](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.6/NEWS) |
| Rubber band starts instead of a drag if the mouse moves at once | **Open** | - | [#5670](https://gitlab.gnome.org/GNOME/gtk/-/issues/5670) |
| Drag source on a GtkButton stops working after a click | **Open**, 2022, no recent confirmation | - | [#5265](https://gitlab.gnome.org/GNOME/gtk/-/issues/5265) |
| X11 only: refused drop was not reported as a cancel | Fixed in the development line, not seen in 4.22.5 | 4.23.1 | [#5890](https://gitlab.gnome.org/GNOME/gtk/-/issues/5890) |
| X11 only: bad timestamp in `XdndDrop` | Fixed | 4.24.0 | [698900e24c](https://gitlab.gnome.org/GNOME/gtk/-/commit/698900e24c) |

**Icon and cursor behaviour**
- Protocol: the icon's top-left corner starts at the pointer hotspot; later offsets move it. GTK applies `set_hotspot` as a surface offset on the next buffer. — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml), [gdkdrag-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gdk/wayland/gdkdrag-wayland.c)
- If the app sets a child on the drag icon in `drag-begin`, GtkDragSource returns early and does not apply its default (-2, -2) hotspot. — [gtkdragsource.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/gtk/gtkdragsource.c)
- Mutter picks the drag cursor itself from the current action (none -> no-drop, copy -> copy). — [Mutter data-device](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.0/src/wayland/meta-wayland-data-device.c)

### Inferences
- **Icon placement:** this design leaves the hotspot at (0, 0), so the thumbnail's top-left sits under the pointer on Wayland. It should work; it avoids every hotspot bug above. For an offset, call `drag.set_hotspot` in `drag-begin`.
- **Highlight cleanup:** GtkDropTarget emits `leave` after a drop only if the compositor sends a leave event (Mutter does; KWin before 6.5 does not). The list's `drop` handler clears its highlight itself; the heading's does not, so on Plasma before 6.5 the heading could stay highlighted. Remove the class in `drop` too.
- #5670 should not hit this design, since a press on a selected photo is claimed in the capture phase before the grid's rubber band sees it.
- The code ignores touchscreens for drags but not tablets. Tablet drags on GTK 4.12 would probably be refused (wrong serial); fine from 4.14.

### Gaps
- **Fractional scaling:** no open GTK4/Wayland issue about native drag-icon scale was found in title searches. Mutter lists an Xwayland-only fix for DND coordinates with fractional scaling (!4169). Absence of reports is not proof; check the icon by eye at 125% or 150%.
- Searches covered issue titles, so bugs with unrelated titles may be missing.
- #8594's root cause is unconfirmed; the backtrace shows a tablet pad event with a NULL surface.

## 5. What changed for drag and drop from GTK 4.12 to 4.22?

### Takeaway
No API change affects this design. The changes are fixes: 4.14 for serials and popovers, 4.16 for Vulkan icons, 4.18 for cursors, 4.20.1 for KWin, 4.22 for drop-target state and the icon drift, 4.22.5 for a crash.

### Cited Findings
- **4.14 (from 4.13.x):** device-correct serials, surface-relative coordinates, modal grabs respected for DnD events. — [GTK NEWS](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.5/NEWS). Standard cursor names (4.13.6); default cursor during motion and `dnd-move` for moves (4.14.2). — [dbee1a8160](https://gitlab.gnome.org/GNOME/gtk/-/commit/dbee1a8160), [f6c4d3731c](https://gitlab.gnome.org/GNOME/gtk/-/commit/f6c4d3731c)
- **4.16:** Vulkan became the default renderer, which exposed the hotspot bug fixed in 4.16.0 ([#6972](https://gitlab.gnome.org/GNOME/gtk/-/issues/6972)). 4.16.2 closes the pipe for malformed mime types instead of asserting ([b623b2acef](https://gitlab.gnome.org/GNOME/gtk/-/commit/b623b2acef)).
- **4.18 to 4.20:** cursor choice moved to the backends; GTK defers drag cursors to the compositor when `wl_data_device_manager` is v4 or newer (4.19.1). — [801f6090f4](https://gitlab.gnome.org/GNOME/gtk/-/commit/801f6090f4). Mutter 50 advertises v3. — [Mutter versions header](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.0/src/wayland/meta-wayland-versions.h)
- **4.20.1:** lingering drop objects cleaned up for compositors that send no `leave` (changes are in GtkDropTargetAsync, which GtkWindow uses internally). — [888bd1730c](https://gitlab.gnome.org/GNOME/gtk/-/commit/888bd1730c), [fa56255f01](https://gitlab.gnome.org/GNOME/gtk/-/commit/fa56255f01)
- **4.22 (from 4.21.4):** drop targets implement `reset` and cope with the drop vanishing inside a signal handler; enter/leave are paired. — [d10d2b640e](https://gitlab.gnome.org/GNOME/gtk/-/commit/d10d2b640e), [46321a1d86](https://gitlab.gnome.org/GNOME/gtk/-/commit/46321a1d86)
- **4.22.5 (2026-09-09):** GtkDragSource timer crash fix backported. — [9f4f00ad43](https://gitlab.gnome.org/GNOME/gtk/-/commit/9f4f00ad43)
- **After 4.22 (context):** 4.23.1 stops ungrabbing the seat at drag start on Wayland, since the compositor breaks the grab anyway. — [55d25e5fc2](https://gitlab.gnome.org/GNOME/gtk/-/commit/55d25e5fc2)

### Inferences
- **Overall verdict:** the design should work on native Wayland with a mouse. No part depends on X11.
- **Changes worth making, in order:**
  1. Send the new status from the auto-scroll tick (a real bug on both platforms).
  2. Track the active drag with `drag-end`/`drag-cancel` and end a drag that never started (GNOME, rare, wrong-data risk).
  3. Remove the heading's highlight in its `drop` handler.
  4. Optional: handle the sub-100 ms flick so it is not a click.
- **Minimum live checks on Wayland:** drag to an album and drop; hold at the list edge until it scrolls, then release without moving; release over a non-album row and drag again; drop a file from the file manager afterwards; look at the icon at fractional scale. `WAYLAND_DEBUG=1` filtered on `wl_data_` shows `start_drag`, `set_actions`, `accept`, `drop`, `finish` and `cancelled`.

### Gaps
- Distribution builds of GTK between 4.12 and 4.20 may carry backports; not checked.
