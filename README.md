<p align="center">
  <img src="docs/assets/github/pic-banner-v1.07.jpg" alt="PIC — Rediscover your photography." width="100%">
</p>

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/github/pic-logo-dark-mode.png">
    <img src="docs/assets/github/pic-logo-light-mode.png" alt="PIC — Personal Image Catalogue" width="380">
  </picture>
  <h3>Rediscover your photography.</h3>
  <p><strong>The classic photo-library experience, reimagined for Linux.</strong></p>
  <p>PIC (Personal Image Catalogue) is a free, open-source photo manager and editor for Linux. Browse and organise photos where they already live, make non-destructive edits, and create collages — all in a native Rust and GTK4/libadwaita app.</p>
  <p><strong>Local-first. No cloud account. No subscription.</strong> Your originals stay in their folders.</p>
  <p><strong><a href="https://froggy744.github.io/PIC/">Visit the PIC website</a></strong> · <a href="https://froggy744.github.io/PIC/#videos">Watch the videos</a> · <a href="https://froggy744.github.io/PIC/#download">Download</a></p>
</div>

<p align="center">
  <a href="https://github.com/froggy744/PIC/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/froggy744/PIC?display_name=tag&amp;label=latest%20release"></a>
  <a href="https://github.com/froggy744/PIC/releases"><img alt="GitHub Downloads" src="https://img.shields.io/github/downloads/froggy744/PIC/total?label=downloads"></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <img alt="Linux application" src="https://img.shields.io/badge/platform-Linux-333?logo=linux&amp;logoColor=white">
  <img alt="Built with Rust and GTK4" src="https://img.shields.io/badge/Rust-GTK4%20%2F%20libadwaita-orange?logo=rust&amp;logoColor=white">
</p>

## Download and install

**[Get the latest PIC release](https://github.com/froggy744/PIC/releases/latest)**: AppImage, Flatpak, `.deb` (Ubuntu/Debian), `.rpm` (Fedora) and Arch packages, plus source archives. The [Linux installation guide](docs/build/linux.md) covers setup, and the [getting started guide](docs/guides/getting-started.md) walks through first launch, import and browsing.

PIC is Linux-focused; Windows builds are experimental and are not a supported V1 download.

<p align="center">
  <img src="docs/assets/github/pic-hero.jpg" alt="PIC photo library and editing experience" width="100%">
</p>

## A photo library made for browsing

- **Browse** — Grid, Photo Wall, Masonry and Honeycomb layouts, Focus mode for culling, plus a fullscreen viewer with zoom and navigation.
- **Organise** — Albums and rule-based Smart Albums, favourites, star ratings, tags, metadata filters, search by name, date, album or tag, sorting, and multiple libraries with one-click switching.
- **Edit** — Exposure and colour adjustments, filters, crop and straighten, and layers of drawings, text and overlays. Recipes keep edits non-destructive; export makes a separate file.
- **Create** — Grid, Mosaic and Smart AI collages, screensavers, printing and export.
- **Make it yours** — Appearance themes, album covers, Bookshelf and Cover Flow layouts. The screensaver also offers a photo Cover Flow.

Import from folders and supported cameras or SD cards, and browse supported SMB/NFS network shares. PIC does not upload your collection to a cloud service. PIC is a photo manager, not a backup solution; keep separate backups of your original photographs.

## See PIC in action

**New in v1.0.9:** a photostrip under the open photo, the original beside your edit, a new RAW Auto, more editing tools such as a colour mixer, colour grading on a wheel and Dehaze, and your own presets and Lightroom presets. [Watch the new editing tools](https://froggy744.github.io/PIC/assets/video/editor.mp4) or read the [v1.0.9 release notes](docs/releases/v1.0.9.md).

<p align="center">
  <img src="screenshots/v1.09/colour-grading.jpg" alt="PIC editor: Colour Grading with the One shape on the wheel, warming fireworks over Table Mountain" width="100%">
  <br><em>Colour Grading, new in v1.0.9</em>
</p>

**New in v1.0.8:** tone curves with a live histogram, a navigator for zoomed photos, drag and drop onto albums, and a notice when a new version is ready. Read the [v1.0.8 release notes](docs/releases/v1.0.8.md).

**New in v1.0.7.1:** export photo metadata to CSV, RAW Auto, three new themes and smoother scrolling. Read the [v1.0.7.1 release notes](docs/releases/v1.0.7.1.md).

The new themes, **Darkroom**, **Gallery White** and **WhiteSur Duo**:

<p align="center">
  <img src="screenshots/v1.07.1/theme-darkroom.jpg" alt="PIC v1.0.7.1 Library Home in the Darkroom theme, neutral charcoal with an amber accent" width="100%">
  <br><em>Darkroom</em>
</p>

<p align="center">
  <img src="screenshots/v1.07.1/theme-gallery-white.jpg" alt="PIC v1.0.7.1 Library Home in the Gallery White theme, white walls with black outlines" width="100%">
  <br><em>Gallery White</em>
</p>

<p align="center">
  <img src="screenshots/v1.07.1/theme-whitesur-duo.jpg" alt="PIC v1.0.7.1 Library Home in the WhiteSur Duo theme, a dark sidebar beside light pages" width="100%">
  <br><em>WhiteSur Duo</em>
</p>

**New in v1.0.7:** Scene2 RAW development, a cinematic Library Home, Settings 2.0, Smart Album Time blocks, Activity and Operation Reports, Print 2.0, new Draw shapes, desktop screenshots and collage borders with a gap. Read the [v1.0.7 release notes](docs/releases/v1.0.7.md).

<p align="center">
  <img src="screenshots/v1.07/library-home-hero.jpg" alt="PIC v1.0.7 Library Home with the hero photo and Explore your library shortcuts" width="100%">
</p>

<p align="center">
  <img src="screenshots/v1.07/settings.jpg" alt="PIC v1.0.7 Settings window" width="100%">
</p>

Choose between the Matrix Rain screensaver and Matrix Ken Burns, which overlays animated code on a slowly moving photo:

<p align="center">
  <img src="screenshots/v1.07/screensaver-matrix.jpg" alt="PIC screensaver settings with Matrix Rain selected and Matrix Ken Burns available" width="100%">
</p>

Explore the [full screenshot gallery](docs/SHOWCASE.md) for albums, editing, collages, themes and more. Earlier highlights are in the [v1.0.6 release notes](docs/releases/v1.0.6.md) (Compare Mode and the Christmas themes) and the [v1.0.5 release notes](docs/releases/v1.0.5.md) (Smart Albums and Focus mode).

## Documentation

- [PIC website](https://froggy744.github.io/PIC/): feature tour, themes and videos
- [Getting started](docs/guides/getting-started.md) · [Navigation and viewer](docs/guides/navigation.md)
- [Library, albums and search](docs/guides/library.md) · [Folders and network shares](docs/guides/folders.md)
- [Edit Mode](docs/guides/edit-mode.md) · [Crop Mode](docs/guides/crop-mode.md)
- [Themes](docs/THEMES.md) · [All user guides](docs/README.md)
- [Complete visual showcase](docs/SHOWCASE.md) · [All screenshots and videos](screenshots/README.md)
- [Build from source and Linux packaging](docs/build/linux.md) · [Contributing](CONTRIBUTING.md) · [License](LICENSE)
- [Creator and press kit](docs/creator-kit.md)

## Contribute and connect

PIC is an independent open-source project inspired by classic Picasa and iPhoto. It is not affiliated with Google or Apple. Contributions, bug reports and ideas are welcome: [Contributing](CONTRIBUTING.md) · [Issues](https://github.com/froggy744/PIC/issues) · [Discussions](https://github.com/froggy744/PIC/discussions).
