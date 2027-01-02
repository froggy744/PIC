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
| `accent` | `theme` or `user` | `theme` | `user` adds a panel to Settings → Themes where the user picks the accent colour; a pick also selects the theme. See Accent colour below. |
| `surfaces` | `theme` or `user` | `theme` | `user` adds two panels to Settings → Themes where the user picks the colour of the panels and of the background. See Panel and background colour below. |
| `layer` | `overlay`, `above-editor` or `above-library` | `overlay` | Where the stylesheet sits among PIC's own CSS (see Layering): `overlay` +1; `above-editor` +3, above the shared editor defaults, for themes that style the edit toolbar and panels; `above-library` +7, above the Library home layout. |
| `features` | comma list of `scrapbook`, `own-screensaver-style`, or `none` | `none` | `scrapbook` shows the paper decorations, the scrapbook Library home and inspector actions. `own-screensaver-style` makes the screensaver remember a style of its own for this theme. |
| `picker-group` | `main`, `christmas` or `auto` | `auto` | Section of Settings → Themes. `auto` lists the theme under Light or Dark by its `dark` flag. A theme with `accent: user` or `surfaces: user` is shown in "Design your own" instead, in the order of the sections. |
| `picker-order` | whole number | none | Position within the Main or Christmas section; themes without one follow. |

A theme folder that leaves out `layer`, `features` or `picker-group` gets the
value PIC gave its folder name before these keys existed (for example
`Terminal` keeps its own screensaver style, `OLED` sits at +3), so older
custom themes behave as before. The shipped themes state every key; the table
is `legacy_defaults` in `src/css/theme_discovery.rs`.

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
| -1 | Named-colour defaults: quick filters (`pic_filter_*`), toolbar actions (`pic_toolbar_*`), thumbnail marks (`pic_thumb_*`) |
| 0 | Embedded base, with named defaults for colours drawn by single rules or code (`pic_page_fill`, `pic_panel_*` (surface, text and accent of the sidebar, tools panel and Properties), `pic_sidebar_divider`, `pic_sidebar_divider_hover`, `pic_photostrip_edge`, `pic_player_*` (the video player), `pic_compare_bg`, `pic_page_light` (define it, in any colour, to have the window's own background painted behind the viewer and Compare, and leave those clear), `pic_choice`, `pic_drop_target`, `pic_overlay_frame`, `pic_dashed_frame`, `pic_frame_edge`, `pic_loading_dot`, `pic_editor_button_*`, `pic_format_button_edge`, `pic_selected_focus`, `pic_slider_handle`, `pic_auto`, `pic_photo_pointed` and `pic_photo_pointed_line` (round the photo or album cover under the pointer: the sidebar's row highlight, five times as strong, and the page's colour for the thin line inside; default halfway from `theme_bg_color` to `theme_fg_color`), listed in `src/css/base.css`; `pic_row_highlight`, the highlight under the pointer in the sidebar and right-click menus, has no default: without it the highlight is a tint of the text colour); the discovered base theme, installed afterwards |
| +1 | Most selected theme overlays |
| +2 | Metadata layout, edit mode and bookshelf background |
| +3 | Themes with `layer: above-editor` (PIC Default, PIC Dark, Terminal, Monochrome Studio, Windows Old Screen, iDark, Darkroom, Studio, Studio Colours); album components |
| +4 | Legacy square-corner rules |
| +5 | Photo Wall and the marks round the pointed and the chosen photo in every view, sidebar resize, header round buttons, gallery scrollbar, editor sliders and Library home |
| +6 | Search status and theme picker |
| +7 | Themes with `layer: above-library` (Scrapbook) |
| +8 | Photo notes, InfoBar zoom, editor buttons, Compare, Settings, Activity popover, the user's accent colour and the dark-desktop brand dot |
| +10 | Platform typography |
| +11 | Screensaver controls |
| +12 | Header and InfoBar action controls |
| +13 | User-selected corner style |
| +14 | Sidebar actions |
| +15 | Quick filters (geometry and resets; colours from `pic_filter_*`) |
| +16 | Thumbnail marks (geometry; colours from `pic_thumb_*`) |
| +17 | Right-click menu items (no hover fill of their own; the highlight is drawn) |

Rules are scoped to their components; a higher-priority provider only affects
matching properties. At equal priority GTK's selector specificity and provider
installation order matter. Album component CSS is installed when the Albums
view is built, and a later theme switch can install a new overlay at the same
priority. Some widgets also install local or feature-specific providers. The
selected base theme receives an additional foreground copy at its `layer`
when that is not `overlay` (iDark: +3); otherwise nothing is added above it. See `src/css/mod.rs`, `src/window/theme.rs` and the relevant
component for the authoritative installation details.

### Accent colour

A theme with `accent: user` (Darkroom) lets the user pick its accent. PIC then
redefines three named colours above the theme: `accent_bg_color` (the picked
colour as picked; only one that would vanish into the panels is changed),
`accent_fg_color` (text on it) and `accent_color` (accent-coloured text and
icons). Define all three in the theme as its default accent, and use only
these names in its rules: a rule with its own colour name keeps the old
accent. The choice is saved per theme as `theme-accent-<id>`; the colour maths
is in `src/css/accent.rs`.

### Panel and background colour

A theme with `surfaces: user` (Studio Colours) lets the user pick the colour of
its panels and of the background. From the two picks PIC works out the named
colours below and redefines them above the theme, so the theme must define all
of them as its own default and use only these names in its rules: a rule with a
fixed colour can end up unreadable on what was picked. A dark background makes
GTK's own widgets and the viewer dark too.

| Names | Used for |
| --- | --- |
| `page_bg`, `page_bar`, `page_raised` | the background, bars, and menus, dialogs and cards |
| `page_sun`, `page_glow`, `page_shade` | the light over the background |
| `page_fg`, `page_soft`, `page_line` | text, secondary text and thin lines on it |
| `solid_bg`, `solid_hover`, `solid_fg` | main buttons and what is chosen on the background |
| `panel_bg`, `panel_fg`, `panel_soft` | the panels, their text and secondary text |
| `panel_paint` | what the panels are painted with: `panel_bg`, or `transparent` if the user picked that; then `panel_bg` is the background's colour, for panels that lie over a photo |
| `panel_chosen`, `panel_chosen_fg`, `panel_auto` | what is chosen on a panel, its text, and what RAW Auto chose |
| `page_brand`, `panel_brand` | the blue dot of the PIC logo on the page and on a panel |

The picks are saved per theme as `theme-panel-colour-<id>` and
`theme-background-colour-<id>`; the colour maths is in `src/css/surfaces.rs`.

### Themes with floating panels

Studio Colours leaves a gap round every panel. These style
names let a theme keep photos and pages clear of its panels; PIC sets no rule
of its own on them:

| Name | What it is |
| --- | --- |
| `.pic-gallery-scroller.photos-to-edge` | the photo area in Photo Wall and Honeycomb, whose photos fill it to the edge |
| `.pic-gallery-scroller.photos-masonry` | the photo area in Masonry, which has 8px of its own |
| `.lightbox-view` | the viewer; padding keeps the photo clear of the panels, so give it the page's background too |
| `.scrapbook-inspector.over-photo` | Properties in the viewer, which lies over the photo |
| `.collage-panel` | the Collage editor's side panel |
| `window.immersive` | set in Immersive Mode, where photos reach the window's edge |

`.compact-sidebar-dock > box` also matches the narrow sidebar's drag handle:
write `:not(.compact-resize-handle)`, or the handle covers the buttons.

### Quick filter colours

The quick filter panel's provider sits at +15 so its geometry beats theme button styles; it sets no colours of its own. It reads named colours whose defaults sit at -1, below every theme, so a theme recolours the panel with `@define-color` in its `theme.css`:

| Name | Default | Used for |
| --- | --- | --- |
| `pic_filter_surface` | `transparent` | the panel's background |
| `pic_filter_hover_bg` | `alpha(@theme_fg_color, 0.09)` | hovered buttons and choices |
| `pic_filter_active_fg` | `@accent_color` | active filters, checked buttons, the pin |
| `pic_filter_focus` | `@accent_color` | keyboard focus outline |
| `pic_filter_separator` | `alpha(@theme_fg_color, 0.18)` | lines between filter buttons |
| `pic_filter_dim_fg` | `alpha(@theme_fg_color, 0.7)` | the summary's dim text |

Rule (candidate 51): a shared provider above the themes sets geometry only and takes its colours from named colours like these. Source: `src/css/components/quick_filter_colours.css`.

### Toolbar actions

The icon buttons of the top header tools and the bottom InfoBar (and the
actions moved into their More menus) are **toolbar actions**, built by
`src/toolbar_action.rs`. Their provider, `toolbar_actions.css`, sits at +12,
above every theme, and owns their geometry: a 34×34 box, a 16 px symbolic
glyph, a 4 px gap between neighbours, vertical centring in the bar, and a 6 px
radius (the Corner Style setting may change it). The InfoBar Rating button is
wider because it shows the rating; its height is the same. A theme cannot
change this geometry; it keeps owning the bar itself (height, background,
text colour), and the buttons stay centred whatever the bar height.

Toolbar actions are flat by default. A theme may give them an appearance of
its own with these named colours, whose defaults sit at -1, below every theme
(`currentColor` is the bar's text colour at the button):

| Name | Default | Used for |
| --- | --- | --- |
| `pic_toolbar_bg` | `transparent` | the resting button surface |
| `pic_toolbar_border` | `transparent` | the resting 1 px border |
| `pic_toolbar_hover_bg` | `alpha(currentColor, 0.10)` | hovered buttons |
| `pic_toolbar_active_bg` | `alpha(currentColor, 0.16)` | pressed buttons |
| `pic_toolbar_checked_bg` | `alpha(@accent_bg_color, 0.19)` | checked toggles, open menus, Properties shown |
| `pic_toolbar_checked_border` | `alpha(@accent_bg_color, 0.32)` | their border |
| `pic_toolbar_focus` | `@accent_bg_color` | keyboard focus outline |

Rules on `.photo-action-button`, `.favorite-btn`, `.rating-btn` or
`.one-to-one-btn` that set a background, border, radius or size have no effect
on the bar buttons; use the colours above. Image-level rules (for example
`.favorite-btn.active image { color: … }`) still apply. Native window controls
are not toolbar actions and stay theme/native owned. Check a theme with
`scripts/test-toolbar-actions.sh [SCREENSHOT_DIR] [THEME…]`.

### Video player

The player lies on the picture, just above the InfoBar, and has the InfoBar's
colours. Its provider, `clip_player.css`, reads these named colours:

| Name | Default | Used for |
| --- | --- | --- |
| `pic_player_bg` | `@window_bg_color` | the bar, the big Play button and messages (drawn slightly see-through, so name a solid colour) |
| `pic_player_fg` | `@theme_fg_color` | icons, times and the empty part of the lines |
| `pic_player_accent` | `@accent_bg_color` | the played part and the volume |
| `pic_player_edge` | `alpha(@pic_player_fg, 0.22)` | the outline |

Set them in `theme.css` when the InfoBar has another colour than the window, or
when the accent is hard to see on it:

```css
@define-color pic_player_bg @pic_bar_color;
@define-color pic_player_fg @pic_bar_text;
@define-color pic_player_accent #6AA3E8;
```

Do not set them in iDark: it is the base layer below every other theme, so its
values would replace the defaults everywhere.

## Shipped themes

Theme folder names are stable saved ids. The current shipped folders are
`standard`, `iDark` (base), `PIC-Default`, `PIC-Dark`, `scrapbook`, `studio`,
`studio-colours` (Studio Colours),
`christmas-evergreen`, `christmas-cranberry`, `christmas-frost`, `Picasa-3`,
`apperture`, `aqua`, `archive ledger`, `aurora`, `darkroom`, `frappe`, `gallery-white`, `GbandV2`, `glass`,
`grey`, `lars`, `latte`, `Monochrome-Studio`, `neomorphism`, `nord`, `purple`,
`retro`, `snowleopard`, `teal`, `Terminal`, `tron`, `velvet-dusk`, `whitesur-duo` and
`windows old`. The picker reads their display names from metadata.

### Christmas collection

Settings → Themes lists these in their own **Christmas Collection** section,
directly below the Main section, in the order Evergreen, Cranberry, Frost.

Three seasonal themes share one structure (the template's selector coverage
with the PIC Pro typography, spacing and geometry) and differ only in palette
and decoration:

| Folder | Name | Chrome | Accent |
|--------|------|--------|--------|
| `christmas-evergreen` | Christmas Evergreen | Pine velvet `#2A6A46` to `#0F2D1D`, deep pine panels and dialogs (dark) | Champagne gold `#E3C27D`; cranberry folder marker and favourites |
| `christmas-cranberry` | Christmas Cranberry | Red velvet `#8E1F31` to `#3A0913`, cranberry panels and dialogs (dark) | Champagne gold `#E3C27D`; evergreen folder marker |
| `christmas-frost` | Christmas Frost | Midnight-blue velvet `#2B4C7E` to `#0F1F38`, midnight panels and dialogs (dark) | Frosted silver `#CFE0F2`; icy-blue selection |

All three are styled as premium Christmas packaging with three surface
families, and Evergreen and Frost are generated from the Cranberry stylesheet
with their own palettes, so their rules match it one for one:

| Theme | Browsing pages / tiles | Library panels / border | Headings / secondary | Lightbox |
|-------|------------------------|-------------------------|----------------------|----------|
| Evergreen | `#F6F1E6` / `#FFFBF2` | `#DFE6DA` / `#BCCBB9` | `#1E4A32` / `#5F7564` | `#123A26` |
| Cranberry | `#F7EDE4` / `#FFF5EB` | `#E8D6D3` / `#D4B9B2` | `#5A1822` / `#7B5A57` | `#5F1220` |
| Frost | `#F2F5F9` / `#FFFFFF` | `#DDE6F0` / `#B8C8DA` | `#1B3557` / `#5A6E86` | `#14274A` |

- Browsing pages (grid, folders, Albums, Library home) are light, with
  printed-photo tiles and faint corner snowflakes (`assets/gallery-snow-*.svg`
  on the fixed `.pic-gallery-scroller`): gold in Evergreen and Cranberry,
  silver in Frost.
- Chrome (sidebar, headers, InfoBar, editor toolbar and controls) is velvet
  with a static light garland (`assets/toolbar-lights.svg`: warm in Evergreen
  and Cranberry, cool white in Frost), 1 px accent separators and accent
  sidebar icons. Cranberry adds a photographic garland
  (`assets/sidebar-decoration.png`) and a holly sprig beside the wordmark.
- The lightbox and fullscreen viewer sit on a deep chrome tone (table above),
  the transparent-PNG matte is neutral `#181818` and the editor canvas
  surround is `#161616`.

The editor root carries `.edit-mode-root`, so a theme can own the surface
behind the editor toolbar's margins; these themes paint it with their panel
colour, keeping the toolbar's rounded corners. The Library page installs its
panel CSS above these themes' priority, so the panel colour is painted with
inset box-shadows. Destructive buttons stay red and window controls stay
native.

Each folder also ships a static, transparent sidebar decoration. Evergreen
and Frost use a signature tree, `assets/sidebar-tree.png` (380 x 520, shown at
183 x 250 px): a layered pine tree with warm gold lights and baubles, and a
snow-frosted tree with cool white lights and winter sparkle. Its base sits in
the same 124 px reserved bottom padding as Cranberry's garland
(`assets/sidebar-decoration.png`), and the crown rises into the empty space
under the last section, so the sidebar sections keep their height. Every
theme is loaded from its stylesheet's path, so relative `url("assets/...")`
paths resolve against the theme folder. The art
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
- **White (or dark) text in one theme.** A rule for `window` also styles the
  small windows (Webcam, network shares, Import, Missing Photos); the main
  window alone is `window.pic-main-window`. A theme with dark small windows
  and light pages, such as PIC Default, needs both (#336):

  ```css
  /* Small windows: white text on the dark surface. */
  window { background: #2b343d; color: #ffffff; }
  /* The main window keeps dark text on its light pages. */
  window.pic-main-window { color: #22272b; }
  ```

  Do not use `window:not(.pic-main-window)`: it is stronger than
  `.settings-window` and turns the text of the light Settings window white.
- A theme that colours `button image` changes the icons of every button, except
  in the video player, which has colours of its own (see "Video player").

- After changing these, run `small_windows_are_readable_in_every_theme` and
  `the_video_bar_has_the_colours_of_every_theme` (see "Ignored Rust tests" in
  `scripts/README-gui-tests.md`). They name the theme and the part that is hard
  to read; `PIC_THEME_WINDOW_SHOTS` and `PIC_THEME_BAR_SHOTS`, each set to an
  existing folder, save a picture per theme.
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
- **No `.photo-tile:hover` rule.** The marks round the photo under the pointer
  and round a chosen one are the same in every view and drawn by PIC
  (`src/css/photo_wall.css`). Choose their colours: `pic_photo_pointed` and
  `accent_bg_color`. The first is the grey (or tint) of a sidebar row under
  the pointer, made strong enough for a line (owner's choice): about 3:1
  against `theme_bg_color`. As faint as in the sidebar it cannot be seen. Name
  it when your sidebar has another colour than `theme_bg_color`, or your own
  `pic_row_highlight`.
- **Define `theme_bg_color` as your photo page colour** (the `.photo-grid` /
  `.gallery-content-surface` background) whenever it differs from
  `window_bg_color`. A sidebar switch away from Library or Albums covers the
  page with `theme_bg_color` (falling back to `window_bg_color`) until the new
  page fades in, so a mismatch flashes on every switch (#277). The same colour
  backs the Albums coverflow and the screensaver "Theme" background. Do not
  define it in the base theme (iDark): it would leak into every overlay theme.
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
