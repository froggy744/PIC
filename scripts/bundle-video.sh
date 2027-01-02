#!/usr/bin/env bash
# Put what PIC needs to play videos into an AppDir: the GStreamer plugins PIC
# uses, the program that lists them, and a small FFmpeg that can only decode.
# The distribution's own FFmpeg would bring over 200 MB of encoders and filters
# along; this one is about 8 MB, LGPL, and is compiled here from its source.
# Called by build_appimage in PIC-build-linux-one-script.sh. The Flatpak does
# not need it: the GNOME runtime has all of this.
set -Eeuo pipefail

die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
usage() {
    cat <<'HELP'
Usage: scripts/bundle-video.sh --source-for-host
       scripts/bundle-video.sh APPDIR LINUXDEPLOY FFMPEG_TAR WORK_DIR [linuxdeploy options]

  --source-for-host  print "name|sha256|url" of the FFmpeg source that fits
                     this computer's GStreamer FFmpeg plugin, and stop
HELP
}

# One FFmpeg per libavcodec number that the GStreamer plugin was made for.
# A new number needs a new row, tried with every file type PIC plays.
FFMPEG_SOURCES=(
    "60|ffmpeg-6.1.3.tar.xz|bc5f1e4a4d283a6492354684ee1124129c52293bcfc6a9169193539fbece3487"
    "62|ffmpeg-8.1.4.tar.xz|8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac"
)
PLUGINS=(
    coreelements typefindfunctions playback app opengl autodetect pulseaudio
    videoconvertscale videofilter deinterlace audioconvert audioresample volume
    isomp4 matroska avi mpegtsdemux mpegpsdemux videoparsersbad audioparsers
    libav video4linux2
)
VIDEO_DECODERS=h264,hevc,mpeg4,h263,h263i,h263p,mjpeg,mjpegb,mpeg1video,mpeg2video,mpegvideo,msmpeg4v1,msmpeg4v2,msmpeg4v3,vp8,vp9,wmv1,wmv2,wmv3,vc1,dvvideo
AUDIO_DECODERS=aac,aac_latm,mp1float,mp2float,mp3float,ac3,eac3,dca,amrnb,amrwb,alac,flac,opus,vorbis,adpcm_ima_wav,adpcm_ms,adpcm_ima_qt,pcm_alaw,pcm_mulaw,pcm_s16le,pcm_s16be
PARSERS=h264,hevc,mpeg4video,h263,mjpeg,mpegvideo,vp8,vp9,aac,aac_latm,mpegaudio,ac3,dca,opus,vorbis,vc1,flac

plugin_dir="$(pkg-config --variable=pluginsdir gstreamer-1.0 2>/dev/null)" || \
    die "The GStreamer development files are missing."
[[ -f "$plugin_dir/libgstlibav.so" ]] || die "The GStreamer FFmpeg plugin is missing: $plugin_dir/libgstlibav.so"
number="$(readelf -d "$plugin_dir/libgstlibav.so" | sed -n 's/.*\[libavcodec\.so\.\([0-9]*\)\].*/\1/p')"
name="" sha=""
for row in "${FFMPEG_SOURCES[@]}"; do
    [[ "${row%%|*}" == "$number" ]] && IFS='|' read -r _ name sha <<<"$row"
done
[[ -n "$name" ]] || die "No FFmpeg source is listed for libavcodec ${number:-unknown}; add it to scripts/bundle-video.sh."

case "${1:-}" in
    --source-for-host) printf '%s|%s|https://ffmpeg.org/releases/%s\n' "$name" "$sha" "$name"; exit 0 ;;
    -h|--help) usage; exit 0 ;;
esac
(($# >= 4)) || { usage >&2; exit 2; }
appdir="$1" linuxdeploy="$2" source_tar="$3" work="$4"
shift 4
[[ -d "$appdir/usr" && -x "$linuxdeploy" && -f "$source_tar" ]] || die "AppDir, linuxdeploy or the FFmpeg source is missing."
for plugin in "${PLUGINS[@]}"; do
    [[ -f "$plugin_dir/libgst$plugin.so" ]] || die "GStreamer plugin missing on this computer: libgst$plugin.so"
done
scanner="$(pkg-config --variable=pluginscannerdir gstreamer-1.0)/gst-plugin-scanner"
[[ -x "$scanner" ]] || die "gst-plugin-scanner is missing: $scanner"
printf '%s  %s\n' "$sha" "$source_tar" | sha256sum -c --quiet || die "Wrong FFmpeg source: $source_tar"

rm -rf "$work"
mkdir -p "$work/source" "$work/decoders"
tar -C "$work/source" --strip-components=1 -xf "$source_tar"
(
    cd "$work/source"
    ./configure --prefix="$work/decoders" --libdir="$work/decoders/lib" \
        --disable-everything --disable-autodetect --disable-programs --disable-doc \
        --disable-static --enable-shared --disable-network --disable-avdevice --disable-debug \
        --enable-decoder="$VIDEO_DECODERS,$AUDIO_DECODERS" --enable-parser="$PARSERS"
    make -j"$(nproc)"
    make install
) >"$work/build.log" 2>&1 || { tail -20 "$work/build.log" >&2; die "FFmpeg could not be compiled."; }
grep -q '^License: LGPL' "$work/build.log" || die "This FFmpeg is not LGPL."

target="$appdir/usr/lib/gstreamer-1.0"
mkdir -p "$target" "$appdir/usr/libexec"
arguments=()
for plugin in "${PLUGINS[@]}"; do
    cp -f "$plugin_dir/libgst$plugin.so" "$target/"
    arguments+=(--deploy-deps-only "$target/libgst$plugin.so")
done
cp -f "$scanner" "$appdir/usr/libexec/gst-plugin-scanner"
arguments+=(--deploy-deps-only "$appdir/usr/libexec/gst-plugin-scanner")
# The small FFmpeg comes first, so linuxdeploy copies it and not the computer's.
LD_LIBRARY_PATH="$work/decoders/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" APPIMAGE_EXTRACT_AND_RUN=1 \
    "$linuxdeploy" --appdir "$appdir" "$@" "${arguments[@]}"
install -Dm644 "$work/source/COPYING.LGPLv2.1" "$appdir/usr/share/doc/ffmpeg/COPYING.LGPLv2.1"
printf 'Source: https://ffmpeg.org/releases/%s\nBuilt by: scripts/bundle-video.sh\n' "$name" \
    > "$appdir/usr/share/doc/ffmpeg/SOURCE"

[[ -e "$appdir/usr/lib/libavcodec.so.$number" ]] || die "The video decoders were not bundled."
if compgen -G "$appdir/usr/lib/libx26*" >/dev/null; then
    die "The computer's full FFmpeg was bundled instead of the small one."
fi
printf 'Bundled video playback: %s plugins, %s\n' "${#PLUGINS[@]}" "${name%.tar.xz}"
