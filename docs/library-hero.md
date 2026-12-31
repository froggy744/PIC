# Library Hero (#286)

The hero is the wide photograph area at the top of the cinematic Library
Home, beside the PIC logo, the title and the Browse Photos / Continue
Editing / Hero options buttons. Settings > Interface > **Index page** shows it
as a honeycomb (the default, #327) or in blocks; the choice is kept per library
(`settings.index-page`, `src/library_home/look.rs`). The Scrapbook theme has its
own Home. The data is in `src/db/library_home.rs`.

## Honeycomb

Code: `src/library_home/comb.rs` (pure: where the hexagons are and which photo
goes in which), `arrange.rs` (the page), `mosaic.rs` (the tiles).

- The comb is as high as the page and runs off its top and right edge; the
  bottom row stays whole. The Explore your library cards are small hexagons
  under the buttons. A page narrower than 760 px has a band of two rows
  between the text and the cards.
- **Nothing chosen:** every hexagon shows another photo: favourites, recently
  added, recently edited. Shuffle Hero changes their order.
- **One chosen photo** (Set as Hero, or a Library Hero album with one photo)
  goes across all hexagons.
- **Several chosen photos** come first, in the whole hexagons in the middle;
  library photos fill the others. This differs from blocks on purpose (owner,
  2026-12-31).
- No photo comes twice; a hexagon without one stays faintly visible.
- The corners follow Honeycomb roundness.

In both looks the photo under the mouse does what Mouse over photos says (#329),
and a click opens it in the viewer, with the other large photos beside it.

The rest of this page is about blocks, unless it says otherwise.

## What it shows

- **Single photo**: a cinematic photo (aspect 1.6–2.8, so 16:10, 16:9 and
  mild panoramas) fills the right of the hero, from 38% of its width.
- **Collage**: otherwise up to three photos share the same area in equal
  panels side by side, split by straight vertical 2 px gaps in the page
  colour (theme-aware), on whole pixels. The primary photo takes the middle
  panel of three, or the right of two.
- With only one usable photo that is not cinematic, it fills the single area
  on its own. With none, the hero shows the page colour.

Every photo is scaled to *cover* its area and centred, so it keeps its
proportions and is cropped, never stretched, padded or blurred (the old
blurred portrait backdrop is gone). The left block behind the logo, title
and buttons is plain page colour with no fade. The photo block starts at
38% of the hero width, or 40 px after the text block if that ends later
(but the photos always keep at least 40% of the width), and has the hero's
16 px rounded corners on all four sides. Only the faint bottom shade
remains. The hero height, branding and buttons are unchanged.

### Sharpness

The hero and four Explore your library cards show cached thumbnails first.
`library_home/preview.rs` requests enough pixels to cover each area after
orientation, rotation and recipe geometry, including HiDPI scaling. Two
background jobs can run at once, with hero panels first. A resize keeps the
current image until a result at least as large in both dimensions arrives.

Home reads local and network originals through the existing photo decoders.
RAW photos use embedded previews only. If a source is offline or unreadable,
Home keeps the stand-in and can retry on refresh or an availability change.
`PICASA_TRACE=1` logs target, decoded and displayed dimensions under `PIC_HOME`.

## How it is chosen

`hero::compose`, in order:

1. **Pinned** (Set as Hero): exactly the pinned photos: one
   alone (cropped to fill, whatever its shape), two or three side by side.
2. **Library Hero album**: with one to three photos, exactly those photos,
   the same way. With more, its first cinematic photo alone, otherwise three
   of its photos (in Shuffle Hero order).
3. **Automatic** (nothing pinned, empty album): the existing library
   ranking (clean preview, landscape suitability, favourite, closeness to
   16:9, resolution) over Favourites, Recently Added and Recently Edited; a
   cinematic photo stands alone, otherwise the top three share a collage.

The issue asked for chosen photos to be topped up to three from the
library; the owner chose instead (2026-12-07) that the hero shows exactly
what was chosen: 1 photo shows 1, 2 show 2, 3 show 3. Library photos appear
only in the automatic choice.

A composition never repeats a photo. Only photos with a cached preview take
part. A cached photo remains eligible while its original is offline.

## Storage (per library database)

- `settings.library-hero-photo-id`: the pin. The original single-id value
  written by "Set as Library Hero" is read unchanged (no migration step);
  a pinned composition is `id,id,id`, primary first, at most three.
- `settings.library-hero-shuffle`: Shuffle Hero's seed (absent = default).
- `albums.system = 'library-hero'`: the **Library Hero** album, a normal
  manual album (photo references in `album_photos`, no file copies) created
  the first time it is needed. If the user already has an album named
  "Library Hero", theirs keeps the name and the system album becomes
  "Library Hero (2)". `db::rename_album` and `db::delete_album` refuse
  system albums; the sidebar shows no Delete menu and the album card no
  Rename entry for them. Adding, removing and multi-selection work as for
  any album.

Each library has its own database, so the album, pin and shuffle all
follow the active library; Home's worker clears its preview cache when the
library changes.

Home loads at most 16 Hero-album previews per refresh (`HERO_ALBUM_SAMPLE`),
however large the album is: newest additions first, or a seeded permutation
of the whole album after Shuffle Hero.

## Controls

- Photo menu, in its own section: **Add to Library Hero** (the selection)
  and **Set as Hero** (pins the clicked photo plus up to two more selected
  ones). Both are hidden for photos opened from outside the library. To
  undo a pin, use **Reset to Automatic** in the hero options.
- Hero options button (image icon, beside Continue Editing): **Shuffle
  Hero** (disabled while pinned; in the honeycomb only while one photo is
  spread), **Open Hero Album** (creates it if
  needed), and **Reset to Automatic** (clears pin and shuffle; the album
  keeps its photos). There is no Pin Hero entry and no Start on Home pin
  button on Home (removed 2026-12-07); Start on Home is in Settings ▸
  Interface.

## Tests

- `library_home::preview::tests` covers device sizing, crop detail, late
  results, refresh and missing files.
- `home_upgrades_hero_and_all_four_card_stand_ins` checks the delivered
  image sizes on a GTK display.
- `library_home::hero::tests` and `library_home::comb::tests`: choice rules
  and places, for many window sizes.
- `the_index_page_changes_between_honeycomb_and_blocks` and
  `the_large_photos_zoom_and_open` (display).
- `db::home_tests::library_hero_*`: old pin value, pinned compositions,
  album creation, name clash, rename/delete refusal, removal, trash,
  sampling, shuffle and reset.
- `home_page_sections_navigation_and_favorite_refresh` (display): the hero
  options menu reaches the window's handler.
