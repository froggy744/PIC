# UI sizing roles

These are logical GTK pixels and design targets, not fixed physical pixels or
guarantees about widget allocation. GTK, desktop text scaling, theme rules,
content and accessibility can affect the result. Use semantic component
classes and keep the desktop font on Linux; do not apply a global font family
or size. Decorative theme headings and context-specific hierarchies may vary.

| Text role | Target size / weight |
| --- | --- |
| Application title | 15px / 700 |
| Main page heading | 24px / 700 |
| Section heading | 14px / 600 |
| Album name | 15px / 600 |
| Sidebar navigation and standard controls | 13px / 400–500 |
| Properties values | 13px / 400 |
| Metadata labels | 12px / 500 |
| Secondary text and filenames | 12px / 400 |
| Counts and small badges | 11px / 500–600 |

| Icon role | Target size |
| --- | --- |
| Main toolbar, InfoBar actions and quick filters | 16px |
| Sidebar navigation, including compact mode | 18px |
| Sidebar header and small inline actions | 14px |
| Standard menu | 16px, or native GTK size |
| Disclosure | 12px |
| Grid status badge | 18px |

### PIC toolbar standard

The top header tools and the bottom InfoBar follow one standard, enforced in
code rather than targeted:

| Property | Value |
| --- | --- |
| Button box | 34×34 px (the InfoBar Rating is wider: it shows the value) |
| Glyph | 16 px symbolic, Adwaita baseline |
| Gap between neighbouring buttons | 4 px (`toolbar_action::SPACING`) |
| Vertical position | centred in the bar; bar height stays theme-owned |
| Radius | 6 px (Corner Style may change it) |
| Rest state | flat; themes recolour through `pic_toolbar_*` named colours |
| Accessible name | a short name per action; the tooltip is the description |

Build every toolbar button with `crate::toolbar_action` (`icon`, `toggle`,
`menu`, `row`, or `adopt` for a custom child); never set its size, spacing or
surface colours at the call site or in a theme. Native window controls are
outside the standard. The display test `toolbar_actions_share_one_geometry`
(run per theme by `scripts/test-toolbar-actions.sh`) checks every rule above
except the colours. Theme hooks: [Toolbar actions](../THEMES.md#toolbar-actions).

Quick-filter actions target 32–34px, sidebar header actions 28×28px and
compact inline actions 28–30px; compact radii may range from 4–6px. CSS minimums, borders, padding and widget size
requests all contribute to allocation, so measure the rendered controls.
Keep quick filters flat and single-row, and retain the distinct metadata
explorer. Placeholders, preview images, photo content and screensaver artwork
retain their own context-specific sizing.

These targets guide incremental consolidation; existing controls and theme
overrides can differ. Verify normal and compact layouts, narrow windows,
resizing and enlarged desktop text before treating a role as conforming. See
[theme layering](../THEMES.md#layering) for provider precedence.
