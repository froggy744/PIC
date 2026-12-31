# Wayland compositor drag-and-drop issues affecting GTK4 apps (state on 2026-12-20)

Method: facts below were read from issue-tracker APIs, NEWS files, release lists and compositor source, not from forum posts. "User report" = an unconfirmed tracker report. Nothing was tested live. Newest releases seen: Mutter 50.7 / 51.2, Plasma 6.8.4, wlroots 0.20.3, Sway 1.12, Hyprland 0.57.2, COSMIC Epoch 1.12.0, niri 26.04, labwc 0.20.3.

Quick status table (synthesis of the cited findings below; native Wayland client, mouse unless stated)

| Compositor | Drag inside one window | Files from a file manager | Ctrl/Shift choose action | Touch drag | Pen drag | Main open risk |
|---|---|---|---|---|---|---|
| Mutter 50.6 | no open bug found for ordinary mouse drags | works; a few intermittent user reports | yes | fixed 50.2 | cross-surface fixed 50.2 | blurry icon at fractional scale (fix only in 51.2); stuck "ask" after Alt+Tab |
| KWin 6.8 | no open bug found | Dolphin to non-Qt apps: open confirmed report | yes in KWin; Dolphin itself has an open bug | supported | since 6.5.0 | Dolphin as source |
| Sway 1.12 / wlroots 0.20 | no open bug found for a plain drag; popup cases open | works | **no** | **broken** in Sway | open wlroots issue; Sway may emulate a pointer | modifiers, touch |
| Hyprland 0.57.2 | safe if source is COPY-only | **copy-only GTK4 target rejects Nautilus files** | **no** | fixed 0.56.0 | drop fixed 0.51.0 | action negotiation; fix merged, not released |
| COSMIC 1.12 | open "drag ignored" report | open GTK4 report | **no** | works, icon in wrong place | not supported by Smithay | youngest implementation, most open reports |

## 1. Which reported bugs affect drags inside a single client window?

### Takeaway
On current GNOME and KDE, ordinary same-window mouse drags have no open blocking bug that I found. The remaining risk is Smithay compositors (COSMIC, niri), drags that start in popups, and drag-icon appearance.

### Cited Findings

**GNOME / Mutter**
- FIXED 50.1 and 49.6: drops failed intermittently, or the target app was disconnected with "premature finish request". Mutter skipped sending the action on a new offer if it equalled the previous offer's action. — [MR 5009](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5009), [issue 4710](https://gitlab.gnome.org/GNOME/mutter/-/issues/4710), [gnome-50 NEWS](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-50/NEWS), [gnome-49 NEWS](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-49/NEWS)
- FIXED in main 2026-04-22, milestone GNOME 50: drag icon missing if the client commits the icon surface before `start_drag`; reusing an icon surface was also broken. Reported via Qt/Dolphin. Not named in NEWS, so the exact point release is unverified. — [MR 5035](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5035), [issue 4564](https://gitlab.gnome.org/GNOME/mutter/-/issues/4564)
- FIXED 48.1: Mutter took over the drag cursor; before, the source client drew it, which failed with tablets and cursor-shape. — [MR 4368](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/4368)
- FIXED 50.0: drag cursor did not update promptly. — [MR 4947](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/4947)
- Related March 2026 "wrong icon offset in Nautilus" report: GTK 4.22 was first suspected, then a GTK/Mutter developer found demos had correct hotspots and it was moved to Nautilus, i.e. an app hotspot choice. — [GTK issue 8088](https://gitlab.gnome.org/GNOME/gtk/-/issues/8088)
- FIXED 47 (47.rc): drags that start from grabbing popups. — [MR 3937](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/3937)
- OPEN since 2022: `start_drag` silently ignored because of a serial mismatch ("nothing happens"). A Mutter developer tied it to old GTK serial handling; GTK merged "use last implicit grab serial for DnD start requests" in July 2022. — [issue 2216](https://gitlab.gnome.org/GNOME/mutter/-/issues/2216), [GTK MR 4889](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/4889)
- OPEN: subsurfaces attached to the drag icon surface are ignored. Reported for Firefox. — [issue 5207](https://gitlab.gnome.org/GNOME/mutter/-/issues/5207)
- OPEN (2026-12-01, reported on 51.1, no developer reply seen): gnome-shell use-after-free crash when a modifier changes during a Chromium-started drag; ends the session. Whether 50.x is affected is unknown. — [issue 5251](https://gitlab.gnome.org/GNOME/mutter/-/issues/5251)
- CLOSED (resolution not checked), reported on 50.5: GNOME Shell app-grid icon drops never commit. Shell-internal, not a client-window drag. — [issue 5071](https://gitlab.gnome.org/GNOME/mutter/-/issues/5071)

**KDE / KWin**
- FIXED 6.0.4: KWin sent drag-only events for clipboard offers, so GTK showed a phantom drag (stuck drop highlight) when the window regained focus. — [KDE 464196](https://bugs.kde.org/show_bug.cgi?id=464196). The matching GTK3 report is still open. — [GTK issue 5519](https://gitlab.gnome.org/GNOME/gtk/-/issues/5519)
- FIXED on the GTK side in 4.20.1: KWin does not send a drag-leave GTK expected, so every drag after the first flooded the log with GTK criticals (drops still worked). — [GTK MR 8894](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/8894), [GTK issue 6666](https://gitlab.gnome.org/GNOME/gtk/-/issues/6666), [gtk-4-20 NEWS](https://gitlab.gnome.org/GNOME/gtk/-/raw/gtk-4-20/NEWS)
- FIXED 6.5.4 (regression reported on 6.5.2): source received `action(0)` after the drop was performed, which breaks the protocol rules. — [KDE 512235](https://bugs.kde.org/show_bug.cgi?id=512235)
- FIXED 6.5.0: drags starting in a subsurface or non-xdg popup. — [KDE 508111](https://bugs.kde.org/show_bug.cgi?id=508111), [KWin MR 8022](https://invent.kde.org/plasma/kwin/-/merge_requests/8022)
- FIXED (backported to the 6.7 branch, May 2026): gap between cursor and drag icon when the zoom effect is active. — [KDE 513233](https://bugs.kde.org/show_bug.cgi?id=513233)
- OPEN, MR pending: "forbidden" cursor shown for XWayland drags that stay inside their source window, although the drop works. Only matters if the GTK app runs under X11. — [KDE 496243](https://bugs.kde.org/show_bug.cgi?id=496243), [KWin MR 10023](https://invent.kde.org/plasma/kwin/-/merge_requests/10023)

**Sway / wlroots**
- OPEN: "Drag-and-drop within reorderable TreeView within PopoverMenu does not work". — [sway 6198](https://github.com/swaywm/sway/issues/6198). OPEN MR since 2024: when a popup appears during a drag, data is lost and other windows get no enter event. — [wlroots MR 4943](https://gitlab.freedesktop.org/wlroots/wlroots/-/merge_requests/4943)
- OPEN user report (Sway 1.7): all native Wayland drags break after remapping mouse buttons with `seat - cursor press`. — [sway 7146](https://github.com/swaywm/sway/issues/7146)
- OPEN user report: `hide_cursor while-typing` interrupts drags. — [sway 7383](https://github.com/swaywm/sway/issues/7383)

**Hyprland**
- FIXED 0.48.0: file drag left mouse clicks hung. — [Hyprland 9472](https://github.com/hyprwm/Hyprland/issues/9472), [release](https://github.com/hyprwm/Hyprland/releases/tag/v0.48.0)
- OPEN in effect: drag icon snaps to its top-left corner when a client sets the hotspot once and then redraws, because Hyprland uses only the latest surface offset. The fix was auto-closed for contributor policy, not rejected on merit; users still reported it on 2026-12-04. Reproduced with Chromium, also reported for a Gecko browser. — [PR 16008](https://github.com/hyprwm/Hyprland/pull/16008)

**COSMIC / Smithay / niri**
- OPEN (2026-12-05): kitty reports `start_drag` "silently ignored" on COSMIC; confirmation arrived about 240 ms late in one working case. Kitty uses a short confirmation timeout, so part of this may be kitty's own check. — [cosmic-comp 3178](https://github.com/pop-os/cosmic-comp/issues/3178)
- OPEN: Qt Designer same-window drag drops nothing on COSMIC; works in nested Weston. — [cosmic-comp 3144](https://github.com/pop-os/cosmic-comp/issues/3144)
- OPEN: cursor reverts to a plain pointer during drags. The reporter sees the same on niri and "GNOME 51", and links a Smithay issue. — [cosmic-comp 3091](https://github.com/pop-os/cosmic-comp/issues/3091), [smithay 701](https://github.com/Smithay/smithay/issues/701)
- OPEN: on niri, drags started from popups fail since a 2025 Smithay update. The maintainer reproduced it and noted text in a gtk4-widget-factory popup cannot be dragged either. — [niri 2519](https://github.com/niri-wm/niri/issues/2519)
- FIXED (2026-04-08): releasing a drag with no agreed action left Electron apps unresponsive. — [smithay 1989](https://github.com/Smithay/smithay/pull/1989)

### Inferences
- A GTK4 drag starting from an ordinary widget in the main window avoids most known same-window bugs. Drags started from a popover or menu are the weak case on Sway, niri and older Mutter.
- Hyprland's offset bug could affect GTK4 apps whose drag icon redraws or animates mid-drag; a static icon is less exposed. I did not verify GTK4's offset traffic.

### Gaps
- No tracker report was found of "stuck until a click" for same-window GTK4 drags on current Mutter or KWin. Absence of reports is not proof.

## 2. Which bugs affect file drags from Nautilus, Dolphin and others, including XWayland?

### Takeaway
The clearest GTK4-specific failure is Hyprland: released versions (through 0.57.2) reject Nautilus files on a drop target that accepts only COPY. COSMIC has an open GTK4 drop report and Dolphin has an open confirmed report against non-Qt apps.

### Cited Findings

**Hyprland**
- BROKEN at least from 0.54.0 (reported) to 0.57.2 (source checked), FIXED only in main (merged 2026-11-13; the latest release is 2026-11-09). The compositor sends `action(MOVE)` before `enter` and never reads the target's `set_actions`. The report says dragging from Nautilus into GTK4 apps that accept only copy "silently fails", with a protocol trace, and that Mutter handles it correctly. — [issue 13578](https://github.com/hyprwm/Hyprland/issues/13578), [PR 16808](https://github.com/hyprwm/Hyprland/pull/16808), [releases](https://github.com/hyprwm/Hyprland/releases)
- Source check: the hardcoded MOVE is present in the [0.57.2 source](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/protocols/core/DataDevice.cpp) and replaced in [main](https://github.com/hyprwm/Hyprland/blob/main/src/protocols/core/DataDevice.cpp).
- Same cause suspected for "Nautilus moves instead of copies between drives; Ctrl does nothing" (0.56.2). — [discussion 16441](https://github.com/hyprwm/Hyprland/discussions/16441)
- Wayland to XWayland drags: reworked in 0.48.0. — [PR 9405 via release notes](https://github.com/hyprwm/Hyprland/releases/tag/v0.48.0)

**KDE / Dolphin**
- OPEN, CONFIRMED: Dolphin to non-Qt Wayland apps (Brave, Firefox) delivers zero MIME types, while Thunar works on the same system. Reported on Plasma 6.6.4, reproduced on 6.8.2 with Dolphin 26.08.2. Tested with browsers, not GTK4. — [KDE 519492](https://bugs.kde.org/show_bug.cgi?id=519492)
- REOPENED: similar Dolphin to Chromium/Firefox report, latest confirmation on 6.7.4; others could not reproduce. — [KDE 484018](https://bugs.kde.org/show_bug.cgi?id=484018)
- UNCONFIRMED: silent failure dragging images from SMB mounts in Dolphin 26.08.3. — [KDE 528900](https://bugs.kde.org/show_bug.cgi?id=528900)
- OPEN, X11 path: Qt/Dolphin under X11 into GTK4 fails; forcing Dolphin to Wayland works. Last confirmations found were GTK 4.12.5 and 4.14.1 (2024). — [GTK issue 4562](https://gitlab.gnome.org/GNOME/gtk/-/issues/4562)
- FIXED: one stuck-input bug with Chromium in 6.1 ([KDE 482142](https://bugs.kde.org/show_bug.cgi?id=482142)); more than one data device per seat, which broke Firefox, in 6.7.5 ([KDE 521494](https://bugs.kde.org/show_bug.cgi?id=521494)).

**GNOME / Mutter**
- FIXED 51.1: Wayland/XWayland drags broken by an atom-table mistake. Listed only in the 51 NEWS, not 50.x. — [MR 5362](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5362)
- FIXED 47 and backported to 46: X11 to Wayland drags failed. — [MR 3821](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/3821), [MR 3938](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/3938)
- FIXED 49.1 and 48.6: Ctrl-for-copy unreliable in XWayland clients. — [issue 4288](https://gitlab.gnome.org/GNOME/mutter/-/issues/4288), [MR 4650](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/4650)
- OPEN user report, needs information: Nautilus to Chrome hit and miss (GNOME 49). — [issue 4518](https://gitlab.gnome.org/GNOME/mutter/-/issues/4518)
- OPEN: holding Alt, or Alt+Tab mid-drag, sets the "ask" action and it stays stuck; GTK3 targets such as Firefox then reject or are disconnected. Fix proposed 2026-12-17, not merged. — [issue 1032](https://gitlab.gnome.org/GNOME/mutter/-/issues/1032), [MR 5544](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5544)

**COSMIC**
- OPEN: drops from COSMIC Files are seen but never completed in Constrict, described as a GTK4/libadwaita app; the same user says their first example app works on KDE and GNOME. The user suspects the missing file-transfer portal. — [cosmic-comp 3023](https://github.com/pop-os/cosmic-comp/issues/3023)
- OPEN: COSMIC Files lacks the FileTransfer portal, so path drops into sandboxed Flatpaks without file access fail. The draft fix is still work in progress. — [cosmic-files 1422](https://github.com/pop-os/cosmic-files/issues/1422), [PR 1586](https://github.com/pop-os/cosmic-files/pull/1586)
- FIXED (merged 2025-12-04): Wayland/XWayland drags, previously not implemented at all. — [PR 1797](https://github.com/pop-os/cosmic-comp/pull/1797), [cosmic-comp 634](https://github.com/pop-os/cosmic-comp/issues/634)

**Sway / wlroots**
- FIXED wlroots 0.18.2: Wayland to XWayland drags. — [MR 4928](https://gitlab.freedesktop.org/wlroots/wlroots/-/merge_requests/4928). Older Sway mixed-window reports remain open without visible closure. — [sway 8213](https://github.com/swaywm/sway/issues/8213), [sway 6389](https://github.com/swaywm/sway/issues/6389)

**GTK itself, any compositor**
- OPEN (2026-12-03, GTK 4.24.2 on Sway): GTK4 app segfaults when something is dragged in from another process. The backtrace shows a tablet-pad event with no surface; unplugging a Huion tablet stopped it. — [GTK issue 8594](https://gitlab.gnome.org/GNOME/gtk/-/issues/8594)
- OPEN: GTK's Wayland drag send handlers use blocking pipes, so payloads over 64 KiB can freeze the UI. — [GTK issue 8573](https://gitlab.gnome.org/GNOME/gtk/-/issues/8573)

### Inferences
- A GTK4 target that accepts only COPY, fed by a Nautilus-like source offering copy+move+ask, hits the Hyprland bug exactly. Accepting COPY and MOVE would likely avoid the rejection, but the negotiated action would be MOVE: the app must then never report a move as done in a way that makes the file manager delete the original. Treat this as a design question, not a verified workaround.
- For Flatpak builds, COSMIC Files drops are doubtful until the portal work lands.

### Gaps
- No report was found that tests Dolphin 26.x to a GTK4 app on Plasma 6.8.
- Whether the COSMIC GTK4 failure is the compositor, the file manager or the sandbox is unresolved.

## 3. How do fractional scaling, monitors, touch, tablets and touchpads affect drags?

### Takeaway
Fractional scaling now mostly causes blurry icons, not failed drops. Touch and pen drags are recent everywhere and still broken on Sway (touch) and unsupported in Smithay (pen).

### Cited Findings

**Fractional scaling**
- Mutter: icons blurry because no preferred scale was sent. FIXED 51.2. A pixel-grid fix landed in 51.rc. Neither is in the 50.x NEWS up to 50.7. — [MR 5439](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5439), [MR 5212](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5212), [gnome-51 NEWS](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-51/NEWS), [gnome-50 NEWS](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-50/NEWS)
- Mutter: wrong XWayland drop coordinates. FIXED 48. — [MR 4169](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/4169)
- KWin: drop coordinates with fractional scaling corrected again in 6.7.0. — [MR 9194](https://invent.kde.org/plasma/kwin/-/merge_requests/9194). XWayland dead zones above 100% fixed in 6.1. — [KDE 487859](https://bugs.kde.org/show_bug.cgi?id=487859)
- COSMIC: preview wrongly sized at 200%, OPEN since 2024. — [cosmic-epoch 1130](https://github.com/pop-os/cosmic-epoch/issues/1130)

**Multiple monitors**
- Mutter: OPEN, Nautilus to Electron/Edge fails with an external monitor; reproduced with Chromium in April 2026. No GTK4 target mentioned. — [issue 2002](https://gitlab.gnome.org/GNOME/mutter/-/issues/2002)
- KWin: intermittent cross-monitor failure at 125%, closed without a fix for lack of reply. — [KDE 502563](https://bugs.kde.org/show_bug.cgi?id=502563)
- COSMIC: icon missing with several outputs, closed May 2025. — [cosmic-comp 1078](https://github.com/pop-os/cosmic-comp/issues/1078)

**Touch**
- Mutter: touch drags got no offer until the finger left the window and came back, so same-window drops always snapped back. Found with gtk4-demo. FIXED 50.2; not listed in the 49.x NEWS. — [issue 4791](https://gitlab.gnome.org/GNOME/mutter/-/issues/4791), [MR 5057](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5057)
- Sway: OPEN, touch drags "never work": the icon follows the finger but targets get nothing. The wlroots half shipped in 0.20.0; the Sway half is unmerged. — [sway PR 9182](https://github.com/swaywm/sway/pull/9182), [wlroots MR 3673](https://gitlab.freedesktop.org/wlroots/wlroots/-/merge_requests/3673)
- Hyprland: FIXED 0.56.0. — [PR 15077](https://github.com/hyprwm/Hyprland/pull/15077)
- COSMIC: OPEN, drop works but the icon is drawn at the mouse pointer. — [cosmic-comp 444](https://github.com/pop-os/cosmic-comp/issues/444)

**Pen tablets**
- Mutter: drags between surfaces FIXED 50.2. — [MR 5043](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5043). One GNOME 49 report is still open. — [issue 4621](https://gitlab.gnome.org/GNOME/mutter/-/issues/4621)
- KWin: FIXED 6.5.0. — [KDE 488317](https://bugs.kde.org/show_bug.cgi?id=488317)
- wlroots: OPEN since 2019, no tablet grab for drags. — [wlroots 1516](https://gitlab.freedesktop.org/wlroots/wlroots/-/issues/1516). Smithay: OPEN, only pointer and touch accepted. — [smithay 2126](https://github.com/Smithay/smithay/issues/2126)
- Hyprland: pen-up drop FIXED 0.51.0. — [PR 11270](https://github.com/hyprwm/Hyprland/pull/11270)

**Touchpad**
- Mutter defaults to sticky tap-drag-lock since 48, so a tap-drag stays held until another tap. — [MR 4292](https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/4292), [user complaint 4126](https://gitlab.gnome.org/GNOME/mutter/-/issues/4126)
- Sway returned its default to disabled after "double tap and drag doesn't release" reports. — [sway PR 8800](https://github.com/swaywm/sway/pull/8800), [sway 8758](https://github.com/swaywm/sway/issues/8758)
- Three-finger drag: option available in Hyprland (merged June 2025), still requested in Mutter. — [Hyprland PR 10631](https://github.com/hyprwm/Hyprland/pull/10631), [Mutter 4589](https://gitlab.gnome.org/GNOME/mutter/-/issues/4589)

### Inferences
- "Drag stuck until I tap again" on GNOME with tap-to-drag can be the sticky lock setting working as designed, not an app bug.
- On Mutter 50.6 a blurry drag icon at fractional scale is expected compositor behaviour.

### Gaps
- No report found on two-finger scrolling during a drag for current compositors beyond the open protocol request.

## 4. How are actions negotiated when the source offers COPY only, and what do modifiers do?

### Takeaway
A COPY-only source gives COPY on all the compositors checked when the target accepts COPY; modifiers cannot change it. Modifiers select an action only on Mutter and KWin; they do nothing on wlroots, Hyprland or Smithay compositors.

### Cited Findings
- Protocol: the result must lie in (source actions ∩ target actions), otherwise "none". Shift for move and Ctrl for copy are recommended, anything else is implementation-dependent. The set is copy, move, ask only; there is no link action. — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- Mutter (gnome-50 source): forced user action if both sides allow it, then target's preferred action, then lowest bit (copy, move, ask). Shift = move, Ctrl = copy, Alt or middle button = ask; Shift wins over Ctrl. — [data-offer.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/gnome-50/src/wayland/meta-wayland-data-offer.c), [data-device.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/gnome-50/src/wayland/meta-wayland-data-device.c)
- Known consequence, OPEN: Ctrl+Shift moves files on GNOME instead of linking or copying. — [issue 2380](https://gitlab.gnome.org/GNOME/mutter/-/issues/2380)
- KWin: same order, but Ctrl is checked before Shift and there is no Alt = ask rule. Fallback is copy, move, ask. — [datadevice.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/wayland/datadevice.cpp)
- Dolphin: OPEN, CONFIRMED, modifier keys ignored in Dolphin's own drags on Wayland. — [KDE 470161](https://bugs.kde.org/show_bug.cgi?id=470161)
- wlroots: same selection order, but the modifier handler is an empty TODO. Implementation MR opened 2026-11-30, unmerged. — [wlr_drag.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/types/data_device/wlr_drag.c), [MR 5524](https://gitlab.freedesktop.org/wlroots/wlroots/-/merge_requests/5524). User-visible reports OPEN: [sway 8219](https://github.com/swaywm/sway/issues/8219), [labwc 3420](https://github.com/labwc/labwc/issues/3420)
- Hyprland 0.57.2: MOVE if the source offers it, else COPY; the target's wishes are ignored. Main: target preference, then copy, move, ask. Neither source file contains modifier handling. — [0.57.2](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/protocols/core/DataDevice.cpp), [main](https://github.com/hyprwm/Hyprland/blob/main/src/protocols/core/DataDevice.cpp)
- Smithay default: target preference, then **ask**, copy, move; no modifiers. Code search found no override in cosmic-comp or niri. — [data_device/mod.rs](https://github.com/Smithay/smithay/blob/master/src/wayland/selection/data_device/mod.rs). Ctrl-drag moves instead of copying on COSMIC, OPEN, in COSMIC Files and Nemo. — [cosmic-epoch 3906](https://github.com/pop-os/cosmic-epoch/issues/3906)
- Keyboard events are generally not delivered to clients during a drag; the spec leaves this open. — [wayland 441](https://gitlab.freedesktop.org/wayland/wayland/-/issues/441)
- Drop-event ordering for drags within one client is unspecified; Weston, KWin and wlroots send `drop` before `dnd_drop_performed`. — [wayland 616](https://gitlab.freedesktop.org/wayland/wayland/-/issues/616)

### Inferences
- In-window drags whose source offers only COPY are the safest design: every algorithm above, including Hyprland 0.57.2, returns COPY if the target accepts COPY. A target that accepts only MOVE gets "none" and the drop is refused on a correct compositor.
- Do not make any feature depend on Ctrl or Shift during a drag: it cannot work on Sway, labwc, Hyprland, COSMIC or niri today.
- The stuck "ask" bug on Mutter cannot affect a target that accepts only COPY, because the forced action must be allowed by both sides.

### Gaps
- Read from source, not exercised with a GTK4 client.

## 5. Which fixes landed where, and what is still open?

### Takeaway
Mutter 50.2, KWin 6.5-6.7, wlroots 0.20 and Hyprland 0.56 closed most serious drag bugs during 2025-26. The important unreleased or unmerged items are Hyprland action negotiation, Sway touch and wlroots modifiers.

### Cited Findings
- Mutter: 46 tablets work at all ([comment in 4303](https://gitlab.gnome.org/GNOME/mutter/-/issues/4303)); 47 X11/Wayland and popup drags; 48 touch, XWayland scaling, compositor cursor ([NEWS 48](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-48/NEWS)); 49.1 XWayland actions ([NEWS 49](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-49/NEWS)); 50.1 reused sources, 50.2 touch and tablet ([NEWS 50](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-50/NEWS)); 51.1 XWayland, 51.2 sharp icons ([NEWS 51](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-51/NEWS)).
- 50.3 to 50.7 NEWS entries name no drag-and-drop fix. — [NEWS 50](https://gitlab.gnome.org/GNOME/mutter/-/raw/gnome-50/NEWS)
- KWin: 6.0.4, 6.1, 6.5.0, 6.5.4, 6.7.0, 6.7.5 as cited above. A crash when a drag target is destroyed was fixed on the 6.8 branch 2026-12-14. — [KDE 529446](https://bugs.kde.org/show_bug.cgi?id=529446)
- wlroots: 0.18.2 XWayland, 0.20.0 touch library part, 0.20.2 crash when a touch drag ends on a target that refuses it. — [MR 5403](https://gitlab.freedesktop.org/wlroots/wlroots/-/merge_requests/5403)
- Hyprland: 0.48 stuck clicks, 0.51 pen, 0.56 touch, action negotiation after 0.57.2. — [releases](https://github.com/hyprwm/Hyprland/releases)

| Still open | Where |
|---|---|
| Action negotiation ignores the target (fixed in main, unreleased) | Hyprland 0.57.2 |
| Modifiers ignored | wlroots family, Hyprland, Smithay family |
| Touch drags never reach a target | Sway |
| Zero MIME types from Dolphin to non-Qt apps | KDE 519492 |
| GTK4 drop not completed; `start_drag` ignored | COSMIC 3023, 3178 |
| Popup-started drags | niri 2519, sway 6198 |
| Stuck "ask" after Alt+Tab | Mutter 1032 |
| Crash with a tablet attached | GTK 8594 |

### Inferences
- Distributions lag, so users may still run versions older than these fixes.

### Gaps
- Exact point release for Mutter MR 5035 was not established.

## 6. For a developer with Mutter 50.6 only, which desktops deserve a manual check?

### Takeaway
Check Hyprland first (a known, specific GTK4 failure), then KDE Plasma (largest difference in both compositor and file manager), then COSMIC. Sway needs only a short check.

### Cited Findings
- Hyprland: documented copy-only GTK4 failure in current releases, masked on GNOME according to the reporter. — [issue 13578](https://github.com/hyprwm/Hyprland/issues/13578)
- KDE: open confirmed Dolphin to non-Qt failure, and past GTK-specific interoperability bugs needing fixes on both sides. — [KDE 519492](https://bugs.kde.org/show_bug.cgi?id=519492), [GTK MR 8894](https://gitlab.gnome.org/GNOME/gtk/-/merge_requests/8894)
- COSMIC: open GTK4 drop report. — [cosmic-comp 3023](https://github.com/pop-os/cosmic-comp/issues/3023)
- Sway/wlroots: same action-selection order as Mutter, without modifiers. — [wlr_data_offer.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/types/data_device/wlr_data_offer.c)

### Inferences
Ranking is my judgement:

| Rank | Desktop | Why | Smallest useful check |
|---|---|---|---|
| 1 | Hyprland 0.57.2 | Known failure for COPY-only targets with Nautilus/Thunar | Drop one Nautilus file on the window; then one in-window drag |
| 2 | KDE Plasma 6.8 | Large user base; Dolphin source bug; different leave behaviour | Drop files from Dolphin twice in a row; one in-window drag twice; check drop highlight clears |
| 3 | COSMIC 1.12 | Young code, open GTK4 report; worse for Flatpak | Drop from COSMIC Files, native and Flatpak; one in-window drag |
| 4 | Sway 1.12 | Close to Mutter; touch broken | One in-window drag; one Nautilus or Thunar drop |
| 5 | niri, labwc | Share Smithay or wlroots code | Only if a user reports a problem |

- On the developer's own GNOME machine, three cases are worth trying: Alt+Tab during a file drag, a fractional scale (expect blur only), and pressing Escape or dropping on an invalid area and then dragging again.
- `WAYLAND_DEBUG=1 <app> |& grep wl_data`, as [suggested by a KWin developer](https://bugs.kde.org/show_bug.cgi?id=496243), shows offered actions, the chosen action and enter/leave order. It is the quickest evidence to ask a user for.

### Gaps
- No GTK4-specific compatibility matrix was found for any compositor.
- Nested sessions may not reproduce device, touch or multi-monitor behaviour; not investigated.
