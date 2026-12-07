# Library Hero (#286)

The hero is the wide photograph area at the top of the cinematic Library
Home, behind the PIC logo, the title and the Browse Photos / Continue
Editing / Start on Home buttons. Code: `src/library_home/hero.rs` (choice
and drawing), `CinematicHome::show_hero` in `src/library_home.rs`, and the
data in `src/db/library_home.rs`.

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
blurred portrait backdrop is gone). The left 38% behind the logo, title and
buttons is plain page colour, and the photographs start there with a
straight edge: there is no left-to-right fade (removed on the owner's
request). Only the faint bottom shade remains. The hero height, outer corner
radius, branding and buttons are unchanged.

## How it is chosen

`hero::compose`, in order:

1. **Pinned** (Set as Hero, Pin Hero): one pinned photo stands alone,
   whatever its shape (cropped to fill); two or three lead a collage, topped
   up from the Hero album, then from the library.
2. **Library Hero album**: its first cinematic photo; otherwise a single
   photo in the album stands alone (cropped to fill), and two or more share
   a collage topped up from the library.

The issue asked for a lone non-16:9 photo to go into a three-photo
collage; the owner chose instead (2026-12-07) that one chosen photo always
shows alone, so the library only tops up a choice of two.
3. **Automatic**: the existing library ranking (clean preview, landscape
   suitability, favourite, closeness to 16:9, resolution) over Favourites,
   Recently Added and Recently Edited; a cinematic photo stands alone,
   otherwise the top three share a collage.

A composition never repeats a photo. Only photos with a cached preview take
part (the same cache and worker Home already uses): missing, offline and
corrupt files simply drop out, and no original or RAW file is decoded.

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

- Photo menu: **Add to Library Hero** (the selection), **Set as Hero** (pins
  the clicked photo plus up to two more selected ones), and **Use Automatic
  Library Hero** when a pin or shuffle is set. Both hero entries are hidden
  for photos opened from outside the library.
- Hero options button (image icon, beside the Start on Home pin): **Pin
  Hero / Unpin Hero** (keeps exactly what is shown), **Shuffle Hero**
  (disabled while pinned), **Open Hero Album** (creates it if needed), and
  **Reset to Automatic** (clears pin and shuffle; the album keeps its
  photos).

## Tests

- `library_home::hero::tests`: choice rules, panel geometry and a pixel test
  of the drawing (no padding, page-coloured gaps and text side).
- `db::home_tests::library_hero_*`: old pin value, pinned compositions,
  album creation, name clash, rename/delete refusal, removal, trash,
  sampling, shuffle and reset.
- `home_page_sections_navigation_and_favorite_refresh` (display): the hero
  options menu reaches the window's handler.
