#!/usr/bin/env bash
# Rebuild the bundled icon GResource (resources/icons.gresource).
#
# The bundle holds the icons PIC uses, nothing more:
# - resources/icon-names.txt lists the Adwaita names PIC asks for (one per
#   line, # comments allowed). Only those are imported into resources/icons/.
#   A listed name the source theme does not ship is an error, except the two
#   stand-ins below.
# - resources/custom-icons/ holds PIC's own artwork and is served from there
#   (never copied). A custom icon wins over an imported one of the same name.
# Symbolic icons are served at /picrs/icons/scalable/actions/<name>.svg, a
# hicolor directory under the path passed to gtk_icon_theme_add_resource_path().
# GTK 4.14 (Ubuntu 24.04, the GitHub AppImage build) does not recolour
# symbolic icons placed directly in the resource path: they keep their dark
# #2e3436 fill in dark mode (#270). Other icons (the editor's
# draw-*-dark/light.svg, loaded by resource path) are served at
# /picrs/icons/<name>.svg.
#
# Linux resolves names from the system Adwaita theme first; this bundle is
# what makes PIC's icons render where no system icon theme is installed.
# To add an icon PIC uses, add its name to icon-names.txt (Adwaita) or its
# SVG to custom-icons/, then run this script. scripts/tests/test_icon_names.py
# checks that every icon name the code uses is bundled and every bundled name
# is used.
#
# Usage:
#   ./scripts/build-icon-bundle.sh [SOURCE_THEME_DIR]
#
#   SOURCE_THEME_DIR defaults to /usr/share/icons/Adwaita (override on
#   macOS with e.g. ~/adwaita/Adwaita after installing adwaita-icon-theme
#   with Homebrew: brew install adwaita-icon-theme).
#
# The generated icons.gresource.xml is checked in so that ordinary builds
# only need glib-compile-resources (or the prebuilt icons.gresource).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
RESOURCE_DIR="${REPO_ROOT}/resources"
ICON_DIR="${RESOURCE_DIR}/icons"
CUSTOM_DIR="${RESOURCE_DIR}/custom-icons"
NAMES_FILE="${RESOURCE_DIR}/icon-names.txt"
SOURCE_DIR="${1:-${ADWAITA_THEME_DIR:-/usr/share/icons/Adwaita}}"

if [[ ! -d "${SOURCE_DIR}/symbolic" ]]; then
    echo "error: ${SOURCE_DIR} does not look like an Adwaita icon theme" >&2
    exit 1
fi
if [[ ! -f "${NAMES_FILE}" ]]; then
    echo "error: ${NAMES_FILE} is missing" >&2
    exit 1
fi

echo "Importing listed SVGs from ${SOURCE_DIR}"

# Context search order. First context that provides a name wins; the only
# upstream duplicate is folder-drag-accept-symbolic (places vs status).
CONTEXTS=(
    symbolic/actions
    symbolic/ui
    symbolic/status
    symbolic/places
    symbolic/devices
    symbolic/mimetypes
    symbolic/categories
    symbolic/emotes
    symbolic/legacy
    scalable/actions
    scalable/apps
    scalable/categories
    scalable/devices
    scalable/emblems
    scalable/emotes
    scalable/mimetypes
    scalable/places
    scalable/status
    scalable/ui
)

# Start from a clean slate so stale icons do not linger in the bundle.
mkdir -p "${ICON_DIR}"
rm -f "${ICON_DIR}"/*.svg

# Stand-ins for names Adwaita upstream does not ship, made after the import:
# - view-sidebar-symbolic: copy of sidebar-show-symbolic.svg
# - sidebar-hide-symbolic: horizontally mirrored sidebar-show-symbolic.svg
#   (matrix(-1 0 0 1 16 0) flips the 16x16 viewBox)
stand_ins=()
missing=()
while IFS= read -r line || [[ -n "${line}" ]]; do
    name="${line%%#*}"
    name="${name//[[:space:]]/}"
    [[ -n "${name}" ]] || continue
    # PIC's own artwork wins over Adwaita.
    [[ -e "${CUSTOM_DIR}/${name}.svg" ]] && continue
    found=""
    for context in "${CONTEXTS[@]}"; do
        if [[ -e "${SOURCE_DIR}/${context}/${name}.svg" ]]; then
            found="${SOURCE_DIR}/${context}/${name}.svg"
            break
        fi
    done
    if [[ -n "${found}" ]]; then
        cp "${found}" "${ICON_DIR}/${name}.svg"
    elif [[ "${name}" == view-sidebar-symbolic || "${name}" == sidebar-hide-symbolic ]]; then
        stand_ins+=("${name}")
    else
        missing+=("${name}")
    fi
done < "${NAMES_FILE}"

if [[ ${#missing[@]} -gt 0 ]]; then
    echo "error: ${SOURCE_DIR} does not ship these listed icons: ${missing[*]}" >&2
    exit 1
fi

for name in "${stand_ins[@]}"; do
    if [[ ! -e "${ICON_DIR}/sidebar-show-symbolic.svg" ]]; then
        echo "error: ${name} is made from sidebar-show-symbolic, which is not listed" >&2
        exit 1
    fi
    if [[ "${name}" == view-sidebar-symbolic ]]; then
        cp "${ICON_DIR}/sidebar-show-symbolic.svg" "${ICON_DIR}/view-sidebar-symbolic.svg"
    else
        sed 's/<g fill="#2e3436">/<g fill="#2e3436" transform="matrix(-1 0 0 1 16 0)">/' \
            "${ICON_DIR}/sidebar-show-symbolic.svg" > "${ICON_DIR}/sidebar-hide-symbolic.svg"
    fi
done

imported="$(find "${ICON_DIR}" -name '*.svg' | wc -l)"
custom="$(find "${CUSTOM_DIR}" -name '*.svg' | wc -l)"
echo "Imported ${imported} icons into resources/icons/, ${custom} custom icons"

# Regenerate icons.gresource.xml (sorted by served name, one <file> per SVG).
xml="${RESOURCE_DIR}/icons.gresource.xml"
{
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<gresources>'
    echo '  <gresource prefix="/picrs">'
    {
        find "${CUSTOM_DIR}" -name '*.svg' -printf 'custom-icons/%f\n'
        find "${ICON_DIR}" -name '*.svg' -printf 'icons/%f\n'
    } | LC_ALL=C sort -t/ -k2 | while read -r path; do
        name="${path#*/}"
        if [[ "${name}" == *-symbolic.svg ]]; then
            alias="icons/scalable/actions/${name}"
        else
            alias="icons/${name}"
        fi
        echo "    <file alias=\"${alias}\" compressed=\"true\" preprocess=\"xml-stripblanks\">${path}</file>"
    done
    echo '  </gresource>'
    echo '</gresources>'
} > "${xml}"

echo "Wrote ${xml}"

glib-compile-resources --sourcedir="${RESOURCE_DIR}" --target="${RESOURCE_DIR}/icons.gresource" "${xml}"
echo "Compiled ${RESOURCE_DIR}/icons.gresource ($(du -h "${RESOURCE_DIR}/icons.gresource" | cut -f1))"
