#!/usr/bin/env bash
# Runtime file selection: the files PIC reads at run time from its data
# directory (share/pic-rs), installed the same way by the AppImage and the
# Flatpak build.
#
#   install-runtime-files.sh SOURCE_DIR DEST_DIR
#
# Installs themes/ and images/theme/ (album cover and bookshelf artwork, read
# through resolve_runtime_dir). Not installed, because the binary embeds them:
# - resources/: build.rs compiles icons.gresource.xml into the binary and
#   main.rs registers those bytes; the loose SVGs, the XML and the prebuilt
#   icons.gresource are build inputs only.
# - images/onboarding/ (the setup tour images): include_bytes! in
#   src/library_home/setup.rs.
# AppStream metadata, desktop icons, schemas and system icon themes have their
# own installers.

set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "Usage: $0 SOURCE_DIR DEST_DIR" >&2
    exit 2
fi
source_dir="$1"
dest_dir="$2"

runtime_folders=(themes images/theme)

for folder in "${runtime_folders[@]}"; do
    if [[ ! -d "$source_dir/$folder" ]] || [[ -z "$(find "$source_dir/$folder" -type f -print -quit)" ]]; then
        echo "Required runtime folder missing or empty: $source_dir/$folder" >&2
        exit 1
    fi
done

mkdir -p "$dest_dir"
rm -rf "${dest_dir:?}/themes" "${dest_dir:?}/images" "${dest_dir:?}/screenshots"
for folder in "${runtime_folders[@]}"; do
    mkdir -p "$(dirname "$dest_dir/$folder")"
    cp -a "$source_dir/$folder" "$dest_dir/$folder"
done
