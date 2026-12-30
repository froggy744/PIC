# Scroll FPS — Walk library (3,120 photos), 2026-12-16

Build: debug `cargo run` at HEAD `292adbae` (1.0.8-alpha). Fedora GNOME Wayland, 120 Hz display
(8.3 ms frame budget), window 1920×1080, Vulkan (RADV).

## Method

- An isolated copy of `Walk.db` (scratch `XDG_DATA_HOME`). The real library and its settings were not touched.
  The real thumbnail cache was used, so thumbnails were mostly already cached, as in daily use.
- The built-in scripted wheel bench (`PIC_SCROLL_BENCH`, 12 wheel notches/s) with `PIC_SCROLL_FRAME_TRACE=1`.
  Each run has three phases: `cold` (60 notches down), `warm` (4 × 8 up/8 down) and `cold2` (60 more down).
  The table combines all three.
- All Photos Grid runs through the `photos` hook. Masonry, Photo Wall and Honeycomb draw in the virtual photo
  surface, so those runs, and every Folder view run, use the `folder` hook.
  Folder view = the `DCIM/Z5` folder (1,277 photos).
- Zoom = `grid-thumbnail-size`: 100 (fully zoomed out), 219 (middle), 350 (your current setting).
- Missed frame = interval > 12.5 ms (missed a 120 Hz vsync); hitch = interval > 25 ms.

## Results

| View | Layout | Zoom | Avg fps | Missed vsync | Hitch >25 ms | Worst ms |
|---|---|---|---:|---:|---:|---:|
| All Photos | Grid | 100 | **78.7** | **51.7 %** | 0.5 % | 31.8 |
| All Photos | Grid | 219 | 97.9 | 23.6 % | 0.1 % | 25.8 |
| All Photos | Grid | 350 | 109.4 | 12.2 % | 0.1 % | 30.6 |
| All Photos | Masonry | 100 | 110.8 | 9.4 % | 0.0 % | 23.7 |
| All Photos | Masonry | 219 | 107.3 | 14.8 % | 0.1 % | 25.1 |
| All Photos | Masonry | 350 | 116.0 | 4.1 % | 0.0 % | 22.1 |
| All Photos | Photo Wall | 100 | 109.4 | 15.0 % | 0.1 % | 36.7 |
| All Photos | Photo Wall | 219 | 114.8 | 5.1 % | 0.1 % | 38.8 |
| All Photos | Photo Wall | 350 | 117.0 | 2.5 % | 0.1 % | 32.8 |
| All Photos | Honeycomb | 100 | **31.7** | **95.8 %** | **87.3 %** | 50.1 |
| All Photos | Honeycomb | 219 | **61.1** | **89.5 %** | 0.6 % | 35.7 |
| All Photos | Honeycomb | 350 | **62.4** | **88.4 %** | 0.7 % | 31.2 |
| Folder | Grid | 100 | 113.5 | 6.6 % | 0.1 % | 30.0 |
| Folder | Grid | 219 | 111.5 | 8.0 % | 0.1 % | 32.1 |
| Folder | Grid | 350 | 115.5 | 4.4 % | 0.1 % | 26.2 |
| Folder | Masonry | 100 | 102.2 | 16.6 % | 0.4 % | 30.3 |
| Folder | Masonry | 219 | 109.2 | 12.9 % | 0.2 % | 35.5 |
| Folder | Masonry | 350 | 114.3 | 6.0 % | 0.1 % | 35.4 |

No frame in any run exceeded 51 ms. Raw logs and the analysis script are under
`/tmp/claude-1000/s/047890053523/scratchpad/walkbench/` (temporary).

## Findings

1. **Honeycomb is the outlier.** It runs at half the display rate (~61 fps) at zoom 219/350. Fully zoomed out
   it drops to a third (~32 fps): 87 % of frames take 25–50 ms. This is a steady per-frame cost, not loading:
   cold and warm phases are equal.
2. **All Photos Grid loses smoothness as you zoom out**: 109 → 98 → 79 fps. At zoom 100 half the frames miss
   the 120 Hz vsync, though almost none miss two (~60–120 fps judder). The same zoom in the **Folder** Grid holds
   113 fps, so the cost belongs to the All Photos GtkGridView path, not to thumbnail count.
3. Folder Grid, Masonry and Photo Wall are healthy everywhere (102–117 fps; misses mostly single vsyncs).
   Masonry and Photo Wall dip slightly when zoomed out (9–17 % missed).
4. Cold and warm phases barely differ, so thumbnail decoding is not the bottleneck with a warm cache.

## Not covered / caveats

- Folder view Photo Wall and Honeycomb, and Recently Added: not run (the run was stopped early).
  Favourites (1 photo), Ratings (11) and History (3) are too short to scroll.
- Debug profile (`opt-level=1` for the crate). Release fps will be higher, but the relative ranking should hold.
- Scripted wheel at 12 notches/s; fast hand flicks (30–45/s) were not measured.
- The thumbnail cache was warm; a first visit after clearing the cache was not tested.

## Follow-up: Honeycomb with borders off

The same Honeycomb runs with `honeycomb.gap = borderless`:

| Zoom | With borders | Borderless |
|---|---:|---:|
| 100 | 31.7 fps | 48.2 fps |
| 350 | 62.4 fps | 115.0 fps |

The hexagon border costs half the frame rate. `SquareTile::snapshot_hexagon` (`src/grid/tile.rs`) builds a
new `append_cairo` stroke node for each tile on every snapshot, so GSK rasterises and uploads hundreds of new
Cairo surfaces per frame. The hexagon mask beside it is built once (`ensure_hex_mask`) and reused.
At zoom 100 the remaining cost (48 fps) is the live per-tile mask: tiles under 150 px skip the pre-masked
texture path (`CACHED_MASK_MIN_TILE_WIDTH`).

## Fix: separator cut into the hexagon (same branch)

The per-tile border pass is gone. The separator band is cut out of the photo itself: the live hex mask
(`ensure_hex_mask`) and the pre-masked raster coverage (`hex_coverage_map`, now keyed by separator width).
The gallery background shows through the gap. (Caching only the stroke node gave 62 → 76 fps at zoom 350,
not enough.)

| Zoom | Before | After |
|---|---:|---:|
| 100 | 31.7 fps | 42.0 fps |
| 219 | 61.1 fps | 115.6 fps |
| 350 | 62.4 fps | 106.1 fps |

Zoom 100 stays limited by the live per-tile mask (tiles < 150 px).

## Fix: pre-masked textures at every zoom

Small tiles (< 150 px) kept the live per-tile GSK mask, on the assumption that pre-masking hundreds of tiles costs
more than it saves. With the border pass gone, that is no longer true. `cached_mask_applies` now covers every zoom.

| Zoom | Before | After |
|---|---:|---:|
| 100 | 42.0 fps | 101.1 fps (cold 90, warm 115) |
| 219 | 115.6 fps | 116.3 fps |

## Fix: All Photos keeps stand-ins while the wheel scrolls

Cause (sysprof GTK marks + stack samples): late frames were GTK CSS revalidation, not PIC CPU time.
During wheel scrolling, each rebound All Photos tile whose thumbnail was not in RAM was blanked: paintable
cleared, `missing-thumbnail` class added and the placeholder shown, then all undone when the thumbnail arrived.
A scrollbar scrub already kept the previous picture as a stand-in. `preserve_grid_paintable_during_motion` now also
covers wheel scrolling (`gallery_scrolling()`). The All Photos settle (`refresh_visible_grid_tiles`) still clears any
stand-in that did not get its own thumbnail.

Probes ruled out along the way (zoom 100, idle machine): skipping the unload alone 81 fps, skipping badge refresh
78 fps, skipping the async request 85 fps. The Folder fast bind gave 104 fps.

| All Photos Grid | Before | After |
|---|---:|---:|
| zoom 100 | 79.1 fps (51 % missed) | 115.5 fps (4.9 % missed) |
| zoom 350 | 109.4 fps (12 % missed) | 117.3 fps (2.6 % missed) |

## Higher refresh rates

See [240HZ.md](240HZ.md) for what to re-measure and where time remains for a 240 Hz target.

## Real-world checks after the fixes (2026-12-16, HEAD `11d6fadf`)

**Visual (Xvfb, old build `4c581c02` against new):**
- Honeycomb zoom 219: 0.26 % of pixels differ, only antialiased hexagon edges. Gap width and colour unchanged.
- All Photos Grid zoom 100, frozen 1.2 s after a scripted scroll: every tile shows the same photo in both
  builds. No blanks and no leftover stand-ins.

**Fast flicks (36 wheel notches/s, Walk):**

| View | fps | Missed |
|---|---:|---:|
| All Photos Honeycomb 219, Photo Wall 219 | 117–118 | 2.6 % |
| All Photos Grid 100 / 219 | 109 / 103 | 12 % / 17 % |
| Folder Grid 100 | 108 | 13 % |
| All Photos Masonry 219 | 104 | 22 % |
| Folder Masonry 100 | 94 | 26 % |

**Large library (4TBP, 212,932 photos over NFS):** All Photos Grid 219 112 fps (2.2 % missed), the same at
36 notches/s 119 fps (1.8 %), Folder Grid 117 fps (2.5 %). Library size is not a factor.

**Cold thumbnail cache (empty `XDG_CACHE_HOME`, NEF originals on USB):** Folder Grid 219 112 fps (7 %),
All Photos Grid 219 101 fps (19 %, one 83 ms frame) while thumbnails generate.

**Release build** (`cargo run --release`): within a few fps of debug for the same cases (Folder Masonry
fast flick 95 against 94, All Photos Grid 111/106 against 109/103). The remaining cost is GTK style, layout and GPU
work, not PIC's Rust code.

**Masonry under fast flicks (open):** GTK marks show twice Grid's CSS validation (p95 6.2 ms against 2.2 ms)
and update phase (p95 9.9 against 4.9). Ruled out: re-parenting recycled tiles. Keeping pooled tiles parented
and hidden gave 97 then 78 fps against 95, so it was discarded. PIC-side signals in the stack samples: GObject
property reads through the `Properties`-derived getters (~3 %, every `photo.id()`/`path()` goes through
`ObjectExt::property`) and `SectionedFolderView::refresh` (~2.7 %). Neither is large enough alone. Next step if
this matters: find which style changes Masonry makes per frame (`GTK_DEBUG=css`/style-change tracing on one
recycled tile).

## Fast flicks again, 2026-12-26 (HEAD `4a0ab25a`)

Same screen and method, 36 notches/s, one run each. Library "New Test" (2,835 local photos, all present; thumbnails
made beforehand, Standard quality), because the Walk photos were not mounted. A library with missing photos measures
placeholders, so check that first.

| View | fps | Missed | Worst ms |
|---|---:|---:|---:|
| All Photos Masonry 219 | 119 | 1 % | 20 |
| Folder Masonry 100 | 119 | 2 % | 18 |
| Folder Grid 100 | 118 | 2 % | 19 |
| All Photos Grid 219 | 119 | 1 % | 18 |

Masonry's dip (104 and 94 fps on 2026-12-16) did not show here. The library differs, so this does not prove which
change removed it. (An earlier note here
blamed frames 250 ms apart on a covered window; they were the frame watch at rest, see below.)

## High quality thumbnails, 2026-12-28 (after `08cea39c`)

Walk library (High quality on), 36 notches/s, 1920x1080 at 120 Hz, real desktop. The runs with the fixes used a
scratch copy of the library and of its thumbnails. "Standard" is the same photos with 320 px thumbnails.

| View | High, before | High, after | Standard |
|---|---:|---:|---:|
| All Photos Grid 219 | 103-104 fps, 18 % missed | 115-116 fps, 5 % missed | 118 fps, 2 % missed |
| All Photos Masonry 219 | 104 fps, 21 % missed | 117 fps, 10 % missed | not run |

Cause: the 64 MB RAM cache holds about 58 High quality thumbnails, and scrolling asked for more than that. One Grid
run decoded 12,500 thumbnails for 730 photos (now 3,166); one Masonry run 9,583 (now 1,609). Fixes: warming ahead
looks no further than half of what the cache holds, and the walls no longer ask for a picture that is on screen.

**The benchmark itself was wrong since `b2c83d38` (2026-12-26).** Its scripted notches are not input, so the frame watch
could go to rest in the middle of a run: frames 250 ms apart. `WheelGlider::notch` now wakes it. Discard a run with
intervals over 200 ms. Real wheel scrolling was not affected.

A private display gives steady numbers without windows on the desktop, but hides part of the cost (High quality before
the fix: 117 fps there, 103 on the desktop): `mutter --headless --wayland --no-x11 --virtual-monitor 2560x1440@120`
in `dbus-run-session` with its own `XDG_RUNTIME_DIR`.

## Masonry at the smallest zoom, 2026-12-28 (after `d872c92d`)

All Photos Masonry, zoom 100, High quality, 36 notches/s.

| Where | Before | After |
|---|---:|---:|
| Private display, simulated pointer resting on the photos (one run each) | 102 fps, 24 % missed | 115 fps, 7 % missed |
| Real desktop, three runs each, alternating | 113, 108, 109 fps | 115, 112, 106 fps |

On the desktop the difference is within the spread between runs. Earlier desktop runs the same day also fell to 85-88 fps
with either size step; that did not come back in these six runs and is not explained.

- **Size step 150.** The smallest zoom needs 150 px but got 213 px thumbnails (step 192). It now gets 160 px: 44 % fewer
  bytes to upload, and about 430 instead of 244 fit the RAM cache; about 190 are on screen.
- **Highlight.** Every photo sliding under the pointer was restyled (`Validate CSS` 0.4 to 2.4 ms a frame, measured in
  Grid). The walls now highlight the photo under the pointer once the scroll settles.
- **Open:** All Photos Grid at zoom 100 loses more to the pointer (120 to 98-104 fps on the private display). Its themes'
  `:hover` rules are part of it (105 without them); ignoring the pointer altogether gives 110.
- `sysprof-cli` asks for the administrator password, also with `--no-perf`.

## Every frame of mouse-over, scroll, zoom and opening, 2026-12-30 (`3f71ec73`)

Private display at 120 Hz, All Photos, zoom 219, High quality, one run each. The pointer, wheel and keys were real input
events through `org.gnome.Mutter.RemoteDesktop` on the private session bus; `GDK_DEBUG=frames` prints each frame. fps:

| | Grid | Masonry | Photo Wall | Honeycomb |
|---|---:|---:|---:|---:|
| Mouse over tiles, slow and fast | 120 | 118-120 | 119-120 | 120 |
| Wheel, 12 notches/s | 119 | 111 | 120 | 119 |
| Wheel, 36 notches/s | 74-75 | 93-96 | 119-120 | 109-118 |
| Zoom | 122 | 120 | 121 | 120 |
| Open, next photo, close | 111-119 | 120-121 | | |

Against the build of 2026-12-27, in turn, 36 notches/s: Grid 80-93 (was 61-75, two runs each), Masonry 93-96 (was 58-65,
one run). Grid now has no `:hover` rules of the themes' own. The first mouse-over of a session cost one frame of 40-65 ms
in two of four runs.

## All Photos Grid, 2026-12-30 (after `e21162ab`)

Real desktop, Walk library, High quality, zoom 219, 1920x1080 at 120 Hz, 36 notches/s, two runs each, in turn. fps:

| | New photos | Same photos again | Further down |
|---|---:|---:|---:|
| All Photos Grid, before | 83-87 | 86 | 66-67 |
| All Photos Grid, after | 107-108 | 106-107 | 91-94 |
| Grid by folder | 111-113 | 116-117 | 109 |
| All Photos Masonry | 102 | 116-119 | 106-112 |

Not the cause: the theme (Standard is 3-4 % faster than Studio Colours) and, on the private display, High quality.
Two causes, both paid for with every tile a scroll recycles:

- **A tooltip on the file name nobody could see** (15 % of the GTK thread). The label takes no pointer, so the tile's own
  tooltip shows; but setting one makes GTK look up what is under the pointer. Removing it alone gave 87, 91 and 77 fps.
- **A selection mark and a warning button on every tile.** GTK restyles all parts of a recycled tile. They are now built
  when a photo needs them, as folder tiles already did.

`perf` works on a running PIC without a password: `perf record -e cpu-clock:u -F 1500 -t PID --call-graph fp
--user-callchains`; without `--user-callchains` the system refuses.

## Every layout maximised, and Grid on PIC's own surface, 2026-12-30 (`1cee2832`)

As above, window 2560x1408, two rounds; range of the runs, fps. "New" is the first pass over photos, "again" scrolls back
over them.

| | All Photos, new | again | By folder, new | again |
|---|---:|---:|---:|---:|
| Grid | 83-95 | 105-106 | 89-100 | 115-116 |
| Photo Wall | 111-113 | 118 | 106-111 | 117 |
| Masonry | 85-90 | 113-114 | 82-89 | 114-116 |
| Honeycomb | 78-89 | 115 | 76-80 | 114-117 |

Is it worth drawing All Photos Grid on `SectionedFolderView` too, as every other view is? Tried behind a switch and
measured in turn, two runs each: 94-103 fps new and 115-117 again, against 91-97 and 106-108 on `GtkGridView`. Dropped:
5-9 fps, under fast flicks only. The switch was small (one range without a heading for ungrouped photos); selecting,
arrow keys, opening, returning and zooming worked, and the photos sat closer together (`grid_metrics_for` caps the gap at
54 px). Not tried: rubber band, dragging, Compare, large libraries. The slowest views already use that surface.

## New photos coming in: two ideas without a clear gain, 2026-12-30 (`bf078eb3`)

Masonry in All Photos, maximised, runs in turn, fps. "Further" is new photos further down.

| | New | Again | Further |
|---|---:|---:|---:|
| As it is | 84, 84 | 114, 114 | 88, 88 |
| At most 3 finished thumbnails a frame | 97, 86 | 112, 109 | 94, 74 |
| 64 MB thumbnail RAM cache (as it is) | 93, 87, 85 | 115, 114, 114 | 87, 89, 88 |
| 192 MB | 89, 86, 96 | 115, 115, 116 | 87, 89, 92 |

- The limit: one frame of 83-89 ms in each run, none without it.
- The cache: peak memory 793 against 653 MB. Loads of new photos fell from 928 to 714 (about 700 different photos), so
  loading a photo twice is not what costs the frames.
- Profile, user time only: about a quarter of the long frames in Masonry is copying thumbnails to the GPU, a fifth GTK
  restyling. Honeycomb has no single cause. Waiting in the kernel or the driver was not measured.
