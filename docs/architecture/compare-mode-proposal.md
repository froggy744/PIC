# Compare Mode — Architecture Review (proposal, not approved)

Status: approved in principle 2026-12-04; decisions and progress are tracked in `STATUS.md` as candidate 38. Written from `main` at `e31f36cf`.
This review covered the source quickly. Items marked **verify** were not read in full and must be checked before stage 1.

## 1. What exists and can be reused

| Need | Existing owner | Reuse |
|---|---|---|
| Decode, RAW policy, colour, edit recipes | `thumbnail/viewer.rs` decode entry points → `edit::render::render_for_viewer` / `apply_recipe` | As is. Panes must call the same path the lightbox uses (`lightbox/render.rs::show_photo`). Do not add a second render path. |
| Decode concurrency | `lightbox.rs` `VIEWER_DECODE_GATE` (3 permits), `VIEWER_REQUESTS` with `ViewerRequestLease`s (ids are never reused) | Shared by both panes. Stale results are already dropped by lease id and `load_generation`. |
| Source reads and availability | `source.rs` (`ViewerReadContext`, SMB/NFS read gates, `AVAILABILITY_CACHE`, `FOLDER_AVAILABILITY`), `lightbox/offline.rs` (`OfflinePresentation`), `PhotoObject::original_missing` | As is. Each pane gets its own `OfflinePresentation`. |
| Zoom, Fit, 1:1, pan | `Lightbox` fields `zoom`, `one_to_one_active`, `native_texture`, `zoom_render_lease`, `picture_viewport` | **Needs extraction** (§2). |
| Which surface is in front | `window/front_surface.rs` `Front` enum | Add `Front::Compare` (§3). |
| Keys | `window/key_dispatch.rs` (pure) + `window/shortcuts.rs` | Add a `compare` branch to `KeyContext` and new `KeyCommand`s. |
| Zoom slider | `zoom_slider.rs` `mode_for(Front)` + `zoom_slider_widgets.rs` | `Front::Compare` → `Photo` mode, driven by the active pane. |
| InfoBar / Properties | `front_mirrors.rs` → `InfoBar::show_lightbox_photo`, `PropertiesWidgets` (`PropertiesSurface::Lightbox`) | Feed the **active pane's** photo through the same mirror events. |
| Ratings / favourites | `photo_mark_commands.rs` + `photo_marks.rs` `MarkFront` | Add one `MarkFront::Compare(photo)` variant targeting the active pane only. |
| Photo changes | `photo_change_widgets.rs::photo_changed` | Already updates "the viewer's own objects"; extend that one place to also update both compare panes. |
| Selection + scroll restore | `grid/selection.rs::selected_photos`, `grid/navigation.rs` scroll restore, `session_state` anchor photo | Snapshot on enter, restore on Escape (the lightbox close path already returns the gallery to its place: **verify** which helper it uses and reuse it). |
| Workspace ownership | `window/workspace_session.rs` (collage, editor, return routes) | Compare is a workspace like the editor: add `compare: Option<CompareSession>` here, or a sibling pure module (§3). |

## 2. Code that must be extracted or refactored before Compare can exist

The blocker: **`Lightbox` is a single, monolithic owner** (`lightbox.rs` 474 lines + `impl.rs` 3081 + `render.rs` 2223). Picture, viewport, zoom state, decode leases, navigation list, chrome, gestures, close fade and opening transition all live in one struct. Two panes cannot be built from it without either duplicating it or splitting it.

Process-wide state that assumes **one** viewer:

1. `VIEWER_FOREGROUND_GENERATION` (`lightbox.rs:110`, used in `lightbox/render.rs` 479–624, 967, 1319): one foreground generation. A second pane setting it would mark the first pane's decode as background, or cancel it.
2. `VIEWER_RETAIN` (`thumbnail/viewer.rs:72`): **one** retained full-size decode slot (≤ 320 MiB), owned by "the request in front" (`set_viewer_retain_front`). Two panes at 1:1 would evict each other's pixels on every switch of active pane and re-decode.
3. `render.rs:1242` `thread_local!`: **verify** what it caches.

Proposed extraction (one refactor candidate, behaviour-neutral for the normal viewer):

- **`ViewerPane`**: picture + viewport + zoom/1:1/pan state + `native_texture` + its own `load_generation`, `decode_cancel` and `zoom_render_lease` + `OfflinePresentation` + the `show_photo`/zoom-render calls. No chrome, no photo list, no navigation, no close fade.
- `Lightbox` keeps chrome, navigation, gestures and transitions, and owns **one** `ViewerPane`. Compare owns **two**.
- Global state becomes per-pane-aware:
  - foreground generation → keyed by pane id (small map or 2 slots), or "foreground set" of pane ids;
  - retain slot → `VIEWER_RETAIN` holds up to **N = number of visible panes** entries (1 normally, 2 in Compare), with the 320 MiB limit applied to the total, not per slot. Leaving Compare shrinks it back to 1 and drops the extra slot off-thread (`viewer_retain_drop_later` already exists).
- Unit tests `retention_*` and `native_decode_takes_retained_pixels_without_changing_them` must keep passing unchanged for the 1-slot case.

This is the largest and riskiest part of the work. Everything else is wiring.

## 3. Session model and ownership

```
CompareSession (pure, new: window/compare_session.rs, table-tested)
  reference: PhotoId          // pinned
  candidates: Vec<PhotoId>    // selection order, reference excluded
  candidate_index: usize
  active: Pane { Reference | Candidate }
  sync: bool                  // default true
  zoom: ZoomState             // shared when sync, per pane otherwise
  return_to: GalleryReturn    // selection ids, anchor photo, scroll position, Front before entry
  epoch: u64                  // bumped on candidate change, promote, library switch, close
  handle(CompareEvent) -> CompareEffects
```

Events: `Open(selection, return_to)`, `NextCandidate`, `PrevCandidate`, `Promote`, `SetActive(pane)`, `ToggleSync`, `Zoom(scale, anchor)`, `Pan(dx, dy)`, `Fit`, `OneToOne`, `PhotoChanged(id, kind)` (trashed/removed → drop from list, close if < 2 left), `LibrarySwitched` → close, `Close`.

`CompareWidgets` (GTK adapter, new: `window/compare_widgets.rs`) is the **only** writer of the two panes and the compare page. It applies effects, and checks `epoch` + pane lease before showing any decode result.

Ownership rules (add to `scripts/check-presentation-owners.sh` as `compare-session`, after asking the owner, per the guards rule):
- `FrontSurface` decides `Front::Compare`; nobody reads the compare page's visibility directly.
- InfoBar/Properties only see the active pane's photo, through `front_mirrors.rs`.
- Marks go through `photo_mark_commands` only; the compare pane never writes the DB.
- Session keys are **not** extended: Compare is not restored on restart (it is transient, like the viewer's opening state). Leaving it records nothing new.

UI structure: a new stack page `"compare"` (`Page::Compare`), not an overlay on the lightbox, so it never fights the lightbox's opening/close transitions. Content: `gtk::Box` horizontal, homogeneous, two `ViewerPane`s, each with a thin header (Reference/Candidate label, filename, star rating, heart) styled by theme classes that already exist for the viewer chrome (**verify** class names in `themes/`). The active pane gets an accent outline class. The InfoBar's zoom slider, 1:1 and Fit buttons act on the active pane (or both when sync is on).

Entry points: InfoBar multi-selection strip button "Compare" (enabled when ≥ 2 photos are selected), gallery context menu, and a key (§4). Works the same in Grid, Photo Wall, Masonry and Honeycomb because they all expose selection through `grid/selection.rs::selected_photos`.

## 4. Shortcut and navigation conflicts

Checked against `key_dispatch.rs` (viewer: Left/Right = photo, Up/Down = collection, Space = 1:1 toggle, Escape/BackSpace = close, digits = rating; mouse Back = Escape, Forward = date browser).

| Action | Proposal | Conflict |
|---|---|---|
| Open Compare | `C` in the gallery with ≥ 2 selected | **Verify** `C` is free in the gallery; typing-to-search may claim letters (`Typing::EmptySearch`). If letters start search, use the button/menu plus `Ctrl+Shift+C`… but Ctrl+C may be Copy: choose an unused key after checking. |
| Next/prev candidate | Left/Right | Same meaning as the viewer, no conflict. |
| Up/Down | **Disabled** in Compare | Viewer uses them for collection navigation; Compare must not change collection. |
| Switch active pane | Tab | Tab moves GTK focus; must be consumed in the capture-phase controller. |
| Promote candidate | `P` or Enter | **Verify** both are free. |
| Sync toggle | `L` (link) | **Verify**. |
| 1:1 / Fit | Space / `0` | Space matches the viewer. `0` is a rating digit (clear rating) in the gallery: **conflict**, so use the zoom slider's centre reset or `F` instead. |
| Ratings 1–5, favourite | Same keys as viewer, active pane only | `MarkFront::Compare`. |
| Escape | Closes Compare, restores selection + scroll | Must rank after editor and context menu, before search/Immersive, like `CloseViewer`. |
| Mouse Back | = Escape | Free because Escape is used. |
| Open editor from Compare | Not in v1 | Avoids a new `EditOrigin`/`ReturnRoute`. |

## 5. Performance and memory

- Normal viewer and gallery: no change after extraction, as long as the single-pane path keeps exactly one retain slot and the same foreground semantics. This needs the lightbox benchmark recipe (`scripts/bench-lightbox-large-images.sh`) before and after, on the owner's word only.
- Compare at Fit: two viewport-sized decodes. Embedded RAW previews stay the source for Fit, same as the viewer; sensor RAW only for 1:1, same as the viewer.
- Compare at 1:1: up to two full-size decodes. Worst case 2 × ~300 MB for 100 MP sources. Keep the total retain cap (320 MiB) and allow the inactive pane to keep only its display texture when the cap is exceeded, rather than raising the cap.
- Sync zoom: one zoom event re-renders two panes. Reuse the existing `zoom_render_debounce` per pane; with sync the two renders share the same debounce tick.
- Candidate navigation: only the candidate pane reloads; the reference keeps its texture and retained pixels. Prefetch nothing beyond what the viewer already does (no new cache).
- Leaving Compare: drop both panes' textures, leases, and the second retain slot. No background worker survives.
- Decode permits: 3 shared permits; two panes use at most 2 foreground permits, leaving 1 for the rest.

## 6. Phased plan

1. **Stage 0 — design record.** Add a candidate entry to `docs/architecture/STATUS.md`, answer the open questions (§8) there.
2. **Stage 1 — extract `ViewerPane` from `Lightbox`.** Behaviour-neutral. Make foreground generation and the retain slot pane-keyed with N = 1. All lightbox tests + retention tests + one viewer display test.
3. **Stage 2 — pure `CompareSession`** with table tests (open, navigate, promote, sync, photo changed/trashed, library switch, epoch/stale drops, return route).
4. **Stage 3 — `Front::Compare` / `Page::Compare`**, `front_surface` precedence table, zoom slider mode, front mirrors (InfoBar, Properties follow active pane), key dispatch table tests.
5. **Stage 4 — `CompareWidgets`**: the page, two panes, headers, sync zoom/pan, Fit/1:1, entry button and menu item, Escape restore.
6. **Stage 5 — marks and photo changes**: `MarkFront::Compare`, `photo_changed` updates the panes, trash/remove/missing/offline handling.
7. **Stage 6 — themes**: check all themes with `theme_header_edges_align` style screenshots (`PIC_TEST_THEME`), owner guard rule, docs (`AUDIT-INDEX.md`, STATUS).

## 7. Risks

- **Lightbox extraction** touches the most tuned code in the app (opening fades, decode timing, retained pixels). Highest regression risk; keep it a separate merge.
- Global retain/foreground state changed for 2 panes could silently degrade the single viewer (extra decodes, lost 1:1 pixels).
- Sync pan between photos of different size/aspect: define sync in normalised image coordinates, not pixels.
- Key conflicts with type-to-search and rating digits.
- `build.rs` is 7470 lines; wiring must go in the new adapter, with only construction calls in `build.rs`.
- Photo changes arriving for a photo in a pane after it was trashed or the library switched (epoch must drop them).

## 8. Open questions (to decide in STATUS.md)

1. Is Compare limited to exactly the selection, or can candidates continue into the rest of the folder? (Proposal: selection only.)
2. Promote: does the old reference become a candidate (swap) or leave the list? (Proposal: swap.)
3. Should Compare be reachable from the open viewer (current photo + next)? (Proposal: not in v1.)
4. Allow opening the editor from a pane? (Proposal: not in v1.)

## 9. Essential regression tests

- Existing: all `lightbox` tests, `retention_*`, `native_decode_takes_retained_pixels_without_changing_them`, `front_surface` `precedence_covers_every_combination`, `zoom_slider` tables, `the_slider_follows_the_front_and_ignores_other_surfaces_zoom`, `key_dispatch` tables, `viewer_arrows_with_a_modifier_keep_the_photo`, `a_scan_update_reaches_the_viewer_and_its_properties`, `photo_marks` tables.
- New pure: `compare_session` tables (open with < 2 refused, navigation wraps/clamps, promote swaps, trash of active candidate, library switch closes, stale epoch dropped), `key_dispatch` compare rows, `front` precedence rows with Compare, `photo_marks` Compare row.
- New display (Xvfb, one per process): open Compare from each of Grid / Photo Wall / Masonry / Honeycomb and Escape restores selection + scroll; InfoBar/Properties follow active pane; rating in one pane does not touch the other.
- Guard: `scripts/check-presentation-owners.sh` with the new rule and `--self-test`.
- Benchmark (owner's word only): lightbox large-image bench before/after stage 1.
