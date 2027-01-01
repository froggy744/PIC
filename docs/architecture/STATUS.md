# Architecture review status

Open and parked work only. [`STATUS-completed.md`](STATUS-completed.md) is the historical record of every review decision: merged candidates with their stages and verification, and the full write-ups of parked and rejected candidates. When a candidate merges, record it there and remove it from this file.

Terms (Thumbnail presentation, Sidebar presentation, Properties presentation, ...) are defined in [`GLOSSARY.md`](../../GLOSSARY.md). Code paths are in [`AUDIT-INDEX.md`](../../AUDIT-INDEX.md).

**NEVER run or trigger GitHub Actions** (no `gh workflow run`, `gh run rerun`, `gh run watch`, `act` or manual dispatch). Pushes trigger workflows too: every pushed commit, merge commits included, carries `[skip ci]` in its message. Verify with local `cargo` checks and tests only.

## Starting a candidate

Load these skills (plugin `mattpocock-skills`) with the Skill tool before designing or changing code:

1. `mattpocock-skills:codebase-design`: the vocabulary (module, interface, depth, seam, adapter, leverage, locality) and the deletion test. Use its terms in code comments, commits and this file.
2. `mattpocock-skills:grilling`: walk the candidate's decision tree with the owner (constraints, the shape of the deepened module, what sits behind the seam, which tests survive) before writing code. Record the decisions under the candidate's section here, as candidate 4 did.
3. `mattpocock-skills:domain-modeling`: keep [`GLOSSARY.md`](../../GLOSSARY.md) current. Add a term for the deepened module when it names a new concept. If the owner rejects a candidate for a lasting reason, offer an ADR.
4. `mattpocock-skills:tdd`: build the pure module test-first (table tests), then the GTK adapter.

For a new review round, run `mattpocock-skills:improve-codebase-architecture` and record its candidates here.

## When a candidate moves

- **Started:** set the state to `in progress` and give the branch name.
- **Merged:** set the state to `merged` and give the merge commit (or the commit range if it went straight to `main`), the owning modules, and any follow-up work that is still open.
- **Owner rule added:** a merged candidate whose adapter must be the only writer of some widgets gets a rule in `scripts/check-presentation-owners.sh` in the same change.

## State (2027-01-01)

- **v1.10.0 released 2027-01-01** (tag on `15d935ea`), with AppImage, Flatpak, .deb, .rpm and Arch packages; the website points to it. v1.0.9 was released 2026-12-24 (tag on `a906108f`), v1.0.8 on 2026-12-20 (tag on `61e52df2`).
- **GitHub issues (2026-12-22):** #309 to #316 are closed; #313 (slider colours) by decision, the sliders keep their thin strokes, no code change. Open: #240 (video and plugins, a request for later).
- **Released in v1.0.9:** all the work after v1.0.8. Write-ups in [`STATUS-completed.md`](STATUS-completed.md): `grep -n "after v1.0.8\|Edit Tools round"`. The Edit Tools commits say candidates 98 to 101, numbers other work already had: refer to that round by name.
- **Phase (owner, 2026-12-09): release stability.** Confirmed problems only; keep all architecture decisions; no speculative abstractions, unneeded refactoring or UI redesign. Start a review round or a candidate only when the owner asks for it by number.
- **Freeze (owner, 2026-12-13):** RAW engine and performance work, except confirmed bugs, image-quality defects, significant user-facing regressions and what the owner asks for. Lifted once for the new RAW Auto; back in force since its merge.

## Parked candidates

None is started unless its row says so; each waits for the owner to ask for it by number. Write-ups, where there is one, are in [`STATUS-completed.md`](STATUS-completed.md) under the same number; for 63-66, 69-72, 79-83 and 88-91 the row is the record.

| # | Candidate | Strength | State | Owning modules |
|---|---|---|---|---|
| 30 | Lightbox zoom shows the NEF sensor develop | Worth exploring | saved for later (2026-11-27) | `src/thumbnail/viewer.rs` (`decode_local_raw_for_viewer`, `viewer_nef_source_cache_lookup`), `src/lightbox/render.rs` (`viewer_zoom_decode_target`) |
| 34 | Export run returns a typed outcome | Strong | parked 2026-11-28 (Friday's render pipeline export work covers most of it) | `src/window/build.rs` (single-photo export), `src/edit/export_batch.rs` |
| 35 | Layer placement shared by Text and Overlays (after 32) | Worth exploring | parked 2026-11-28 | `src/edit/overlays_ui.rs`, `text_ui.rs`, `model.rs` |
| 36 | RAW decode plan for the viewer (with 30) | Worth exploring | parked 2026-11-28 | `src/thumbnail/viewer.rs`, `src/lightbox/render.rs` |
| 37 | Photo file operations return a Photo change | Worth exploring | small fix merged (fast-forward of `fix/remove-from-library-photo-change`, `e03f5c50`); the operations module parked | `src/window/photo_actions.rs`, `src/window/availability.rs` |
| 41 | Opening Compare as one request | Worth exploring | not now, 2026-12-05 | `src/window/build.rs` (`open_compare`), `src/window/compare_widgets.rs` |
| 42 | Compare takes the Photo change | Speculative | not now, 2026-12-05 | `src/window/photo_change_widgets.rs`, `src/window/compare_widgets.rs` |
| 43 | Compare panes on `ViewerPane` | Speculative | not now, 2026-12-05; goes against the Stage 3-6 "embedded Lightbox" decision | `src/lightbox/impl.rs`, `src/lightbox/pane.rs` |
| 47 | Remove the 8-bit compatibility adapter: float tone in `apply_recipe`, RGBA16F in LiveGPU | Worth exploring | steps 1–2 merged 2026-12-07 with 44; step 3 parked by the owner | `src/edit/render.rs`, `src/edit/tone.rs`, `src/edit/live_gpu.rs` |
| 51 | CSS layers: shared providers above the themes set geometry only; themes own surfaces and colours | Speculative | small version: quick filters 2026-12-08 and thumbnail marks 2026-12-11 (named colours below the themes), owner asked; full 51 parked | `src/css/mod.rs`, `src/css/components/quick_filters.css`, `src/css/components/thumbnail_status_colours.css`, `themes/*/theme.css`, `docs/THEMES.md` |
| 54 | Theme bar heights through one bar contract | Speculative | deferred (owner, 2026-12-08) | `themes/*/theme.css` |
| 63 | One named ladder for every CSS provider priority | Worth exploring | parked 2026-12-13 (overlaps parked 51) | `src/css/mod.rs`, `src/window/theme.rs`, `src/library_home.rs`, `src/albums/view.rs` |
| 64 | Theme families: one shared stylesheet, a palette per theme (Christmas, template clones) | Worth exploring | parked 2026-12-13 | `themes/christmas-*`, template-clone themes |
| 65 | One "theme applied" event for code that bakes theme colours | Worth exploring | parked 2026-12-13 | `src/window/theme.rs`, `src/albums/coverflow.rs`, `src/library_home.rs`, `src/edit/draw_ui.rs`, `src/settings.rs` |
| 66 | A neutral base instead of iDark under every theme | Speculative | parked 2026-12-13 (owner: iDark stays the base for now) | `themes/iDark`, `src/window/theme.rs` |
| 68 | LiveGPU frame plan: which passes run and which results are reused, decided without GL (clarity and effect luminance re-blur on every pan) | Strong | parked by the owner (2026-12-11) after a live benchmark (#302): clarity costs ~1.1 ms GPU per pan frame. Reopen conditions in the write-up; benchmark in [`benchmarks/candidate-68-editor-pan-clarity/`](benchmarks/candidate-68-editor-pan-clarity/README.md) | `src/edit/live_gpu.rs` (render closure, `GlObjects`, pass helpers) |
| 69 | The LiveGPU canvas takes one "show this" request: setup order, renderer choice and fallback reason inside the canvas (reopens 7) | Strong | parked 2026-12-13 | `src/edit/live_gpu.rs`, `src/edit/editor.rs`, `src/edit/overlays_ui.rs` |
| 70 | Header homes: where each header and its title buttons live per mode (#297) | Strong | parked 2026-12-13 | `src/window/layout.rs` (`place_window_controls`), `src/window/immersive.rs`, `src/window/sidebar_presentation.rs` |
| 71 | Library Home page state: Home, Setup, Help from one reducer | Worth exploring | parked 2026-12-13 | `src/library_home.rs` |
| 72 | Sidebar section open state in one value (Shared joins `SectionsOpen`) | Speculative | parked 2026-12-13 | `src/sidebar.rs`, `src/window/layout.rs` |
| 80 | Collage export and Settings stats run through Activity's `Operation` (print done, 2026-12-19) | Worth exploring | parked 2026-12-13; accepted (owner, 2026-12-12); reuse Activity's `Operation`, incremental; review the overlap with parked 34 | `src/collage/editor.rs`, `src/settings.rs`, `src/window/activity/` |
| 81 | InfoBar action catalogue with named ids instead of constructor positions | Worth exploring | parked 2026-12-13; deferred until there is a practical need (owner, 2026-12-12); when scheduled: stable action identities, existing toolbar preferences and appearance preserved | `src/infobar.rs` |
| 82 | Album appearance preferences beside `albums/` instead of in Settings | Speculative | parked indefinitely (owner, 2026-12-12): insufficient architectural benefit | `src/settings.rs`, `src/albums/` |
| 83 | RAW compatibility: Nikon High Efficiency★ NEF (Z5 II) develops under Scene2 instead of falling back to the camera JPEG | Worth exploring | parked 2026-12-13; found by RAW Stage 1.6 (12 owner portraits unusable for validation); outside Stage 1.6 scope | `third-party/rawler/src/decoders/nef*`, `src/thumbnail/raw_source.rs` |
| 88 | Album edits go through one command (each call site repeats DB, viewer close, gallery remove, albums edited) | Worth exploring | parked 2026-12-13 | `src/window/photo_actions.rs`, `src/window/albums.rs`, `src/library_home/scrapbook*` |
| 89 | Photo capabilities learn the read-only network original (a third photo kind; the menu checks only the clicked photo, so Delete is offered for a mixed local/network selection; since 2026-12-19 the photos that cannot be trashed are named and the rest go) | Worth exploring | parked 2026-12-13; keep it to the capability table (overlaps parked 81) | `src/photo_capabilities.rs`, `src/window/photo_actions.rs` (`show_photo_context_menu`) |
| 90 | Zoom slider input through `zoom_slider`: one pure request function and reset-click rule instead of two copies of the front-surface dispatch in `build()` | Worth exploring | parked 2026-12-13 | `src/window/zoom_slider.rs`, `src/window/zoom_slider_widgets.rs`, `src/window/build.rs` (value-changed, centre-click reset) |
| 91 | Properties inspector content leaves `photo_actions.rs` (move only, ~1,150 lines, plus a pure EXIF formatter) | Speculative | parked 2026-12-13 | `src/window/photo_actions.rs` → `src/window/properties_content.rs` |
| 92 | Contact sheet (owner feature request): captioned grid of photos over several pages, built on Print | Worth exploring | saved for later 2026-12-14; three open decisions in the write-up | new `src/contact_sheet/`, `src/window/print.rs` (page setup, preview), `src/collage/tile_plan.rs` + `render.rs` (border and gap), `src/infobar.rs` |
| 154 | One collage canvas for Fit and 1:1, and one **Tile photo** for the canvas and the export (1:1 was a second picture that froze while a slider moved) | Strong | merged 2026-12-31, tried by the owner; the outline and its gap make the photo smaller, corners are true quarter circles | `src/collage/actual_size.rs`, `src/collage/render.rs`, `src/collage/editor.rs` |
| 155 | The collage canvas (tiles, geometry, outline, sharp photos) as its own module, out of `editor.rs`; moves code only | Worth exploring | proposed 2026-12-31 | `src/collage/editor.rs` |
| 113 | One owner for when the gallery takes a new width (sidebar drag, hover, pin; Properties drag, slide) | Speculative | its bug is fixed (2026-12-24); the refactor is not started | `src/grid/photo_wall.rs`, `src/window/build.rs`, `layout.rs`, `layout_settle.rs` |
| 114 | The Workspace session carries the whole editor visit, not only the route; extends 21 | Speculative | investigated 2026-12-24, no bug found, tidying only; not started | `src/window/build.rs` (`edit_open_slot`), `workspace_session.rs`, `workspace_session_widgets.rs` |
| 115 | Date browser session: one way in, one way out | Speculative | its bug is fixed (2026-12-24); the refactor is not started | `src/window/build.rs`, `layout.rs`, `toolbar.rs`, `date_browser.rs` |
| 156 | The screensaver's show runs on one clock that is handed in (now `Player` reads `Instant::now`, the stages read the frame clock). Needed before a show can be saved as a video | Strong | proposed 2027-01-01 (#332) | `src/screensaver.rs` (`Player`), `src/screensaver/gpu.rs` |
| 157 | One wall layout for Mosaic, Changing Grid and Honeycomb: tile count and size in, places out (now chosen in `Stage::sync`, whose `print_rect` branch no style reaches) | Worth exploring | proposed 2027-01-01 (#332) | `src/screensaver/gpu.rs`, `src/screensaver/comb.rs` |
| 158 | The screensaver dialog holds its choices in one value (now `open`, about 690 lines, copies each choice by hand on load, Reset and Start) | Worth exploring | proposed 2027-01-01 (#332) | `src/screensaver.rs` (`open`, `Preferences`) |

## In progress

**#332, screensaver music and Honeycomb (2027-01-01):** committed on `main`, not pushed; see `STATUS-completed.md`. Saving a show as MP4: the owner said "leave for now" (candidate 156 first).

**To do, noted for the owner on 2026-12-31 (back on 2027-01-01).** No PIC code is open; this is videos and the release.

*Waiting for YouTube*

1. **Upload five new videos**, blocked by YouTube's daily upload limit (tried three times on 2026-12-31). Try again after about 15:00 on 2027-01-01, or once Studio > Settings > Channel > Feature eligibility shows "Advanced features: Enabled" (on 2026-12-31: Pending). Films: `/home/peet/PIC-marketing/films/out/` (best quality), `films/upload/` (copies under 10 MB for the browser tool). Titles and descriptions: `/home/peet/PIC-marketing/youtube/youtube-texts.md`.

   | New film | Replaces |
   |---|---|
   | `PIC-editor.mp4` | `zFjajfpbvPk` |
   | `PIC-immersive.mp4` | `wOfmAZC7tMA` |
   | `PIC-themes.mp4` | `8B2kZsOkRmI` |
   | `PIC-views.mp4` | `RO4CrMVZkXo` |
   | `PIC-search.mp4` | `y7E0zBX_E8M` |

2. **For each one, in this order:** check that the channel is PIC Photo Manager; upload and set to Public (new uploads start as Private, with " | PIC for Linux" as title and a short description: replace both); put it in the old one's place in the playlist; change its link in `/home/peet/pic-site/PIC/index.html` and copy its cover from `films/covers/` to `PIC/assets/video/`; push the website and play it there; only then set the old video to Unlisted. Delete nothing.
3. **After the last one:** make the new editing video the featured one for returning subscribers, and rename the website tile "Search and filters" to "Search and albums".
4. **Covers:** put the chosen covers from `/home/peet/PIC-marketing/youtube/thumbnails/` on the new videos, the tour (`walkthrough.jpg`) and collage included. The themes cover says "33 themes", the new title "More than 30 themes".

*Waiting for the owner*

5. ~~Test and publish v1.10.0.~~ Done 2027-01-01.
6. **Were the demo photos made with AI?** YouTube asks; the question is still unanswered.
7. **Reddit post and press message:** the owner said later; best together with v1.10.0, which is public now.

*Done on 2026-12-31:* the new tour (`4y1CBUVlzw0`) and collage (`WW9ekoklmn4`) are public, in the playlist and on the website; the two old versions are Unlisted. The settings video (`L05RAGREsNw`) was not remade and stays.

## Saved for later (owner, 2026-12-23)

Ideas and open checks after Find Similar Photos and Duplicates. None is started; each waits for the owner to ask.

- **Filters > Auto Colour:** decide whether it should use the rule of Auto white balance (built 2026-12-30, `edit/white_balance.rs`) instead of its own; old edits that use it must stay as they are.
- **Stack versions:** show a photo's versions as one thumbnail in the gallery, opened on request.
- **Mark the best version:** choose one version as the one to show and keep.
- **PIC Trash on network shares (after v1.0.9):** NFS and SMB have no Trash (`Operation not supported`; checked 2026-12-23 on the owner's server, whose settings are fine), so Delete is greyed out there until Settings > Folders allows it, and then erases for good after a question (`delete_setting.rs`, `plan_delete` in `window/photo_actions.rs`). Idea: move them to a "PIC Trash" folder on the same share, so they can be put back. PIC never writes in photo folders, so the owner must agree first. Overlaps parked 89.
- **Find Similar in a large library:** 0.2-0.5 s per comparison, two or three per search, with 212,932 photos of which about 2,700 had thumbnails. The first search of a session with many more thumbnails is not measured.
- **My Presets:** sharing as files, strength of a whole preset. For imported Lightroom presets: the brightness part of colour grading, the parametric curve, deleting many at once.

## Open follow-ups (not release blockers)

- **Native package dependencies (2026-12-24):** `scripts/build-native-packages.sh` now adds `gsettings-desktop-schemas`, `libegl1` and `libgles2` (and their Fedora and Arch equivalents); the published v1.0.9 packages lack them. Mention it in the next release notes. Without the schemas, on Wayland, `gtk-xft-dpi` is -1, libadwaita's `sp` widths become 0 and restoring the compact sidebar divides 0 by 0 (`attempt to allocate AdwBin ... with width -2147482283`). With `libegl1` but no `libgles2`, PIC stops at startup (`Couldn't open libGLESv2.so.2`). Not tested: a full Ubuntu desktop.
- **Tone sliders on JPEGs, extreme settings** (2026-12-28, calculated on grey, not reported by the owner): Shadows +1, Blacks +1 and Whites -1 can still make a lighter tone 3-4 levels (of 255) darker than its neighbour (1-2 levels for Highlights -1 with Shadows +1). Negative Highlights and Fill Light are fixed and tested.
- **High quality thumbnails of edited RAWs** still take about 2.6 s each with RAW Noise Reduction (0.9 s at the normal size, 2026-12-28).
- **RAW Auto:** only fix reported problems. Drag smoothness, a 50-photo batch and night photos checked by the owner (2026-12-22): good. Known: some indoor faces slightly too bright, noise in lifted very dark photos. Later, on request: richer skin, brighter greens. Details in [`RAW-AUTO.md`](../../scripts/raw-fixtures/RAW-AUTO.md).
- **RAW (#282), open limitations** (debug build, 24 MP Z 5 NEF unless noted):
  - *Fit without a large camera JPEG:* the Canon 6D and RP, Fuji X-T3, Panasonic G9 and Ricoh GR III samples still develop at Fit, edited or not (2-5 s on a busy computer), and the wheel waits for it. Not looked into: whether those files hold a larger JPEG that PIC does not find. Edited NEFs no longer develop at Fit since 2026-12-28 (`22aa6fb0`).
  - *Print* is still slow for large batches (53 NEFs ~37 s): the Scene2 "half" develop still demosaics the full sensor (`develop_sensor` ~970 ms). Open: a true half-size Scene2 develop (2×2 Bayer binning), or printing unedited RAWs from the camera JPEG (owner declined for now). Tried 2026-12-26, no gain, not kept: six workers instead of three (16.4 to 14.8 s for 11 RAWs, +1.9 GB), and colour noise removal in cache-sized strips (bit-identical and 25 % faster alone, nothing in a print: all cores are already busy). Colour noise is about half of each develop.
  - *Editor memory:* ~740 MiB RSS while open, up to ~1.1 GiB during slider drags, returned on close. Unexplained 4.5-9 MiB kept per editor session (possibly a GL context per filter tile).
  - *Parked photographic investigations* (owner, 2026-12-12; start only on request):
    - **Automatic exposure placement:** the 2.70× anchor cap (hit by 12 of 13 Stage 1.6 validation files), the p50/p85 luminance targets and composition sensitivity. Scene2's midtone error against camera JPEGs changes sign by scene, so a global tone change cannot fix it.
    - **Highlight treatment:** natural whites, colour and highlight separation without revealing sensor-clipping artifacts (the Nikon clipped-blue residual that Scene2's white blend hides; Stage 1.5/1.6).
    - Related open question, not tone: the Canon EOS 6D fixture's frame-wide magenta comes from its as-shot WB levels (Stage 1.6).
- **Scrolling:** All Photos Grid under fast flicks was slow on the owner's screen (66-86 fps, High quality, 1920x1080) and is 93-107 fps since 2026-12-30; Masonry 102-119 there, 87-115 maximised, not worked on. Grid by folder, on PIC's own surface, does 109-117. What is left in All Photos Grid is mostly GTK restyling recycled tiles. Moving All Photos Grid from `GtkGridView` to `SectionedFolderView` was tried the same day and dropped (owner): 5-9 fps more under fast flicks, for retesting selection, search and albums. Do not propose it for speed; one surface instead of two would be the reason. Masonry and Honeycomb, already on that surface, are the slowest when new photos come in (76-90 fps maximised). Two ideas for that were tried in Masonry and dropped, no clear gain: at most 3 finished thumbnails a frame, and a 192 MB thumbnail RAM cache instead of 64 MB. Scrolling work stopped there (owner). New photos were also loaded twice when asked for between a worker finishing and the next frame; fixed the same day, about 30 % fewer loads, same fps. Both Grid views also loaded photos again that a tile still held; fixed too. Before pushing a change to thumbnail loading, benchmark every layout: the first of these fixes cost Honeycomb 15 fps until its masks stopped depending on the second load. [Scroll report](benchmarks/scroll-fps-walk-2026-12-16/README.md).
- **Empty tiles (2026-12-30, owner's video):** paging with the keys showed 13-54 % of the tiles empty in the walls and grouped Grid, a fast scrollbar drag 42-96 % in every layout; now 0 % in both (every frame counted on a headless Mutter). A page turns once its photos are loaded (`grid/page_hold.rs`), and a frame waits up to 30 ms for the thumbnails it is about to show (`load_before_drawing`), decoded at the size they are drawn during a fast drag. A small blurred copy of every photo instead was pushed first (`2a8bd031`) and rejected by the owner: awful on large tiles. Frames per second do not show empty tiles: count them.
- **Scrollbar drags (2026-12-30, 1City, 24,565 photos, hidden 2560x1440 screen, `cargo run` build):** fps of a medium / fast / back drag: Grid 26/36/36 to 31/42/43, Photo Wall 31/48/45 to 47/62/56, Masonry 20/27/26 to 32/44/40, Honeycomb 18/25/23 to 32/41/39, Grid by folder 27/24/24 to about 35/45/39; no more empty tiles than before, wheel unchanged (104-120). What is left is mostly decoding: a page of Extra quality thumbnails (1024 px) takes about 16 ms on six cores. How it works: "A fast drag" in [the gallery map](../index/gallery.md). In 1City a third of the tiles stay empty because their originals were deleted, marked "!".
- **Scrollbar drag flicker (2026-12-30, owner's videos):** nothing was drawn wrong; about 50 pages a second, each at another height. Now whole pages on a row, at most 30 a second: "A scrollbar drag shows whole pages" in [the gallery map](../index/gallery.md). Masonry 20, tried by the owner (12 felt slow). Seen once in four hidden drags of an earlier trial build, cause unknown: no frame for 2.1 s in Grid, 1City.
- **Source availability (96/97):** live recovery of a share checked by the owner (2026-12-22): photos come back. Thumbnail requests, which check each file, all run off the GTK thread (the date browser covers since 2026-12-26).
- **Refresh speed (148, #324, 2026-12-27):** done and measured in the owner's library. Thumbnails while indexing: candidate 150. Not started: reading only the header of local JPEGs (gain not measured).
- **Proposed, not started:** 101, one table for the Library Manager's commands; one rule for where a gallery destination lands, and one scroll rule for the folder tree (both from #310).
- **Packaging (93-95):** compressed AppImage/Flatpak sizes after the icon and AppImage cuts, and an installed-tree comparison in isolated installs, not measured (needs a packaging run).
- **Activity (55-61):** library switching during a running scan has no automated test of the scan timer (checked by hand by the owner 2026-12-09); SMB/NFS/offline folder actions are unit-tested only. The scan view still emits `ShowProgress`, `StatusVisible` and `HideProgressAfter`, which the Activity button ignores.

## Marketing videos

When the owner asks for a marketing or promo video, read [`marketing/video/VIDEO-GUIDE.md`](../../marketing/video/VIDEO-GUIDE.md) first and keep its style (made so far: walkthrough, themes and immersive mode, 2026-12-18). Film only on the private Xvfb display with the `marketing/video/capture/` scripts, never on the owner's desktop. Finished MP4s and heavy assets go in `/home/peet/PIC-marketing/` (not in git). When the video is done, commit the project sources and any guide updates under `marketing/video/<name>/` and push them to `main` (`[skip ci]`), without asking again.

## Website (live; 2026-12-18)

Live at **https://froggy744.github.io/PIC/** (GitHub Pages, public repo `froggy744/froggy744.github.io`, deploy from branch `main` /root; GitHub's Pages job runs in that repo only, never in PIC). The root and `/pic` forward to `/PIC/`.
Layout **B "Playground"** chosen from a 3-variant prototype: headline "Rediscover your photography." (as in the v1.0.7 release), theme switcher cycling 33 theme screenshots, feature tabs, 3 videos, download buttons.
Local clone `/home/peet/pic-site/`: the page is `PIC/index.html` + `PIC/assets/` (~15 MB; videos are 1280px re-encodes of the `/home/peet/PIC-marketing/` MP4s). The local-only branch `prototype` keeps all 3 variants (A Cinema, B, C Download first).
Per release: bump the `RELEASE` object (tag + 5 file names) in the page script, commit, push. No `[skip ci]` in that repo: it would skip the Pages deploy.

## Making a release

Only when the owner asks for a release by name. The release stays a draft, invisible to the public, until every file is uploaded and tested. Used for v1.0.8 and v1.0.9. `X.Y.Z` is the version.

**Before you start:** at least 14 GB free on `/home` (the Flatpak export stops below 3% free), `nfpm` in `PATH`, rootless `podman`, and `gh` signed in.

1. **Notes.** `docs/releases/vX.Y.Z.md`: compare with `git log vPREVIOUS..HEAD` and add what users will notice; leave out bugs that no released version had. Look for the owner's screenshots in `examples/` (gitignored) first; crop them to the window, save as JPEG in `screenshots/vX.YZ/` and link them through `raw.githubusercontent.com/.../main/`.
2. **Release commit.** Version in `Cargo.toml` and `Cargo.lock`; replace the one "New in vX.Y.Z" line in `README.md` (keep that page short, older news lives in the release notes); "Latest release notes" in `docs/README.md`; a `<release>` entry in `resources/io.github.froggy744.PIC.metainfo.xml` (check: `appstreamcli validate --no-net`); remove "coming in" and "draft" wording (`git grep -i "coming in vX"`). GitHub's Releases overview cuts notes at about 10,000 characters: check after publishing that the text before "Read more" does not end inside a picture's code. Message ends with `[skip ci]`.
3. **Test gate.** `cargo test --locked -- --test-threads=1` on that commit must pass: the GitHub build skips the tests.
4. **Tag and draft.** Push `main`, then `git tag vX.Y.Z` and push the tag. `gh release create vX.Y.Z --draft --verify-tag --title "PIC VX.YZ — Rediscover your photography." --notes-file docs/releases/vX.Y.Z.md`.
5. **AppImage, on GitHub** (about 11 to 15 minutes): `gh workflow run appimage-release.yml --ref vX.Y.Z -f release_tag=vX.Y.Z`. It attaches the AppImage and its `.zsync` to the draft. Never publish an AppImage built on Fedora: it needs a newer glibc.
6. **Flatpak, here, at the same time** (about 12 minutes): `./scripts/PIC-build-linux-one-script.sh local --flatpak-only </dev/null`. The bundle lands in `dist/`. If only the export fails on disk space, see "Flatpak export" below.
7. **Check the AppImage.** Wait until the workflow run itself is finished, `gh release download` it, then `scripts/check-appimage.sh --release --tag vX.Y.Z <AppImage>`.
8. **Native packages** from that AppImage: `./scripts/build-native-packages.sh --appimage <AppImage> --version X.Y.Z --dist dist/vX.Y.Z-packages`, then `./scripts/test-native-packages.sh --packages dist/vX.Y.Z-packages`. It must end with "All packages passed"; look at the screenshots in `reports/package-tests/`. Details: `docs/build/linux.md`, ".deb, .rpm and Arch packages".
9. **Upload** the Flatpak and the three packages with `gh release upload`. There must be 6 files; compare their sha256 with the local ones (`gh release view vX.Y.Z --json assets`, field `digest`).
10. **Publish:** `gh release edit vX.Y.Z --draft=false --prerelease=false --latest`. This starts a second AppImage build that would replace the tested file: cancel it at once (`gh run list --workflow appimage-release.yml --event release`, `gh run cancel <id>`), then compare the sha256 sums again.
11. **Website:** see "Per release" under Website above. Check that all download links answer 200.
12. **Afterwards:** update "State" in this file, commit and push with `[skip ci]`.

**Test versions:** PIC's update check and the AppImage managers read GitHub's latest release, so they never offer a pre-release or a draft.

**Flatpak export:** when the build finished but the export failed with `min-free-space-percent`, do not rebuild. Use a repo on a disk with space (`/tmp` is in memory):

```sh
B=.flatpak-builder/pic-build-work/build-dir
flatpak build-export --exclude='/lib/debug/*' --include=/lib/debug/app /tmp/pic-flatpak-repo $B
flatpak build-bundle /tmp/pic-flatpak-repo dist/PIC-X.Y.Z-<commit>-x86_64.flatpak io.github.froggy744.PIC
```

`<commit>` is the first 10 characters of the release commit, as in the AppImage's name.

## Known check failures (pre-existing, do not chase)

Display tests that fail on `main`:

| Test | Where | Last checked | Failure |
|---|---|---|---|
| `honeycomb_lightbox_return_preserves_position_and_focus` | `photo_wall_tests.rs` | 2026-12-31, `d13be9c2` | not every time (1 of 3 runs, the same before and after Honeycomb roundness): "returned photo 1501 was not centered and focused" within 3 s |
| `metadata_panel_navigation_auto_closes_and_allows_manual_reopen` | `metadata_panel.rs` | 2026-12-22, `25f0d949` | expects the filter panel on the Library home, which hides it since `05d8a16d` |
| `compact_toolbar_keeps_actions_usable_and_restores_wide_layout` | `infobar_responsive_tests.rs` | 2026-12-22, `25f0d949` + photostrip button (not in the bar this test builds) | which buttons sit in the bar at one width differs from the expected count |
| `leaving_immersive_shows_the_metadata_panel_only_when_toggled` | `immersive_tests.rs` | 2026-12-22, `25f0d949` | the Filters toggle does not open the panel in the test window |
| `outside_photo_opens_in_the_viewer_and_saves_an_edited_copy` | `open_files.rs` | 2026-12-22, `441c58b1` | "the viewer did not open" |
| `normal_window_shrinks_like_immersive_by_folding_header_tools` | | 2026-12-10, `340f7c09` | the window shrinks to 360 px but no header tool moves into the More menu |
| `context_menu_renders_and_applies_the_next_background_action` | `albums_view.rs` | 2026-12-20, `a2e5bab6` | |
| `photo_wall_view_toggle_keeps_selection_and_grid_scroll_context` | `photo_wall_tests.rs` | 2026-12-20, `a2e5bab6` | |
| `print_dialog_options_drive_the_extras_and_preview` | | `cded0632` | "Page Size row missing": the dialog has no row of that title |
| `full_window_can_resize_narrow_and_restore_sidebar` | `responsive_tests.rs` | 2026-12-22, `6bda4c73` | varies per run: the window stops at about 1060 or 1208 px when 960 is asked for, or at about 835 px for 600 |
| `windowed_sidebar_slides_for_pin_hover_peek_and_breakpoint` | `immersive_tests.rs` | 2026-12-28, `0aeb2e30` | was "narrow hides the drawer"; now stops earlier, at "unpin must slide out", with and without `0aeb2e30`; cause not looked into |
| `editor_toolbar_has_tool_tabs_and_sidebar_keeps_crop_workspace` | `editor.rs` | 2026-12-24, `d539c617` | the filter tiles sit in four columns at the default width, three expected |
| `standard_index_controls_preserve_size_and_sort_after_refresh`, `metadata_panel_theme_layout_and_close_reopen` | | before Smart Albums | |
| `framed_album_photo_uses_its_skin_opening` | `albums_view.rs` | 2026-12-26, `3856fc3a` | names `frame-light/frame-white-panel-frame.png`, which is not in `images/theme/album-covers` |
| `bookshelf_reflection_fades_below_a_live_album_cover` | `albums_view.rs` | 2026-12-26, `3856fc3a` | the reflection is not fainter at the bottom than at the top; cause not looked into |
| `album_layout_control_shows_coverflow_and_persists_it` | `albums_view.rs` | 2026-12-26, `3856fc3a` | no result within 100 s |
| `album_appearance_controls_persist_and_notify` | `settings.rs` | 2026-12-26, `3856fc3a` | expects theme buttons on the Interface page, which now has only "Clear all saved views" |
| `theme_engine_survives_rapid_switching_rescans_and_deletions` | `theme.rs` | 2026-12-26, `3856fc3a` | expects picking the theme that is already active to save it; `select` returns early |
| `infobar_exports_and_prints_an_outside_photo` | `open_files.rs` | 2026-12-26, `3856fc3a` | "the file is where it was saved": no exported file in time |
| `album_view_modes_preserve_albums_and_click_navigation` | `albums_view.rs` | 2026-12-26, `7e3c73f3` | passes alone; "misses the shelf surface" now and then with several display tests at once |
| `screensaver_coverflow_renders_in_a_live_gtk_window` | `screensaver/gpu/coverflow.rs` | 2026-12-31, `9e1a4195` | the picture is right, but its flat test colours give a file under the 10 kB the test asks for |
| `a_quiet_window_stops_drawing_and_wakes_again` | `frame_watch.rs` | 2026-12-31, `9e1a4195` | passes alone; "drawing wakes it" with several display tests at once |

Other checks:

- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks fail (2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand and it works; closed.
- `scripts/check-presentation-owners.sh` reports one write, a window key controller in `src/edit/grading_ui.rs:390` (2026-12-28, `22aa6fb0`). Not looked into.
- `cargo fmt --all -- --check` reports differences in 17 older files (2026-12-22). Keep new code formatted; do not reformat those files in passing.
- Runtime noise, not bugs: transient `canvas=0x0` during collage init; obsolete lightbox decodes cancelled during fast scroll; RADV "not conformant" Vulkan warning on Fedora/AMD; build warnings from deprecated GTK APIs; `grep: libpcre2-8.so.0: no version information available` when the AppImage is started from a terminal.
