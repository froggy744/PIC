#!/usr/bin/env bash
# GTK 4.14 (Ubuntu 24.04, so the AppImage and the .deb, .rpm and Arch packages
# made from it) draws blurred coloured shadows at full strength: the shader of
# its default renderer forgets to multiply the colour by its transparency.
# Every soft glow in a theme turns solid, most of all in TRON. Newer GTK is fine.
#
# usage: scripts/fix-bundled-gtk-shadows.sh LIBGTK OUTPUT
# Writes the corrected shader to OUTPUT if LIBGTK has the fault, and nothing if
# it does not. The launcher (write_runtime_launcher in
# PIC-build-linux-one-script.sh) hands OUTPUT to GTK in place of its own.
set -euo pipefail
[[ $# -eq 2 && -s "$1" ]] || { echo "usage: $0 LIBGTK OUTPUT" >&2; exit 2; }
command -v gresource >/dev/null || {
    echo "gresource is missing (Ubuntu: libglib2.0-bin, Fedora: glib2-devel)" >&2; exit 1; }
resource=/org/gtk/libgsk/shaders/gl/gskgpuboxshadow.glsl
fault='^  _color = in_color;$'

if ! gresource list "$1" "$resource" | grep -qxF "$resource"; then
    echo "GTK shadows: no such shader in $1, nothing to fix"; exit 0
fi
shader="$(gresource extract "$1" "$resource")"
if ! grep -q "$fault" <<<"$shader" || ! grep -q '^color_premultiply (vec4 color)$' <<<"$shader"; then
    echo "GTK shadows: $1 is fine"; exit 0
fi
mkdir -p "$(dirname -- "$2")"
sed "s/$fault/  _color = color_premultiply (in_color);/" <<<"$shader" > "$2"
echo "GTK shadows: corrected shader written to $2"
