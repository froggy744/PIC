# PIC V1 on Linux

For published V1 downloads, use [GitHub Releases](https://github.com/froggy744/PIC/releases). The instructions below also cover building from source; build filenames containing `REVISION` are illustrative and must be replaced with the actual artifact name.

**V1 screenshot refresh:** replace the existing screenshots mentioned in the AppStream section with current UI captures before publishing new marketing images. The old filenames remain references until replacement; the planned [creator-kit screenshot list](../creator-kit.md#v1-screenshot-checklist) is not yet a set of existing files.


Flatpak is PIC's primary Linux package. It builds against the selected GNOME
runtime, so the resulting application does not depend on the host distribution's
GLIBC, GTK4 or libadwaita versions. The AppImage target remains available for
compatible systems.

Run the build commands below from the repository root.

## Build prerequisites

Use `scripts/PIC-build-linux-one-script.sh` for new builds. It checks the selected
targets' host tools and development libraries, Rust crate cache, AppImage tool,
Flatpak SDK compatibility, and source archive checksums before compiling.
Missing dependencies are listed with an **Install/download? [y/N]** prompt.
Only an explicit `y` or `yes` permits setup; declining or providing no input
stops before compilation. Fedora (`dnf`) and Debian/Ubuntu (`apt-get`) host
packages can be installed through `sudo`; other distributions receive a list
to install manually. An older distribution may not provide the native GTK
versions required by AppImage; use the Flatpak target in that case.

Check and optionally set up dependencies without building:

```sh
./scripts/PIC-build-linux-one-script.sh local --check-dependencies
```

Build both packages from the current checkout:

```sh
./scripts/PIC-build-linux-one-script.sh local
```

Flatpak's temporary source/build/export tree lives under
`.flatpak-builder/pic-build-work` at the checkout root, beside builder state
on the same filesystem. `PIC_FLATPAK_STATE_DIR` relocates both state and this
temporary tree; dependency archives remain in `PIC_BUILD_CACHE`.

Local mode keeps local changes. Approved downloads populate dependency caches;
compilation and packaging run offline. Existing valid cache files are reused.
Add `--appimage-only` or `--flatpak-only` to check/build only that target.
`--arm64-deb-only` builds the [ARM64 .deb](#arm64-deb-for-debian-13) instead;
"both" does not include it.

If you prefer to install the basic host tools manually:

KDE Neon and Ubuntu:

```sh
sudo apt update
sudo apt install flatpak flatpak-builder cargo git tar
flatpak remote-add --user --if-not-exists flathub \
  https://dl.flathub.org/repo/flathub.flatpakrepo
```

Fedora:

```sh
sudo dnf install flatpak flatpak-builder cargo git tar
flatpak remote-add --user --if-not-exists flathub \
  https://dl.flathub.org/repo/flathub.flatpakrepo
```

Build the current checkout:

```sh
./scripts/PIC-build-linux-one-script.sh local --flatpak-only
```

To build a GitHub checkout instead, select the branch explicitly. Dependency
setup still asks for approval:

```sh
./scripts/PIC-build-linux-one-script.sh github --branch main --flatpak-only
```

Release tests run inside the Flatpak SDK before bundle export. Their temporary
development app ID lets Glycin decode SVG fixtures in an uninstalled build;
the exported app keeps its normal ID and decoder sandbox. Any test failure
stops packaging. `--skip-tests` is intended only for diagnostic
builds, not published releases.

## Install and launch

Install or replace the generated bundle (substitute its actual filename):

```sh
flatpak install --user --reinstall ./dist/PIC-1.0.0-REVISION-x86_64.flatpak
flatpak run io.github.froggy744.PIC
```

These commands are the same on KDE Neon, Ubuntu and Fedora. Desktop menus may
need a logout/login after Flatpak is installed for the first time.

PIC retains access to its existing native library at
`~/.local/share/pic-rs/library.db` and thumbnail cache under
`~/.cache/pic-rs`. Network shares use PIC's bundled direct SMB/libnfs
transports; GVfs and manually mounted shares are not required. PIC also uses
the host Avahi service to resolve discovered `.local` SMB/NFS server names
when the Flatpak runtime lacks host `nss-mdns`.

## Optional AppImage

Published AppImages are built by `.github/workflows/appimage-release.yml` on Ubuntu 24.04. That is the oldest Ubuntu LTS whose packaged GTK4 and libadwaita satisfy PIC's current GTK 4.12 and libadwaita 1.5 requirements. The release workflow verifies that the finished AppImage does not reference GLIBC symbols newer than 2.39 before uploading it (`check-appimage.sh --release`).

AppImages bundle non-GLIBC runtime libraries, including `libselinux`, so a host does not need to install those libraries separately. The exceptions are `libmount` and `libblkid`, which always come from the host: an older bundled `libmount` breaks GLib's mount monitor on newer hosts, so mounted drives stay unavailable. What must and must not be bundled is one list, `scripts/appimage-bundle-rules`; `scripts/check-appimage.sh [--release] FILE.AppImage` checks any AppImage against it (the build runs it, and the release workflow runs it with `--release`, which adds the Ubuntu-only rules and the GLIBC 2.39 ceiling). Local AppImage builds remain useful for development, but an AppImage built on a newer host such as Fedora can inherit that host's newer GLIBC requirements and should not be uploaded as the cross-distribution release artifact. Use the GitHub Actions artifact, or the AppImage attached automatically when a GitHub release is published, for public releases and AppImage catalog testing.

GTK 4.14, which Ubuntu 24.04 has, draws blurred coloured shadows at full strength in its default renderer. `scripts/fix-bundled-gtk-shadows.sh` puts a corrected shader beside PIC's runtime files when the bundled GTK has that fault, and the launcher hands it to GTK with `G_RESOURCE_OVERLAYS`. The packages made from the AppImage carry it too; the Flatpak has a newer GTK and does not need it. So compare a theme in the package, not only with `cargo run`.

Videos need GStreamer. `scripts/bundle-video.sh` copies the plugins PIC uses into the AppImage and compiles a small FFmpeg that only decodes (about 8 MB, LGPL), because the distribution's own would add over 200 MB. The build asks once to download that FFmpeg source and checks its sha256. The version must fit the GStreamer FFmpeg plugin of the computer that builds (`FFMPEG_SOURCES` in the script). Plugins of the host are never loaded. The Flatpak uses the GNOME runtime's GStreamer and its codecs extension, and the ARM64 `.deb` depends on Debian's GStreamer packages.

The release build sets `PIC_APPIMAGE_UPDATES=1`, so AppImage managers such as AppManager and AppImageUpdate can find new releases (#309). It adds `X-AppImage-*` keys to the desktop entry, embeds the update information from the `updates` row of `scripts/appimage-bundle-rules`, and writes a `.AppImage.zsync` file, which is attached to the release after the AppImage. `check-appimage.sh --release --tag vX.Y.Z` fails if any of these is missing or the AppImage's version is not the release tag's. Keep one AppImage per release: managers pick the file by name pattern. Local builds carry none of this, so they are not offered the public release as an update.

Startup timing diagnostics are off by default. Set `PIC_STARTUP_TRACE=1` when launching PIC to print startup timings; navigation and other diagnostics remain separately opt-in through their `PIC_*_TRACE` environment variables.

```sh
./scripts/PIC-build-linux-one-script.sh local --appimage-only
```

To remove the AppImage and its matching GNOME launcher and icon, pass its path
to the build script:

```sh
./scripts/PIC-build-linux-one-script.sh --uninstall-appimage "$PWD/dist/PIC-1.0.0-REVISION-x86_64.AppImage"
```

The command also removes the launcher and icon if the AppImage file was already
deleted, provided the launcher's `Exec` entry still points to that path. It
leaves the Flatpak launcher, Flatpak icon and PIC photo catalogue in place.

The AppImage is not the primary cross-distribution package because a binary
built on a newer distribution can require a newer GLIBC than the target system.

### Storage migration

PIC stores libraries, backups and the library registry (`libraries.json`) under
`~/.local/share/pic-rs`, and thumbnails under `~/.cache/pic-rs/thumbs`. The
AppImage and the Flatpak share this registry. Earlier versions kept a separate
registry for each package under `~/.config/pic-rs` and
`~/.var/app/io.github.froggy744.PIC/config/pic-rs`; on first startup PIC merges
both into the shared registry by database path and leaves the old files in place.
Imported overlay images live in `~/.cache/pic-rs/thumbs/overlay`; retain this
folder when clearing caches manually, since photo edits reference these assets.
The application's thumbnail cleanup preserves overlays.

On first startup, PIC migrates existing `picasa-rs` storage and repairs managed
paths in the library registry and databases. The renamed Flatpak also migrates
application storage from the previous `io.github.you.PicRs` sandbox and the
older `io.github.you.PicasaRs` sandbox. Close the
older version before starting the upgraded application. If matching files exist
in both locations, migration stops and preserves both copies for resolution.
Original photo folders and filenames outside application storage are unchanged.

## .deb, .rpm and Arch packages

`scripts/build-native-packages.sh` repackages a finished AppImage for Ubuntu
(`.deb`), Fedora (`.rpm`) and Arch (`.pkg.tar.zst`). It compiles nothing: the
AppImage's own files go into `/opt/pic`, with a `pic-rs` command, menu entry,
icon, AppStream metadata and license under `/usr`.

Packages are made and attached to releases by hand; no workflow builds them.

### Make the packages

1. Install [nFPM](https://nfpm.goreleaser.com) (tested with 2.49.0) and
   `binutils`. If nFPM is not in `PATH`, set `PIC_NFPM=/path/to/nfpm`.
2. Download the AppImage from the GitHub release. Do not use one built on
   Fedora: its packages need Fedora's newer glibc, and SVG images such as the
   welcome logo can be missing on other distributions.
3. Run from the repository root:

```sh
./scripts/build-native-packages.sh --appimage /path/to/PIC.AppImage --version 1.0.5.1
```

The packages are written to `dist/`. Use `--format deb`, `--format rpm` or
`--format archlinux` for only one, and `--dist DIR` for another folder. Only
x86_64 is supported. The script runs the AppImage to unpack it, so use only an
AppImage you trust.

### Version numbers

`--version` accepts only numbers and dots, because distributions order letters
and hyphens differently. PIC `1.0.5-b` is newer than 1.0.5, so it is packaged
as `1.0.5.1`. Every package must have a higher version than the previous one.

### Dependencies

The minimum glibc version and the host libraries are read from the AppImage.
If it needs a host library the script does not know, the script stops; add the
Debian and Arch package names to `HOST_LIBRARIES` in the script.

Libraries that are opened only at run time (libGL, libEGL, libGLESv2,
libfontconfig, libpulse-simple) cannot be found that way and are listed in the script by hand,
as is `gsettings-desktop-schemas`, which GTK needs for the text size on
Wayland.

The script also stops if the AppImage needs a glibc newer than 2.39, the
Ubuntu 24.04 ceiling the GitHub build enforces; an AppImage built on Fedora
does. Pass `--allow-new-glibc` to package it anyway for a local test, but do
not publish those packages.

The GitHub-built 1.0.5 and 1.0.6 AppImages need glibc 2.39. Their packages
pass the container test below in Ubuntu 24.04, Fedora 44 and Arch. Debian 12's
glibc is too old.

### Install and uninstall

Adjust the filenames to the version you built:

```sh
sudo apt install ./pic-rs_1.0.5.1-1_amd64.deb            # Ubuntu
sudo dnf install ./pic-rs-1.0.5.1-1.x86_64.rpm           # Fedora
sudo pacman -U ./pic-rs-1.0.5.1-1-x86_64.pkg.tar.zst     # Arch

sudo apt remove pic-rs       # Ubuntu
sudo dnf remove pic-rs       # Fedora
sudo pacman -Rs pic-rs       # Arch
```

Uninstalling removes the program but keeps photos and the library in
`~/.local/share/pic-rs`. There is no package repository, so updates are
installed by hand. The packages share PIC's application ID and library with the
Flatpak: quit a running Flatpak before starting the installed package.

### Test the packages

Before uploading, test all three packages in throwaway containers. It needs
rootless `podman` and no sudo:

```sh
./scripts/test-native-packages.sh --packages dist/v1.0.6-packages
```

For each of Ubuntu 24.04, Fedora 44 and Arch it installs the package with its
dependencies, opens a photo on a private Xvfb screen with a temporary home
folder and D-Bus session, checks that the PIC window appears and the log has no
panic or critical error, then uninstalls and checks that nothing is left in
`/usr/bin/pic-rs` or `/opt/pic`. It ends with `All packages passed`, or names
the distros that failed and exits with an error. Your own library and desktop
are never used.

Screenshots and logs go to `reports/package-tests/`; look at the screenshots
for the welcome logo, which shows the SVG loader works. Use `--distro "ubuntu
arch"` to test only some. The first run downloads the three base images; remove
them later with `podman rmi ubuntu:24.04 fedora:44 archlinux`.

The log may show an accessibility-bus warning (no such bus in the test) and,
on Fedora, `libpcre2 ... no version information`: the launcher's own `grep`
loads the bundled library. Both are harmless.

### ARM64 .deb for Debian 13

```sh
./scripts/PIC-build-linux-one-script.sh local --arm64-deb-only
```

It is also choice 4 in the script's menu. It asks for the version, builds the
checkout as it is, with uncommitted changes, and writes
`dist/vX.Y.Z-packages/pic-rs_X.Y.Z-1_arm64.deb`. Use a higher version than the
installed one, or `apt` will not update it; an existing file is never replaced.
No tests run. To build the last commit instead, without uncommitted changes:

```sh
./scripts/build-arm64-deb.sh --version 1.10.0.1
```

Both cross-compile on an x86_64 computer, in a throwaway Debian 13 container
(`podman`, no sudo; it downloads what it needs). Unlike the amd64 package it uses the system's own
GTK and libadwaita, and is tested on Debian 13 only. Ubuntu 24.04 ARM64 has
every library it asks for, so it should install there too; PIC has not been
tried there. See #334.

## Other package tools

For Windows, open PowerShell in the folder containing the executable and
run the script by path:

```powershell
powershell.exe -ExecutionPolicy Bypass -File C:\path\to\PIC\scripts\build.windows.ps1
```

The caller's current directory supplies the executable and receives the runtime.

## Software-center app information

The Flatpak package installs AppStream metadata from
`resources/io.github.froggy744.PIC.metainfo.xml`. It supplies the app description,
developer, release version, project links and screenshot URLs for software
centers. Packaging updates the ID, desktop entry reference and version to
match the selected build, including `PIC_APP_ID` overrides.

The current documentation media lives in [`screenshots/screenshots-V1`](../../screenshots/README.md), including `grid metadata view.jpg`, `edit mode - tools.jpg` and the walkthrough MP4s. Older captures are archived under `screenshots/rc`.

AppStream screenshot URLs still reference the earlier asset paths. Updating those URLs in the packaging metadata is a separate packaging change; this V1 documentation refresh does not modify runtime resources. When updating packaging, select the V1 JPGs and pin published URLs to a release tag or commit. Software centers may cache old images.

Rebuild the Flatpak to include the new app information:

```sh
./scripts/PIC-build-linux-one-script.sh local --flatpak-only
```

Validate metadata without network access:

```sh
appstreamcli validate --no-net --explain resources/io.github.froggy744.PIC.metainfo.xml
```

Preview it in GNOME Software if installed:

```sh
gnome-software --show-metainfo resources/io.github.froggy744.PIC.metainfo.xml
```

Display and caching of screenshots depend on the software center. This adds
package metadata; repository publication remains a separate step.

## AppImage and Flatpak launchers

AppImage GNOME integration creates `io.github.froggy744.PIC.AppImage.desktop`
and a separate AppImage icon in the user's data directory. Flatpak uses
`io.github.froggy744.PIC.desktop` and its own icon, so uninstalling the AppImage
does not affect the Flatpak. Existing user-edited AppImage launchers are
preserved during builds; uninstall removes one only when its `Exec` entry
matches the AppImage path supplied.

Older AppImage builds may have left a local `io.github.froggy744.PIC.desktop`
entry pointing to a removed file. If that happens, back up that specific
AppImage entry outside `~/.local/share/applications/`; keep Flatpak's exported
desktop entry. New builds use the separate AppImage desktop filename.

## OS testing screenshots

The [OS testing gallery](../../screenshots/testingOS/README.md) contains supplied captures from Ubuntu (light and dark), Kubuntu, Fedora and the system labelled CashyOS. Refer to the gallery for the captured appearance on each system.
