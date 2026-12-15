#!/usr/bin/env bash
# Verify an AppImage (or an AppDir) against scripts/appimage-bundle-rules.
#
#   scripts/check-appimage.sh [--release] [--rules FILE] <file.AppImage | AppDir>
#
# --release also applies the `release` rules (the Ubuntu 24.04 release build).
# Prints one line per rule and exits 1 if any rule fails, 2 on a usage error.
set -Eeuo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
rules="$script_dir/appimage-bundle-rules"
release=0
target=""
while (($#)); do
    case "$1" in
        --release) release=1 ;;
        --rules) rules="$2"; shift ;;
        -h|--help) sed -n '2,8p' "$0"; exit 0 ;;
        *) [[ -z "$target" ]] || { echo "check-appimage: one target only" >&2; exit 2; }
           target="$1" ;;
    esac
    shift
done
[[ -n "$target" && -e "$target" ]] || { echo "usage: check-appimage.sh [--release] [--rules FILE] <AppImage|AppDir>" >&2; exit 2; }
[[ -s "$rules" ]] || { echo "check-appimage: rules file missing: $rules" >&2; exit 2; }

work=""
cleanup() { [[ -z "$work" ]] || rm -rf "$work"; }
trap cleanup EXIT
if [[ -d "$target" ]]; then
    appdir="$(cd -- "$target" && pwd -P)"
else
    work="$(mktemp -d)"
    image="$(cd -- "$(dirname -- "$target")" && pwd -P)/$(basename -- "$target")"
    (cd "$work" && "$image" --appimage-extract >/dev/null 2>&1) || {
        echo "check-appimage: could not extract $target" >&2; exit 2; }
    appdir="$work/squashfs-root"
fi
binary="$appdir/usr/libexec/pic-rs"
[[ -f "$binary" ]] || { echo "check-appimage: no usr/libexec/pic-rs in $target" >&2; exit 2; }

failed=0
report() { # status rule detail
    printf '%-4s %-9s %s\n' "$1" "$2" "$3"
    [[ "$1" != FAIL ]] || failed=1
}
linked_names=""
linked() { # glob: does the binary link a library of that name?
    [[ -n "$linked_names" ]] || linked_names="$(ldd "$binary" 2>/dev/null | awk '{print $1}')"
    local name
    for name in $linked_names; do
        # shellcheck disable=SC2053
        [[ "$name" == $1 ]] && return 0
    done
    return 1
}
present() { # value: a path in the AppDir, or a file name glob under usr/lib
    if [[ "$1" == */* ]]; then
        [[ -e "$appdir/$1" ]]
    else
        find "$appdir/usr/lib" \( -type f -o -type l \) -name "$1" -print -quit | grep -q .
    fi
}
highest_glibc() {
    find "$appdir" -type f -print0 | xargs -0 -r strings 2>/dev/null |
        grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sed 's/GLIBC_//' | sort -uV | tail -n1
}

while read -r rule when value _; do
    [[ -z "${rule:-}" || "$rule" == \#* ]] && continue
    case "$when" in
        always) ;;
        release) ((release)) || { report skip "$rule" "$value (release only)"; continue; } ;;
        linked) linked "$value" || { report skip "$rule" "$value (not linked)"; continue; } ;;
        *) echo "check-appimage: unknown 'when' in rules: $when" >&2; exit 2 ;;
    esac
    case "$rule" in
        bundle)
            if present "$value"; then report ok "$rule" "$value"
            else report FAIL "$rule" "$value is missing"; fi ;;
        host)
            found="$(find "$appdir" \( -type f -o -type l \) -name "$value" -printf '%P\n' | head -n3 | tr '\n' ' ')"
            if [[ -z "$found" ]]; then report ok "$rule" "$value left to the host"
            else report FAIL "$rule" "$value is bundled: $found"; fi ;;
        no-export)
            exported="$(nm -D --defined-only "$binary" 2>/dev/null | awk '{print $NF}' |
                while read -r symbol; do
                    # shellcheck disable=SC2053
                    if [[ "$symbol" == $value ]]; then printf '%s ' "$symbol"; fi
                done | cut -c1-120)"
            if [[ -z "$exported" ]]; then report ok "$rule" "no $value exported"
            else report FAIL "$rule" "pic-rs exports $exported"; fi ;;
        glibc-max)
            max="$(highest_glibc)"
            if [[ -z "$max" || "$(printf '%s\n%s\n' "$max" "$value" | sort -V | head -n1)" == "$max" ]]; then
                report ok "$rule" "highest GLIBC ${max:-none} <= $value"
            else
                report FAIL "$rule" "references GLIBC $max, newer than $value"
            fi ;;
        *) echo "check-appimage: unknown rule: $rule" >&2; exit 2 ;;
    esac
done < "$rules"

if ((failed)); then
    echo "check-appimage: FAILED ($target)"
    exit 1
fi
echo "check-appimage: passed ($target)"
