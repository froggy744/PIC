#!/usr/bin/env bash
# Verify an AppImage (or an AppDir) against scripts/appimage-bundle-rules.
#
#   scripts/check-appimage.sh [--release] [--tag TAG] [--rules FILE] <file.AppImage | AppDir>
#
# --release also applies the `release` rules (the Ubuntu 24.04 release build).
# --tag requires the AppImage's version to be that release tag's (v1.0.8 is 1.0.8).
# Prints one line per rule and exits 1 if any rule fails, 2 on a usage error.
set -Eeuo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
rules="$script_dir/appimage-bundle-rules"
release=0
tag=""
target=""
while (($#)); do
    case "$1" in
        --release) release=1 ;;
        --rules) rules="$2"; shift ;;
        --tag) tag="$2"; shift ;;
        -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
        *) [[ -z "$target" ]] || { echo "check-appimage: one target only" >&2; exit 2; }
           target="$1" ;;
    esac
    shift
done
[[ -n "$target" && -e "$target" ]] || { echo "usage: check-appimage.sh [--release] [--tag TAG] [--rules FILE] <AppImage|AppDir>" >&2; exit 2; }
[[ -s "$rules" ]] || { echo "check-appimage: rules file missing: $rules" >&2; exit 2; }

work=""
image=""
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
update_problem() { # update information: why managers cannot follow this AppImage
    local expected="$1" embedded zsync="$image.zsync" header
    embedded="$("$image" --appimage-updateinformation 2>/dev/null || true)"
    [[ "$embedded" == "$expected" ]] || { echo "update information is '${embedded:-missing}'"; return; }
    # shellcheck disable=SC2053
    [[ "$(basename -- "$zsync")" == ${expected##*|} ]] || { echo "$(basename -- "$zsync") does not match ${expected##*|}"; return; }
    [[ -s "$zsync" ]] || { echo "$(basename -- "$zsync") is missing"; return; }
    # The text header ends at the first empty line; checksums follow.
    header="$(LC_ALL=C sed '/^$/q' "$zsync" | tr -d '\0')"
    grep -Fxq "URL: $(basename -- "$image")" <<<"$header" &&
        grep -Fxiq "SHA-1: $(sha1sum < "$image" | cut -d' ' -f1)" <<<"$header" ||
        echo "$(basename -- "$zsync") describes another file"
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
        updates)
            [[ -n "$image" ]] || { report skip "$rule" "AppImage file only"; continue; }
            problem="$(update_problem "$value")"
            if [[ -z "$problem" ]]; then report ok "$rule" "$value"
            else report FAIL "$rule" "$problem"; fi ;;
        *) echo "check-appimage: unknown rule: $rule" >&2; exit 2 ;;
    esac
done < "$rules"

if [[ -n "$tag" ]]; then
    # Managers compare the two; a difference looks like an update for ever.
    version="$(sed -n 's/^X-AppImage-Version=//p' "$appdir"/usr/share/applications/*.desktop 2>/dev/null | head -n1)"
    if [[ "$version" == "${tag#[vV]}" ]]; then report ok version "$version is release $tag"
    else report FAIL version "AppImage version '${version:-missing}' is not release $tag"; fi
fi

if ((failed)); then
    echo "check-appimage: FAILED ($target)"
    exit 1
fi
echo "check-appimage: passed ($target)"
