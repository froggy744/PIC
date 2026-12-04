# Appearance Themes

> **PIC V1 guide.** Screenshots show the supplied V1 interface.

Themes are plain folders on disk — nothing is hardcoded in the app. The
appearance picker (Settings → Themes, also reachable from the header-bar
sun/moon button) rescans the theme folder every time it is shown, so a new
theme appears without restarting.

## Location

```
<app folder>/themes/<theme-id>/theme.css
```

The app resolves `themes` relative to its working directory, exactly like
the `images/` runtime folder; if the folder is not found there it falls back
to the path next to the executable, so the binary works from any launch
directory. The shipped themes live in the repository at `themes/` and
`cargo build` (via `build.rs`) and the packaging scripts both stage them
next to the binary.

## Theme folder

| File | Required | Purpose |
|------|----------|---------|
| `theme.css` | preferred | The stylesheet. |
| any single `*.css` | fallback | Used only when `theme.css` is absent and it is the **only** stylesheet in the folder. |
| anything else | optional | Extra files (images, notes, backups) are ignored. |

A folder with several stylesheets and no `theme.css` is rejected on purpose,
so a stray backup copy cannot break discovery.

## Metadata header

The display name and behaviour flags come from a comment at the very top of
the stylesheet:

```css
/* picasa-theme
   version: 1
   name: Deep Ocean
   dark: false
   mode: overlay
*/
```

| Key | Values | Default | Meaning |
|-----|--------|---------|---------|
| `version` | `1` | — | Theme contract version of this file. Unknown keys are ignored; current contract is 1. |
| `name` | any text | folder name, humanized | Label shown in the picker. |
| `dark` | `true`/`false` (also `yes`/`on`/`1`) | `false` | Describes whether the theme palette is dark. It also controls the header icon. |
| `color-scheme` | `theme` or `system` | `system` | `system` follows GNOME's preference for light palettes. `theme` pins light palettes to light GTK/libadwaita chrome. Dark palettes always force dark chrome and a dark lightbox backdrop. |
| `mode` | `overlay` or `base` | `overlay` | `base` marks the one theme that is always loaded beneath every overlay theme (the shipped iDark). |
| `window-controls` | `native` or `traffic-light` | `native` | `traffic-light` replaces the native GTK minimize/maximize/close buttons with the app's gel-style traffic lights while the theme is active; style them via `button.traffic-light-*` (see the template). |
| `corner-style` | `user`, `rounded`, `balanced`, or `square` | `user` | Sets the corner style while the theme is active. `user` follows the saved default in Settings → Interface → Corner style. |

The header only counts as metadata when its first line contains the marker
`picasa-theme`; ordinary licence comments are ignored.

## Identity and persistence

- The **theme id** is the folder name — it is what gets saved to the settings
  database. Renaming a folder makes the saved selection fall back to
  `standard`, then to the first theme found.
- The **display name** is free to change at any time via the metadata header.
- If `themes` is missing entirely the app runs on the stock GTK
  appearance.

## Layering

Display providers use the following priorities relative to GTK's
`STYLE_PROVIDER_PRIORITY_APPLICATION` (higher priority wins):

| Offset | Providers |
| --- | --- |
| 0 | Embedded base; the discovered base theme, installed afterwards |
| +1 | Most selected theme overlays |
| +2 | Metadata layout, edit mode and bookshelf background |
| +3 | PIC family, Terminal, iDark and selected other overlays; album components |
| +4 | Legacy square-corner rules |
| +5 | Photo Wall, sidebar resize and Library dashboard |
| +6 | Search status and theme picker |
| +7 | Scrapbook overlay |
| +8 | Photo notes |
| +10 | Platform typography |
| +11 | Screensaver controls |
| +12 | Header and InfoBar action controls |
| +13 | User-selected corner style |
| +14 | Sidebar actions |
| +15 | Quick filters |

Rules are scoped to their components; a higher-priority provider only affects
matching properties. At equal priority GTK's selector specificity and provider
installation order matter. Album component CSS is installed when the Albums
view is built, and a later theme switch can install a new overlay at the same
priority. Some widgets also install local or feature-specific providers. The
selected iDark base receives an additional foreground copy at +3; other base
themes do not. See `src/css/mod.rs`, `src/window/theme.rs` and the relevant
component for the authoritative installation details.

## Shipped themes

Theme folder names are stable saved ids. The current shipped folders are
`standard`, `iDark` (base), `Picasa-3`, `teal`, `glass`, `tron`, `archive ledger`,
`retro`, `velvet-dusk`, `GBand`, `GbandV2`, `Bright Studio`, `Premium Studio`,
`RetroPC`, `aurora`, `frappe`, `grey`, `lars`, `latte`, `macchiato`, `nord`,
`tokyo night` and `ww`. The picker reads their display names from metadata.

### Christmas collection

Settings → Themes lists these in their own **Christmas Collection** section,
directly below the Main section, in the order Evergreen, Cranberry, Frost.

Three seasonal themes share one structure (the template's selector coverage
with the PIC Pro typography, spacing and geometry) and differ only in palette:

| Folder | Name | Chrome | Accent |
|--------|------|--------|--------|
| `christmas-evergreen` | Christmas Evergreen | Forest-green sidebar, toolbar and header (dark) | Champagne gold; cranberry folder marker and favourites |
| `christmas-cranberry` | Christmas Cranberry | Red velvet `#8E1F31` to `#3A0913`, cranberry panels and dialogs (dark) | Champagne gold `#E3C27D`; evergreen folder marker |
| `christmas-frost` | Christmas Frost | Midnight-blue to icy-blue sidebar, pale silver toolbars (light) | Icy blue |

The editor preview stays neutral grey in all three. Evergreen and Frost also
keep a neutral grey gallery. Cranberry is styled as premium Christmas packaging
with three surface families. Browsing pages (grid, folders, Albums, Library
home) are festive ivory `#F7EDE4` with printed-photo tiles `#FFF5EB`, blush
Library panels `#E8D6D3` / `#D4B9B2`, headings `#5A1822`, secondary text
`#7B5A57` and faint golden corner snowflakes (`assets/gallery-snow-*.svg` on the
fixed `.pic-gallery-scroller`). Chrome (sidebar, headers, InfoBar, editor
toolbar and controls) is burgundy velvet with a static fairy-light garland
(`assets/toolbar-lights.svg`), champagne-gold separators, golden sidebar icons,
a photographic garland (`assets/sidebar-decoration.png`) and a holly sprig.
Viewing surfaces stay neutral dark: lightbox and fullscreen viewer `#141414`
(transparent-PNG matte `#181818`) and the editor canvas surround `#161616`.
The editor root carries `.edit-mode-root`, so a theme can own the surface
behind the editor toolbar's margins; Cranberry paints it cranberry, keeping the
toolbar's rounded corners.
The Library page installs its panel CSS above this theme's priority, so the
panel colour is painted with inset box-shadows. Destructive buttons stay red
and window controls stay native.

Each folder also ships a static, transparent sidebar decoration in
`assets/sidebar-decoration.svg` (a lit tree, pine with ribbon and ornaments,
frosted pine with a lantern). Like Scrapbook, these themes are loaded from
their stylesheet's path so relative `url("assets/...")` paths resolve; the
list lives in `loads_theme_assets_from_folder` (`src/window/theme.rs`), and a
unit test fails if a shipped theme uses `assets/` without being on it. The art
sits in 112 px of reserved padding at the bottom of the sidebar, below the
rows, so it never covers text, scrolling or controls. The compact rail and
immersive overlay have no decoration.

## Authoring tips

- **Start from the community template: `docs/theme-template/`** — a complete,
  commented theme with every selector the app exercises (surfaces, photo
  tiles, sidebar selected + scroll-follow marker, segmented toggles, info
  bar, context menu). Copy it to `themes/<your-id>/` and recolor the
  palette block. See its README for the three-step install.
- `themes/standard/theme.css` is the shortest real example: it resets the
  dark base back to the stock libadwaita look.
- `themes/teal/theme.css` shows a recolored appearance palette.
- Always style the scroll-follow folder marker
  (`.navigation-sidebar row.sidebar-scroll-location`) and the segmented
  toggles (`.crop-aspect-button:checked`, `.crop-orientation-row button:checked`,
  `.collage-layout-tile:checked`, `.collage-tabs > button:checked`) — they are
  separate mechanisms from `row:selected` and otherwise fall through to the
  built-in base theme's styling.
- **Always neutralize the search entry's own background**: the inner
  `GtkSearchEntry` paints its system view background over the themed wrapper,
  which produces light-on-light or dark-on-dark text depending on the
  system appearance. Keep `.search-field entry { background: transparent;
  color: <your contrast color>; caret-color: <same>; }`.
- **GTK CSS is not web CSS.** Unsupported properties (width, height,
  transform, filter values other than blur(), flex/grid, …) produce parser
  warnings and are silently dropped. Use min-width/min-height, and build
  hover "lifts" from box-shadow instead of transforms.
- The metadata block must be the **first comment in the file**; only that
  block is parsed.
- Themes only style widgets; layout and behaviour live in the app. After
  editing a theme, switch to another theme and back to reload the stylesheet.
  Reopening Settings → Themes rescans discovery; selecting the active theme
  is a no-op.

## Gallery and album components

Photo Wall and Masonry use a provider above the appearance theme to keep tiles
borderless and selection outlines inset. Both use `@accent_bg_color`; Photo
Wall stays square-edged, while Masonry follows the user's **Corner style**.

The **Settings → Interface → Corner style** choice sets the application-wide
default: **Balanced** (default) uses restrained 5–8px radii,
**Rounded** defers to the selected theme's softer geometry, and **Square**
flattens photo tiles and most PIC controls. Native window buttons and
decorative framed album art are left to the system/theme. PIC reads the
legacy `thumbnail-square-corners` preference only when no new choice exists,
so users who enabled Square explicitly retain that choice.

Shared album component styles use
`@theme_fg_color` and `@accent_bg_color` for plain covers. Framed album covers
and bookshelf artwork are discovered independently under `images/theme/`.
See the [template README](theme-template/README.md#album-cover-and-bookshelf-assets)
for current asset paths, row geometry and refresh guidance.

The Albums page has Grid, Bookshelf and Cover Flow layouts. Cover Flow reflects
the composited album cover, including its selected frame. Bookshelf row themes
may set `reflection_strength=0.0` through `1.0` in their `theme.conf`; zero
disables the effect, and missing or invalid values default to zero. The app
clips the reflection to the space below `surface_y` and keeps album labels in
front of it. The shipped marble, darkwood and single row themes enable it.
Appearance themes can style `.albums-coverflow`, `.albums-coverflow-name`,
`.albums-coverflow-count`, and `.albums-bookshelf-reflection` using GTK CSS.

## V1 theme gallery and screenshots

PIC V1 includes multiple distinctive appearance choices, from restrained desktop palettes to more expressive themes. Themes change the visual treatment of bars, surfaces, buttons, selected rows and editor controls; album-cover and bookshelf artwork can be configured separately. The [community theme template](theme-template/README.md) explains custom CSS and asset discovery.

![PIC V1 — theme-PIC Default Official](../screenshots/screenshots-V1/theme-PIC%20Default%20Official.jpg)

![PIC V1 — theme-PIC Dark-Official](../screenshots/screenshots-V1/theme-PIC%20Dark-Official.jpg)

![PIC V1 — theme-standard-gtk4](../screenshots/screenshots-V1/theme-standard-gtk4.jpg)

![PIC V1 — theme-snow leopard](../screenshots/screenshots-V1/theme-snow%20leopard.jpg)

![PIC V1 — theme-nord](../screenshots/screenshots-V1/theme-nord.jpg)

![PIC V1 — theme-terminal](../screenshots/screenshots-V1/theme-terminal.jpg)

![PIC V1 — theme-lcars](../screenshots/screenshots-V1/theme-lcars.jpg)

## Follow the white rabbit

Choose the **Terminal** appearance theme and open screensaver settings. Two bonus styles become available: **Matrix Rain** (animated Katakana rain without photos) and **Matrix Ken Burns** (green-tinted photos, Katakana streams and slow pan and zoom). These choices appear when Terminal is active.

![PIC V1 white rabbit Easter egg](../screenshots/screenshots-V1/easter%20egg.jpg)
