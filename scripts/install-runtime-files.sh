#!/usr/bin/env bash
# Runtime file selection: the files PIC reads at run time from its data
# directory (share/pic-rs), installed the same way by the AppImage and the
# Flatpak build.
#
#   install-runtime-files.sh SOURCE_DIR DEST_DIR
#
# Installs images/, themes/ and the onboarding tour screenshots. resources/ is
# NOT installed: build.rs compiles icons.gresource.xml into the binary and
# main.rs registers those embedded bytes, so the loose icon SVGs, the XML and
# the prebuilt icons.gresource are build inputs only. AppStream metadata,
# desktop icons, schemas and system icon themes have their own installers.

set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "Usage: $0 SOURCE_DIR DEST_DIR" >&2
    exit 2
fi
source_dir="$1"
dest_dir="$2"

for folder in images themes; do
    if [[ ! -d "$source_dir/$folder" ]] || [[ -z "$(find "$source_dir/$folder" -type f -print -quit)" ]]; then
        echo "Required runtime folder missing or empty: $source_dir/$folder" >&2
        exit 1
    fi
done

mkdir -p "$dest_dir"
for folder in images themes; do
    rm -rf "${dest_dir:?}/$folder"
    cp -a "$source_dir/$folder" "$dest_dir/$folder"
done

mkdir -p "$dest_dir/screenshots"
shopt -s nullglob
screenshots=("$source_dir"/images/onboarding/wiz-*.jpg)
if [[ ${#screenshots[@]} -eq 0 ]]; then
    echo "Onboarding screenshots missing: $source_dir/images/onboarding/wiz-*.jpg" >&2
    exit 1
fi
cp -a "${screenshots[@]}" "$dest_dir/screenshots/"
