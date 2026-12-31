# PIC Guide 5 — Crop Mode: Trim & Straighten

> **PIC V1 guide.** Screenshots show the supplied V1 interface.

*Part of the [PIC user guides](../../README.md).*

Crop Mode is PIC's little trimming workshop — a drag-anywhere crop box, a rule-of-thirds grid and a straighten slider. Nothing more, nothing less. Like everything in PIC's editor, cropping is **non-destructive**: your original photo is never cut, and you can reset at any time.

---

## Opening Crop Mode

1. Select a photo and open **Edit Mode** (the ✏️ pencil in the info bar, or right-click → Edit).
2. Switch to the **Crop** tab in the left panel. The crop workspace contains aspect ratios, orientation, straightening and Apply/Reset controls.

Your photo appears with a bright **crop rectangle** over it, ready to shape.

![PIC V1 — edit mode - crop](../../screenshots/screenshots-V1/edit%20mode%20-%20crop.jpg)

## Drag Your Crop

- **Drag the corners and edges** of the rectangle to resize it.
- **Drag inside** the rectangle to move it around the photo.
- The **rule-of-thirds grid** helps you place your subject — put eyes and horizons on the lines for a naturally balanced composition.

Everything outside the rectangle dims slightly, so you always see exactly what will be kept.

## Pick a Ready-Made Shape

Don't want to drag? Choose an **aspect ratio** and the crop box snaps to it:

| Shape | Great for |
| --- | --- |
| **Free** | Crop to any shape you like |
| **Original** | Keep the photo's own proportions |
| **1:1** | Square — profile pictures, social media |
| **4:3** | Classic photo prints and slideshows |
| **3:2** | The classic 35 mm film shape |
| **16:9** | Widescreen — TVs and monitors |
| **A4 / US Letter** | Printing on standard paper |

Alongside the ratios you can also flip the **Orientation** between **Landscape** and **Portrait** with one click. Since v1.0.5 the presets sit in rows of three on the Crop tab, with Landscape and Portrait as a pair and **Reset Crop** beside **Apply Crop**.

## Straighten — Level It Perfectly

Is the horizon doing its own thing? The **Straighten slider** on the Crop tab (shown in degrees) rotates the photo in tiny amounts while you watch. Combined with the grid overlay, getting a perfectly level shot takes five seconds.

Use the shared zoom slider to inspect framing more closely. Crop and straighten remain part of the edit recipe; export creates a new image with them applied.

## Perspective — Make Leaning Walls Upright

Point the camera up at a building and its walls lean towards each other. Straighten cannot fix that; the two **Perspective** sliders can:

- **Vertical** — for leaning walls. Drag right when they lean together at the top, left when they lean together at the bottom
- **Horizontal** — for a wall, sign or painting photographed from the side. Drag towards the side that is farther away, until its top and bottom edges are level

PIC trims the edges so that no empty corners show, so the photo's shape changes a little. If the whole photo is also tilted, use Straighten first. Drawings stay on their place in the photo.

## Apply It — or Change Your Mind

When the crop box looks right:

- Click **Apply Crop** — the photo is cropped in your library view. Remember: the *original file* on disk is never touched; the crop is saved as part of PIC's non-destructive edit recipe.
- **Reset Crop** brings back the full photo, puts Straighten and Perspective back to 0 and shows the crop box again. One Undo brings it all back.
- **Esc** cancels the pending crop and returns to the tools.

Changed your mind a week later? Open Edit Mode and hit **Reset** — the full original comes right back, because it was never actually cut.

---

**Previous guide:** [← Edit Mode](edit-mode.md) · **Back to the main README:** [Main documentation](../../README.md)

## V1 crop reminder

Cropping remains part of PIC's non-destructive editing workflow. Confirm the crop in the editor, then use Export when you need a new finished image file. The original photograph is not overwritten by saving the crop recipe.
