//! Runtime discovery of appearance themes.
//!
//! Themes are plain folders below `themes` next to the executable (same
//! layout convention as the `images/` runtime folder). Each theme folder must
//! contain one stylesheet: either `theme.css` (preferred) or, failing that,
//! the only `*.css` file in the folder.
//!
//! The display name and the dark/base flags come from a metadata comment at
//! the top of the stylesheet, so adding a theme never requires a code or
//! settings change:
//!
//! ```css
//! /* picasa-theme
//!    name: Deep Ocean
//!    dark: false
//!    mode: overlay
//! */
//! ```
//!
//! `name` falls back to the folder name (humanized), `dark` defaults to
//! false, and `mode` defaults to `overlay` (`base` marks the one theme that
//! is always loaded beneath every overlay theme). `color-scheme: theme`
//! explicitly pins GTK chrome to the theme's scheme; otherwise it follows
//! the desktop color preference.
//!
//! The parsed header is the theme's [`ThemeManifest`]: everything the app
//! does differently per theme. `layer`, `features`, `picker-group` and
//! `picker-order` fall back to [`legacy_defaults`] when a header leaves them
//! out, so theme folders written before those keys keep their behaviour.

use std::path::{Path, PathBuf};

/// How a theme wants the window's minimize/maximize/close controls drawn.
/// `Native` keeps the GTK/libadwaita title buttons; `TrafficLight` opts the
/// theme into the app's gel-style traffic-light buttons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum WindowControls {
    #[default]
    Native,
    TrafficLight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThemeCornerStyle {
    Rounded,
    Balanced,
    Square,
}

/// Where the theme's stylesheet sits among the app's own CSS providers
/// (header key `layer`). The offsets above GTK's application priority are
/// the ones the engine has always used; see docs/THEMES.md, "Layering".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ThemeLayer {
    /// `overlay` (+1): above the base theme, below the shared component CSS.
    #[default]
    Overlay,
    /// `above-editor` (+3): above the shared editor defaults (+2), for
    /// themes that style the edit toolbar and panels themselves.
    AboveEditor,
    /// `above-library` (+7): above the Library home layout (+5).
    AboveLibrary,
}

impl ThemeLayer {
    /// Offset above `gtk::STYLE_PROVIDER_PRIORITY_APPLICATION`.
    pub(crate) fn priority_offset(self) -> u32 {
        match self {
            Self::Overlay => 1,
            Self::AboveEditor => 3,
            Self::AboveLibrary => 7,
        }
    }
}

/// App behaviour a theme switches on (header key `features`, a comma list).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ThemeFeatures {
    /// `scrapbook`: the paper decorations, the scrapbook Library home and
    /// the scrapbook inspector actions.
    pub(crate) scrapbook: bool,
    /// `own-screensaver-style`: the screensaver remembers a style of its own
    /// for this theme (saved as `screensaver-terminal-style`).
    pub(crate) own_screensaver_style: bool,
}

/// Section of Settings > Themes that lists the theme (header key
/// `picker-group`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PickerGroup {
    /// `main`: the first section.
    Main,
    /// `christmas`: the Christmas collection.
    Christmas,
    /// `auto`: Light or Dark, by the theme's `dark` flag.
    #[default]
    ByPalette,
}

/// Where Settings > Themes shows the theme. `order` (header key
/// `picker-order`) sorts the Main and Christmas sections; themes without
/// one follow, in discovery order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PickerPlacement {
    pub(crate) group: PickerGroup,
    pub(crate) order: Option<u32>,
}

/// Everything the app does differently for a theme, from its header.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ThemeManifest {
    /// Whether this theme's own palette is dark.
    pub(crate) dark: bool,
    /// Whether GTK/libadwaita chrome is pinned to this theme's light/dark
    /// scheme instead of following the desktop preference.
    pub(crate) pins_color_scheme: bool,
    /// Base themes are always loaded beneath the active overlay theme.
    pub(crate) is_base: bool,
    /// Window control style the theme opts into (native by default).
    pub(crate) window_controls: WindowControls,
    /// Optional corner style used while this theme is active.
    pub(crate) corner_style: Option<ThemeCornerStyle>,
    /// `accent: user`: Settings > Themes offers an accent colour for it.
    pub(crate) user_accent: bool,
    /// `surfaces: user`: Settings > Themes offers a panel and a background
    /// colour for it.
    pub(crate) user_surfaces: bool,
    pub(crate) layer: ThemeLayer,
    pub(crate) features: ThemeFeatures,
    pub(crate) picker: PickerPlacement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiscoveredTheme {
    /// Stable identifier: the theme folder's name. Stored in the settings
    /// database, so renaming a folder changes the user's selection.
    pub(crate) id: String,
    /// Display label from the metadata header, falling back to the folder
    /// name in humanized form.
    pub(crate) name: String,
    pub(crate) manifest: ThemeManifest,
    /// The stylesheet file. Loading from it resolves relative `url(...)`
    /// paths against the theme folder.
    pub(crate) path: PathBuf,
    /// Full stylesheet text, ready for a `CssProvider`.
    pub(crate) css: String,
}

/// What a theme gets when its header leaves out `layer`, `features` or
/// `picker-group`/`picker-order`: the values the app gave these folder names
/// before the keys existed. Every shipped theme states its keys; this table
/// keeps older or custom theme folders with these names unchanged. PIC, PIC2,
/// Cyberpunk and OLED were shipped until October 2026 and may still exist as
/// custom folders.
pub(crate) fn legacy_defaults(id: &str) -> (ThemeLayer, ThemeFeatures, PickerPlacement) {
    let layer = match id {
        "scrapbook" => ThemeLayer::AboveLibrary,
        "PIC" | "PIC2" | "PIC-Default" | "PIC-Dark" | "Terminal" | "Monochrome-Studio"
        | "windows old" | "Cyberpunk" | "OLED" | "iDark" => ThemeLayer::AboveEditor,
        _ => ThemeLayer::Overlay,
    };
    let features = ThemeFeatures {
        scrapbook: id == "scrapbook",
        own_screensaver_style: id.eq_ignore_ascii_case("Terminal"),
    };
    let (group, order) = match id {
        "standard" => (PickerGroup::Main, Some(0)),
        "PIC-Default" => (PickerGroup::Main, Some(1)),
        "PIC-Dark" => (PickerGroup::Main, Some(2)),
        "scrapbook" => (PickerGroup::Main, Some(3)),
        "christmas-evergreen" => (PickerGroup::Christmas, Some(0)),
        "christmas-cranberry" => (PickerGroup::Christmas, Some(1)),
        "christmas-frost" => (PickerGroup::Christmas, Some(2)),
        _ => (PickerGroup::ByPalette, None),
    };
    (layer, features, PickerPlacement { group, order })
}

/// Scan `directory` for theme folders. A missing or unreadable directory
/// yields an empty list; the app then runs on the stock GTK appearance.
pub(crate) fn discover(directory: &Path) -> Vec<DiscoveredTheme> {
    let mut themes = Vec::new();
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => return themes,
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let id = match path.file_name().and_then(|name| name.to_str()) {
            Some(id) if !id.is_empty() && !id.starts_with('.') => id.to_string(),
            _ => continue,
        };
        let Some(css_path) = theme_css_in(&path) else {
            continue;
        };
        let css = match std::fs::read_to_string(&css_path) {
            Ok(css) => css,
            Err(error) => {
                eprintln!("Could not read theme {}: {error}", css_path.display());
                continue;
            }
        };
        let metadata = metadata_from_css(&css);
        themes.push(DiscoveredTheme {
            manifest: metadata.manifest(&id),
            name: metadata.name.unwrap_or_else(|| humanize_id(&id)),
            id,
            path: css_path,
            css,
        });
    }
    themes.sort_by(|a, b| match (a.id == "standard", b.id == "standard") {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a
            .name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id)),
    });
    themes
}

/// The theme's stylesheet: `theme.css` if present, otherwise the single
/// `*.css` file in the folder. Ambiguous folders (multiple stylesheets and
/// no `theme.css`) are rejected so a stray backup file cannot break a theme.
fn theme_css_in(directory: &Path) -> Option<PathBuf> {
    let preferred = directory.join("theme.css");
    if preferred.is_file() {
        return Some(preferred);
    }
    let mut candidates: Vec<PathBuf> = match std::fs::read_dir(directory) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("css"))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    if candidates.len() == 1 {
        candidates.pop()
    } else {
        if candidates.len() > 1 {
            eprintln!(
                "Skipping theme folder {}: contains {} stylesheets and no theme.css; rename one to theme.css and keep the rest elsewhere",
                directory.display(),
                candidates.len()
            );
        }
        None
    }
}

/// The header as written: keys a theme leaves out stay `None` so the
/// manifest can tell them from stated values.
#[derive(Debug, Default, PartialEq)]
struct ThemeMetadata {
    name: Option<String>,
    dark: bool,
    pins_color_scheme: bool,
    is_base: bool,
    window_controls: WindowControls,
    corner_style: Option<ThemeCornerStyle>,
    user_accent: bool,
    user_surfaces: bool,
    layer: Option<ThemeLayer>,
    features: Option<ThemeFeatures>,
    picker_group: Option<PickerGroup>,
    picker_order: Option<u32>,
}

impl ThemeMetadata {
    /// The theme's manifest: stated keys, else the legacy value for `id`.
    fn manifest(&self, id: &str) -> ThemeManifest {
        let (layer, features, picker) = legacy_defaults(id);
        // Group and order travel together: a header that names its group
        // without an order is not given the legacy order of another group.
        let picker = match self.picker_group {
            Some(group) => PickerPlacement {
                group,
                order: self.picker_order,
            },
            None => PickerPlacement {
                group: picker.group,
                order: self.picker_order.or(picker.order),
            },
        };
        ThemeManifest {
            dark: self.dark,
            pins_color_scheme: self.pins_color_scheme,
            is_base: self.is_base,
            window_controls: self.window_controls,
            corner_style: self.corner_style,
            user_accent: self.user_accent,
            user_surfaces: self.user_surfaces,
            layer: self.layer.unwrap_or(layer),
            features: self.features.unwrap_or(features),
            picker,
        }
    }
}

/// The first of `names` that `css` defines with `@define-color`, followed
/// through other names to a plain colour.
pub(crate) fn defined_color(css: &str, names: &[&str]) -> Option<gtk4::gdk::RGBA> {
    let mut defined = std::collections::HashMap::new();
    for line in css.lines() {
        let Some(rest) = line.trim().strip_prefix("@define-color ") else {
            continue;
        };
        let mut parts = rest.splitn(2, char::is_whitespace);
        if let (Some(name), Some(value)) = (parts.next(), parts.next()) {
            defined.insert(name, value.split(';').next().unwrap_or_default().trim());
        }
    }
    names.iter().find_map(|name| {
        let mut value = *defined.get(name)?;
        for _ in 0..6 {
            match value.strip_prefix('@') {
                Some(next) => value = defined.get(next)?,
                None => return super::accent::parse(value),
            }
        }
        None
    })
}

/// Parse the `picasa-theme` metadata comment. The first comment block in the
/// stylesheet only counts as metadata when its first line mentions the
/// marker, so ordinary licence headers never produce theme flags.
fn metadata_from_css(css: &str) -> ThemeMetadata {
    let mut metadata = ThemeMetadata::default();
    let Some(start) = css.find("/*") else {
        return metadata;
    };
    let after_start = &css[start + 2..];
    let Some(end) = after_start.find("*/") else {
        return metadata;
    };
    let block = &after_start[..end];
    let mut lines = block.lines();
    let Some(first) = lines.next() else {
        return metadata;
    };
    if !first.to_lowercase().contains("picasa-theme") {
        return metadata;
    }
    for line in lines {
        let line = line.trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match key.as_str() {
            "name" if !value.is_empty() => metadata.name = Some(value.to_string()),
            "dark" => {
                metadata.dark = match value.to_ascii_lowercase().as_str() {
                    "true" | "yes" | "on" | "1" => true,
                    "false" | "no" | "off" | "0" | "" => false,
                    other => {
                        eprintln!(
                            "Theme metadata: ignoring unrecognized dark value '{other}' (expected true or false)"
                        );
                        false
                    }
                }
            }
            "color-scheme" => {
                metadata.pins_color_scheme = value.eq_ignore_ascii_case("theme");
                if !metadata.pins_color_scheme
                    && !value.is_empty()
                    && !value.eq_ignore_ascii_case("system")
                {
                    eprintln!("Theme metadata: ignoring unrecognized color-scheme value '{value}' (expected theme or system)");
                }
            }
            "mode" => {
                metadata.is_base = if value.eq_ignore_ascii_case("base") {
                    true
                } else if value.is_empty() || value.eq_ignore_ascii_case("overlay") {
                    false
                } else {
                    eprintln!(
                        "Theme metadata: ignoring unrecognized mode value '{value}' (expected overlay or base)"
                    );
                    false
                }
            }
            "window-controls" => {
                metadata.window_controls = match value.to_ascii_lowercase().as_str() {
                    "traffic-light" | "trafficlights" => WindowControls::TrafficLight,
                    "" | "native" => WindowControls::Native,
                    other => {
                        eprintln!(
                            "Theme metadata: ignoring unrecognized window-controls value '{other}' (expected native or traffic-light)"
                        );
                        WindowControls::Native
                    }
                }
            }
            "corner-style" => {
                metadata.corner_style = match value.to_ascii_lowercase().as_str() {
                    "rounded" => Some(ThemeCornerStyle::Rounded),
                    "balanced" => Some(ThemeCornerStyle::Balanced),
                    "square" => Some(ThemeCornerStyle::Square),
                    "" | "user" => None,
                    other => {
                        eprintln!("Theme metadata: ignoring unrecognized corner-style value '{other}' (expected user, rounded, balanced, or square)");
                        None
                    }
                };
            }
            "accent" => {
                metadata.user_accent = match value.to_ascii_lowercase().as_str() {
                    "user" => true,
                    "" | "theme" => false,
                    other => {
                        eprintln!("Theme metadata: ignoring unrecognized accent value '{other}' (expected theme or user)");
                        false
                    }
                }
            }
            "surfaces" => {
                metadata.user_surfaces = match value.to_ascii_lowercase().as_str() {
                    "user" => true,
                    "" | "theme" => false,
                    other => {
                        eprintln!("Theme metadata: ignoring unrecognized surfaces value '{other}' (expected theme or user)");
                        false
                    }
                }
            }
            "layer" => {
                metadata.layer = match value.to_ascii_lowercase().as_str() {
                    "overlay" => Some(ThemeLayer::Overlay),
                    "above-editor" => Some(ThemeLayer::AboveEditor),
                    "above-library" => Some(ThemeLayer::AboveLibrary),
                    other => {
                        eprintln!("Theme metadata: ignoring unrecognized layer value '{other}' (expected overlay, above-editor or above-library)");
                        None
                    }
                }
            }
            "features" => {
                let mut features = ThemeFeatures::default();
                for feature in value.split(',').map(str::trim).filter(|f| !f.is_empty()) {
                    match feature.to_ascii_lowercase().as_str() {
                        "scrapbook" => features.scrapbook = true,
                        "own-screensaver-style" => features.own_screensaver_style = true,
                        "none" => {}
                        other => eprintln!("Theme metadata: ignoring unrecognized feature '{other}' (expected scrapbook, own-screensaver-style or none)"),
                    }
                }
                metadata.features = Some(features);
            }
            "picker-group" => {
                metadata.picker_group = match value.to_ascii_lowercase().as_str() {
                    "main" => Some(PickerGroup::Main),
                    "christmas" => Some(PickerGroup::Christmas),
                    "auto" => Some(PickerGroup::ByPalette),
                    other => {
                        eprintln!("Theme metadata: ignoring unrecognized picker-group value '{other}' (expected main, christmas or auto)");
                        None
                    }
                }
            }
            "picker-order" => match value.parse() {
                Ok(order) => metadata.picker_order = Some(order),
                Err(_) => eprintln!(
                    "Theme metadata: ignoring unrecognized picker-order value '{value}' (expected a whole number)"
                ),
            },
            _ => {}
        }
    }
    metadata
}

/// "deep_ocean" -> "Deep Ocean", "superman" -> "Superman".
fn humanize_id(id: &str) -> String {
    id.split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Resolve the theme to activate from the persisted selection. Order: the
/// saved id, else the default id, else the first discovered theme. Returns
/// `None` only when no themes exist at all, which leaves the stock GTK
/// appearance in place. Used for the deleted-selected-theme and restart
/// fallback paths; pure so it can be tested without a display.
pub(crate) fn resolve_active(
    themes: &[DiscoveredTheme],
    saved: &str,
    default: &str,
) -> Option<DiscoveredTheme> {
    themes
        .iter()
        .find(|theme| theme.id == saved)
        .or_else(|| themes.iter().find(|theme| theme.id == default))
        .or_else(|| themes.first())
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn unique_temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "pic-themes-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn write_bytes(path: &Path, content: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn metadata_header_provides_name_dark_and_mode() {
        let metadata = metadata_from_css(
            "/* picasa-theme\n   name: Deep Ocean\n   dark: true\n   mode: base\n*/\n\n.window {}",
        );
        assert_eq!(metadata.name.as_deref(), Some("Deep Ocean"));
        assert!(metadata.dark);
        assert!(metadata.is_base);
    }

    #[test]
    fn scrapbook_skin_is_discovered_with_all_decorative_assets() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let skin = discover(&root)
            .into_iter()
            .find(|theme| theme.id == "scrapbook")
            .expect("PIC Scrapbook should be offered in Settings > Themes");
        assert_eq!(skin.name, "PIC Scrapbook");
        assert!(!skin.manifest.dark);
        assert!(skin.manifest.pins_color_scheme);
        assert!(!skin.manifest.is_base);
        assert!(skin.css.contains("assets/paper.svg"));
        // The entire Scrapbook UI uses the bundled handwriting faces.
        // Previously a late Poppins override silently restored system fonts
        // to the sidebar, filenames, search and metadata.
        for region in [
            ".sidebar-navigation-row label",
            ".sidebar-section-heading-title",
            ".thumbnail-filename",
            ".scrapbook-photo-caption",
            ".search-field",
            ".photo-info-bar",
            ".scrapbook-inspector-metadata",
            ".scrapbook-home-inspector-name",
        ] {
            assert!(
                skin.css.contains(region),
                "missing scrapbook typography region: {region}"
            );
        }
        assert!(skin.css.contains("font-family: \"Caveat\""));
        assert!(skin.css.contains("font-family: \"Patrick Hand\""));
        assert!(
            !skin.css.contains("font-family: \"Poppins\""),
            "scrapbook may not revert to the old font"
        );
        for font in ["Caveat-Variable.ttf", "PatrickHand-Regular.ttf"] {
            assert!(
                root.join("scrapbook/fonts").join(font).is_file(),
                "missing bundled scrapbook font {font}"
            );
        }
        for asset in [
            "paper.svg",
            "cork.svg",
            "washi.svg",
            "leaves.svg",
            "torn-gold.svg",
            "torn-lilac.svg",
            "torn-cream.svg",
            "washi-pink.svg",
            "grid-paper.svg",
            "doodle-rays.svg",
            "camera-sticker.svg",
            "leaf-corner.svg",
            "pin.svg",
            "tape-strip.svg",
        ] {
            assert!(
                root.join("scrapbook/assets").join(asset).is_file(),
                "missing Scrapbook asset {asset}"
            );
        }
    }

    #[test]
    fn corner_style_metadata_and_terminal_preference() {
        let metadata =
            metadata_from_css("/* picasa-theme\n   corner-style: square\n*/\n.window {}");
        assert_eq!(metadata.corner_style, Some(ThemeCornerStyle::Square));
        let inherited = metadata_from_css("/* picasa-theme\n   corner-style: user\n*/");
        assert_eq!(inherited.corner_style, None);

        let themes = discover(&Path::new(env!("CARGO_MANIFEST_DIR")).join("themes"));
        let terminal = themes.iter().find(|theme| theme.id == "Terminal").unwrap();
        assert_eq!(
            terminal.manifest.corner_style,
            Some(ThemeCornerStyle::Square)
        );
    }

    /// Every shipped theme states its manifest keys, and they give the
    /// behaviour the folder had before the keys existed.
    #[test]
    fn shipped_themes_state_their_manifest() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let themes = discover(&root);
        assert_eq!(themes.len(), 35);
        for theme in &themes {
            let header = metadata_from_css(&theme.css);
            assert!(header.layer.is_some(), "{}: no layer", theme.id);
            assert!(header.features.is_some(), "{}: no features", theme.id);
            assert!(
                header.picker_group.is_some(),
                "{}: no picker-group",
                theme.id
            );
            let (mut layer, features, mut picker) = legacy_defaults(&theme.id);
            // Moved up in December 2026 for its solid editor selections.
            if theme.id == "darkroom" {
                layer = ThemeLayer::AboveEditor;
            }
            // New in December 2026, so there is no older behaviour to keep.
            let new_order = match theme.id.as_str() {
                "studio" => Some(4),
                "studio-colours" => Some(5),
                _ => None,
            };
            if new_order.is_some() {
                layer = ThemeLayer::AboveEditor;
                picker = PickerPlacement {
                    group: PickerGroup::Main,
                    order: new_order,
                };
            }
            assert_eq!(theme.manifest.layer, layer, "{}", theme.id);
            assert_eq!(theme.manifest.features, features, "{}", theme.id);
            assert_eq!(theme.manifest.picker, picker, "{}", theme.id);
        }
        let section = |group: PickerGroup| {
            let mut ids: Vec<_> = themes
                .iter()
                .filter(|theme| theme.manifest.picker.group == group)
                .collect();
            ids.sort_by_key(|theme| theme.manifest.picker.order);
            ids.into_iter()
                .map(|theme| theme.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            section(PickerGroup::Main),
            [
                "standard",
                "PIC-Default",
                "PIC-Dark",
                "scrapbook",
                "studio",
                "studio-colours"
            ]
        );
        assert_eq!(
            section(PickerGroup::Christmas),
            [
                "christmas-evergreen",
                "christmas-cranberry",
                "christmas-frost"
            ]
        );
    }

    #[test]
    fn shipped_tron_is_one_cinematic_theme_option() {
        let themes = discover(&Path::new(env!("CARGO_MANIFEST_DIR")).join("themes"));
        let tron: Vec<_> = themes
            .iter()
            .filter(|theme| theme.id.to_ascii_lowercase().contains("tron"))
            .collect();
        assert_eq!(tron.len(), 1);
        assert_eq!(tron[0].id, "tron");
        assert_eq!(tron[0].name, "TRON Cinematic");
        assert!(tron[0].manifest.dark);
    }

    /// The mark round the photo under the pointer is PIC's, the same in every
    /// view (`photo_wall.css`); a theme chooses its colour, no rule of its own.
    #[test]
    fn no_theme_draws_its_own_mark_round_the_photo_under_the_pointer() {
        let themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        for theme in std::fs::read_dir(themes).unwrap() {
            let sheet = theme.unwrap().path().join("theme.css");
            let Ok(css) = std::fs::read_to_string(&sheet) else {
                continue;
            };
            assert!(!css.contains(".photo-tile:hover"), "{}", sheet.display());
        }
    }

    #[test]
    #[allow(deprecated)]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn scrapbook_honeycomb_has_no_rectangular_frame() {
        use gtk4::prelude::*;

        gtk4::init().unwrap();
        let display = gtk4::gdk::Display::default().unwrap();
        let provider = gtk4::CssProvider::new();
        provider.load_from_path(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("themes/scrapbook/theme.css"),
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 7,
        );
        let tile = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        tile.add_css_class("honeycomb-tile");
        let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        frame.add_css_class("photo-frame");
        frame.add_css_class("photo-tile");
        tile.append(&frame);
        let window = gtk4::Window::new();
        window.set_child(Some(&tile));
        window.present();
        let context = gtk4::glib::MainContext::default();
        while context.pending() {
            context.iteration(false);
        }
        for selected in [false, true] {
            if selected {
                frame.add_css_class("folder-photo-selected");
            }
            for hovered in [false, true] {
                if hovered {
                    tile.set_state_flags(gtk4::StateFlags::PRELIGHT, false);
                } else {
                    tile.unset_state_flags(gtk4::StateFlags::PRELIGHT);
                }
                let border = frame.style_context().border();
                assert_eq!(
                    (border.left(), border.right(), border.top(), border.bottom()),
                    (0, 0, 0, 0),
                    "selected={selected}, hovered={hovered}"
                );
            }
        }
        window.close();
        gtk4::style_context_remove_provider_for_display(&display, &provider);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn standard_theme_corner_radius_parses() {
        gtk4::init().unwrap();
        let css = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("themes/standard/theme.css"),
        )
        .unwrap();
        let errors = Rc::new(RefCell::new(Vec::new()));
        let errors_for_signal = errors.clone();
        let provider = gtk4::CssProvider::new();
        provider.connect_parsing_error(move |_, _, error| {
            errors_for_signal.borrow_mut().push(error.to_string());
        });
        provider.load_from_string(&css);
        assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
    }

    fn check_photo_notes_stylesheet_parses() {
        let errors = Rc::new(RefCell::new(Vec::new()));
        let errors_for_signal = errors.clone();
        let provider = gtk4::CssProvider::new();
        provider.connect_parsing_error(move |_, _, error| {
            errors_for_signal.borrow_mut().push(error.to_string());
        });
        provider.load_from_string(include_str!("components/photo_notes.css"));
        assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
    }

    #[test]
    #[allow(deprecated)]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn photo_notes_colors_contrast_in_all_themes() {
        use gtk4::prelude::*;

        libadwaita::init().unwrap();
        check_photo_notes_stylesheet_parses();
        let display = gtk4::gdk::Display::default().unwrap();
        let base_provider = gtk4::CssProvider::new();
        base_provider.load_from_string(crate::css::BASE);
        gtk4::style_context_add_provider_for_display(
            &display,
            &base_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let notes_provider = gtk4::CssProvider::new();
        notes_provider.load_from_string(include_str!("components/photo_notes.css"));
        gtk4::style_context_add_provider_for_display(
            &display,
            &notes_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
        );
        let manager = libadwaita::StyleManager::default();
        let input = gtk4::TextView::new();
        input.add_css_class("scrapbook-note-edit");
        let container = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        container.add_css_class("photo-tags-global");
        let heading = gtk4::Label::new(Some("Tags"));
        heading.add_css_class("scrapbook-inspector-paper-title");
        container.append(&heading);
        container.append(&input);
        let panel = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        panel.add_css_class("background");
        panel.add_css_class("scrapbook-inspector");
        panel.append(&container);
        let window = gtk4::Window::new();
        window.set_child(Some(&panel));
        window.present();
        let context = gtk4::glib::MainContext::default();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        for theme in discover(&root) {
            let provider = gtk4::CssProvider::new();
            provider.load_from_path(theme_css_in(&root.join(&theme.id)).unwrap());
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
            );
            let schemes: &[libadwaita::ColorScheme] = if theme.manifest.dark {
                &[libadwaita::ColorScheme::ForceDark]
            } else if theme.manifest.pins_color_scheme {
                &[libadwaita::ColorScheme::ForceLight]
            } else {
                &[
                    libadwaita::ColorScheme::ForceLight,
                    libadwaita::ColorScheme::ForceDark,
                ]
            };
            for &scheme in schemes {
                manager.set_color_scheme(scheme);
                while context.pending() {
                    context.iteration(false);
                }
                let style = input.style_context();
                let foreground = style.lookup_color("pic_notes_fg").unwrap();
                let background = style.lookup_color("pic_notes_bg").unwrap();
                let actual = style.color();
                assert!(
                    (actual.red() - foreground.red()).abs() < 0.01
                        && (actual.green() - foreground.green()).abs() < 0.01
                        && (actual.blue() - foreground.blue()).abs() < 0.01,
                    "{} {:?}: Notes text color was overridden",
                    theme.id,
                    scheme
                );
                let luminance = |color: gtk4::gdk::RGBA| {
                    let linear = |value: f32| {
                        let value = f64::from(value);
                        if value <= 0.04045 {
                            value / 12.92
                        } else {
                            ((value + 0.055) / 1.055).powf(2.4)
                        }
                    };
                    0.2126 * linear(color.red())
                        + 0.7152 * linear(color.green())
                        + 0.0722 * linear(color.blue())
                };
                let a = luminance(foreground);
                let b = luminance(background);
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{} {:?}: contrast {contrast:.2}",
                    theme.id,
                    scheme
                );
                let panel_bg = style.lookup_color("pic_panel_bg").unwrap();
                let heading_fg = heading.style_context().color();
                let a = luminance(heading_fg);
                let b = luminance(panel_bg);
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{} {:?}: panel heading contrast {contrast:.2}",
                    theme.id,
                    scheme
                );
                // Text views and `.view` inputs paint the view pair (#305).
                let view_fg = style.lookup_color("view_fg_color").unwrap();
                let view_bg = style.lookup_color("view_bg_color").unwrap();
                let a = luminance(view_fg);
                let b = luminance(view_bg);
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{} {:?}: view text contrast {contrast:.2}",
                    theme.id,
                    scheme
                );
            }
            gtk4::style_context_remove_provider_for_display(&display, &provider);
        }
        window.close();
        gtk4::style_context_remove_provider_for_display(&display, &notes_provider);
        gtk4::style_context_remove_provider_for_display(&display, &base_provider);
    }

    #[test]
    fn metadata_requires_the_marker_on_the_first_line() {
        // An ordinary licence header must not produce theme flags.
        let metadata = metadata_from_css("/* Copyright 2024\n   name: Sneaky\n*/\n.x {}");
        assert_eq!(metadata.name, None);
        assert!(!metadata.dark);
        assert!(!metadata.is_base);
    }

    #[test]
    fn metadata_defaults_when_the_comment_or_file_has_none() {
        let bare = metadata_from_css(".window { color: red; }");
        assert_eq!(bare, ThemeMetadata::default());

        let unterminated = metadata_from_css("/* picasa-theme\n   name: No End");
        assert_eq!(unterminated, ThemeMetadata::default());

        let flagged = metadata_from_css("/* picasa-theme\n   dark: yes\n*/");
        assert!(flagged.dark);
        assert!(!flagged.pins_color_scheme);

        let pinned =
            metadata_from_css("/* picasa-theme\n   dark: false\n   color-scheme: theme\n*/");
        assert!(pinned.pins_color_scheme);
        assert_eq!(flagged.name, None);
    }

    #[test]
    fn folder_ids_humanize_into_display_fallbacks() {
        assert_eq!(humanize_id("deep_ocean"), "Deep Ocean");
        assert_eq!(humanize_id("superman"), "Superman");
        assert_eq!(humanize_id("my--weird__name"), "My Weird Name");
    }

    #[test]
    fn discover_reads_folders_and_sorts_by_display_name() {
        let root = unique_temp_dir("discover");
        write(
            &root.join("zebra/theme.css"),
            "/* picasa-theme\n   name: Zebra\n*/\n.zebra {}",
        );
        write(
            &root.join("aqua/look.css"),
            "/* picasa-theme\n   name: Aqua\n*/\n.aqua {}",
        );
        write(&root.join("plain/plain.css"), ".plain {}");

        let themes = discover(&root);
        assert_eq!(
            themes.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["aqua", "plain", "zebra"]
        );
        assert_eq!(themes[0].name, "Aqua");
        assert_eq!(themes[1].id, "plain");
        assert_eq!(themes[1].name, "Plain");
        assert_eq!(themes[2].name, "Zebra");

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn discover_ignores_ambiguous_and_invalid_folders() {
        let root = unique_temp_dir("ambiguous");
        // Two stylesheets without theme.css: rejected.
        write(&root.join("messy/a.css"), ".a {}");
        write(&root.join("messy/b.css"), ".b {}");
        // Non-folder entries are ignored.
        write(&root.join("loose.css"), ".loose {}");
        // Dot folders are skipped.
        write(&root.join(".hidden/theme.css"), ".hidden {}");

        let themes = discover(&root);
        assert!(themes.is_empty(), "{themes:?}");

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn discover_returns_empty_for_a_missing_directory() {
        assert!(discover(&unique_temp_dir("missing")).is_empty());
    }

    #[test]
    fn single_stylesheet_fallback_needs_exactly_one_css_file() {
        let root = unique_temp_dir("single-fallback");
        write(&root.join("only/style.css"), ".style {}");
        assert!(theme_css_in(&root.join("only")).is_some());
        assert_eq!(
            theme_css_in(&root.join("only")).unwrap(),
            root.join("only/style.css")
        );

        // theme.css always wins over other stylesheets.
        write(&root.join("both/theme.css"), ".theme {}");
        write(&root.join("both/other.css"), ".other {}");
        assert_eq!(
            theme_css_in(&root.join("both")).unwrap(),
            root.join("both/theme.css")
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn window_controls_metadata_opts_into_traffic_lights() {
        let traffic =
            metadata_from_css("/* picasa-theme\n   window-controls: traffic-light\n*/\n.x {}");
        assert_eq!(traffic.window_controls, WindowControls::TrafficLight);

        // Missing key and explicit native both stay native.
        let bare = metadata_from_css(".x {}");
        assert_eq!(bare.window_controls, WindowControls::Native);
        let native = metadata_from_css("/* picasa-theme\n   window-controls: native\n*/\n.x {}");
        assert_eq!(native.window_controls, WindowControls::Native);

        // Unrecognized values fall back to native instead of breaking.
        let junk = metadata_from_css("/* picasa-theme\n   window-controls: holograms\n*/\n.x {}");
        assert_eq!(junk.window_controls, WindowControls::Native);
    }

    #[test]
    fn invalid_dark_and_mode_values_are_rejected_with_a_fallback() {
        let metadata =
            metadata_from_css("/* picasa-theme\n   dark: maybe\n   mode: basse\n*/\n.x {}");
        assert!(!metadata.dark);
        assert!(!metadata.is_base);

        // The recognized spellings all keep working.
        for truthy in ["true", "YES", "on", "1"] {
            let metadata = metadata_from_css(&format!(
                "/* picasa-theme\n   dark: {truthy}\n   mode: BASE\n*/"
            ));
            assert!(metadata.dark, "{truthy}");
            assert!(metadata.is_base, "{truthy}");
        }
    }

    #[test]
    fn unreadable_and_non_utf8_stylesheets_are_skipped_without_panicking() {
        let root = unique_temp_dir("unreadable");
        let theme_dir = root.join("locked");
        write(&theme_dir.join("theme.css"), ".locked {}");
        let css_path = theme_dir.join("theme.css");
        let mut permissions = std::fs::metadata(&css_path).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o000);
        std::fs::set_permissions(&css_path, permissions).unwrap();
        // Running as root would still read the locked file; only assert the
        // skip when the permission actually applies to this user.
        let locked_is_unreadable = std::fs::read_to_string(&css_path).is_err();
        // Non-UTF8 bytes are not valid CSS text either.
        write_bytes(&root.join("binary/theme.css"), &[0xFF, 0xFE, 0x00, 0xC3]);

        let themes = discover(&root);
        if locked_is_unreadable {
            assert!(themes.is_empty(), "{themes:?}");
        } else {
            assert_eq!(themes.len(), 1, "binary theme must still be skipped");
            assert_eq!(themes[0].id, "locked");
        }

        // Restore access so cleanup can remove the file.
        let mut permissions = std::fs::metadata(&css_path).unwrap().permissions();
        permissions.set_mode(0o644);
        std::fs::set_permissions(&css_path, permissions).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolve_active_falls_back_when_the_saved_theme_is_deleted() {
        let theme = |id: &str| DiscoveredTheme {
            id: id.to_string(),
            name: id.to_string(),
            manifest: ThemeManifest::default(),
            path: PathBuf::new(),
            css: String::new(),
        };
        let themes = [theme("superman"), theme("standard"), theme("teal")];

        // Saved theme still exists.
        assert_eq!(
            resolve_active(&themes, "teal", "standard").unwrap().id,
            "teal"
        );
        // Saved theme deleted: fall back to the default id.
        assert_eq!(
            resolve_active(&themes, "deleted-theme", "standard")
                .unwrap()
                .id,
            "standard"
        );
        // Default missing too: first discovered theme.
        assert_eq!(
            resolve_active(&themes, "deleted-theme", "missing")
                .unwrap()
                .id,
            "superman"
        );
        // No themes at all: no activation, stock GTK look.
        assert!(resolve_active(&[], "anything", "standard").is_none());
    }

    #[test]
    fn rescan_picks_up_a_theme_folder_added_after_the_first_scan() {
        let root = unique_temp_dir("rescan");
        write(&root.join("first/theme.css"), ".first {}");
        assert_eq!(discover(&root).len(), 1);

        // Simulates a user dropping a theme in while the app is running; the
        // next settings scan must list it.
        write(
            &root.join("second/theme.css"),
            "/* picasa-theme\n   name: Second\n*/\n.second {}",
        );
        let themes = discover(&root);
        assert_eq!(themes.len(), 2);
        assert_eq!(themes[0].id, "first");
        assert_eq!(themes[1].name, "Second");

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The community template in docs/theme-template must stay a valid,
    /// discoverable theme: its metadata header parses and it carries the
    /// selectors the app exercises. Guards docs drift. Simulates the
    /// documented install: copying the template into a themes root as
    /// `my-theme/`.
    #[test]
    fn the_community_theme_template_is_a_valid_theme() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/theme-template/theme.css");
        let css =
            std::fs::read_to_string(&source).expect("docs/theme-template/theme.css must exist");

        let root = unique_temp_dir("community-template");
        write(&root.join("my-theme/theme.css"), &css);

        let themes = discover(&root);
        assert_eq!(themes.len(), 1, "template must discover as one theme");
        let theme = &themes[0];
        assert_eq!(theme.id, "my-theme");
        assert_eq!(theme.name, "My Theme");
        assert!(!theme.manifest.dark);
        assert!(!theme.manifest.is_base);
        assert_eq!(theme.manifest.window_controls, WindowControls::Native);
        for selector in [
            ".photo-tile",
            ".navigation-sidebar row.sidebar-scroll-location",
            ".crop-aspect-button:checked",
            ".collage-layout-tile:checked",
        ] {
            assert!(
                theme.css.contains(selector),
                "template must style {selector}"
            );
        }

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn multiple_base_themes_still_discover_deterministically() {
        let root = unique_temp_dir("multi-base");
        write(
            &root.join("base-one/theme.css"),
            "/* picasa-theme\n   name: Zeta Base\n   mode: base\n*/",
        );
        write(
            &root.join("base-two/theme.css"),
            "/* picasa-theme\n   name: Alpha Base\n   mode: base\n*/",
        );
        let themes = discover(&root);
        // Sorted by display name; the engine loads the first entry as base.
        assert_eq!(themes[0].name, "Alpha Base");
        assert!(themes[0].manifest.is_base && themes[1].manifest.is_base);

        std::fs::remove_dir_all(&root).unwrap();
    }
}
