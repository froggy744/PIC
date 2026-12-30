# PIC Guide 4 — Edit Mode: Quick Fixes, Sliders & Filters

> **PIC V1 guide.** Screenshots show the supplied V1 interface.

*Part of the [PIC user guides](../../README.md).*

PIC's Edit Mode is for the everyday fixes — the ones you used to open a heavy photo editor for. Brighten a dark room, warm up a sunset, straighten a horizon, try a filter. Done in a minute, without ever leaving your library.

**And it's completely safe:** editing is *non-destructive*. Your original file is never overwritten. Every edit is just a recipe saved in PIC's library — Reset always brings the photo back to exactly how it was.

---

## Opening Edit Mode

You have three easy ways in:

- Select a photo and click the **✏️ pencil** in the bottom info bar,
- **Right-click** the photo and choose Edit, or
- Press the Edit button while viewing the photo large.

The photo area becomes the editor: controls on the left, your photo big on the right, and the photo's details still visible in the bottom bar.

![PIC V1 — edit mode - tools](../../screenshots/screenshots-V1/edit%20mode%20-%20tools.jpg)

[Watch the V1 walkthrough (MP4)](../../screenshots/screenshots-V1/walkthrough-V1.mp4).

At the top you'll find **Undo, Redo, Reset, Export and Copy** in one strip, the six tabs in the middle, and **Close** and **Done** at the right end. The shared zoom slider in the bottom bar controls editor magnification. Use the 1:1 control to inspect detail.

## The Six Tabs: Tools · Filters · Crop · Overlays · Text · Draw

The left panel has six tabs:

### 🛠 Tools — sliders and one-click fixes

This is where the everyday corrections live, in friendly groups:

**Quick fixes** are on the Filters tab in a two-column grid: Auto Enhance, Auto Contrast, Auto Colour, and Auto Brightness. Auto Enhance combines conservative colour, contrast, and brightness analysis, with low-light and shadow recovery that protects detected portrait skin and bright sunset/high-key detail. It is stored separately from the three individual automatic controls. All four are non-destructive and can be undone, redone, or reset with the rest of the recipe.

Auto Enhance processes the decoded display-referred image. For RAW files it cannot restore sensor detail already clipped or discarded by the RAW decoder, and editor previews may use a camera preview until native detail is requested.

**Intensity** (called Filter Amount before v1.0.5) sits immediately below Auto Contrast and Auto Colour. Adjust the strength of Newspaper, Old Photo, any named filter, B&W or Sepia from **0% (unfiltered) to 100% (full style)**. The slider is disabled while Original is selected. It affects only the creative filter, not Auto Contrast/Colour, Fill Light, Shadows or other manual tools. Amount is stored in the non-destructive recipe; older saved photos default to 100%.

![PIC v1.0.5 — editor Tools panel](../../screenshots/v1.05/editor-tools.jpg)

The Tools panel has three tabs: **Light**, **Colour** and **Detail**. A small number beside a name counts what you changed there. PIC remembers the tab you used last.

**Light** has the tone curve over the histogram of your photo, and under it five faders from dark to light; up is more:
- **Blacks / Whites** — set the darkest and brightest tones
- **Shadows** — independently open or deepen the darker tonal regions
- **Exposure** — brighten or darken the whole photo
- **Highlights** — darken or brighten bright regions without affecting deep shadows

Under them:
- **Contrast** — punchy or soft
- **Fill Light** — broadly lift lower midtones using a luminance-preserving curve

After **RAW Auto**, **Auto, area by area** sets its strength, and amber marks beside the faders show what it did, in EV (Blacks in percent). It works on top of your own values, which stay where you put them. What it did to detail is on the **Detail** tab.

The small percentages in the corners say how much of the photo is pure black or pure white in at least one colour. The mark lights up when it matters, in the colour that is lost (or plain when all of them are). They are measured on a small copy, so tiny spots are not counted. Colour and Detail show the same under a small histogram.

**Colour** has two screens, **Adjust** and **Grading**. A dot on a screen's button means it holds changes. Adjust starts with:
- **Auto**, beside White balance — PIC looks for the grey and white parts of the photo and sets Warmth and Tint to make them neutral, in one Undo step. If it finds none, as in a photo of only leaves or blossom, it says so and changes nothing; use Pick then
- **Pick**, beside White balance — click something that should be grey or white, and PIC sets Warmth and Tint to make it neutral. The ring shows red, green and blue in percent; equal values are neutral. Right-click the photo or press Esc to stop
- **Warmth** — cooler blues or golden warmth
- **Tint** — shift between green and magenta
- **Vibrance** — boost muted colours more than already vivid ones
- **Saturation** — from gentle to vivid

**Colour mixer** (under the sliders in Adjust): choose one of the eight colours, then change only that colour in the photo. Or click **Pick** beside its heading and click a colour in the photo. A ring round the pointer shows the colour there and which of the eight a click chooses. It stays on until you right-click the photo, press Esc or click the button again, and dragging still moves a zoomed photo. The dot before the name, and the sliders, then show the colour you picked; the sliders still change every colour of that name in the photo. **Blacks**, **Greys** and **Whites**, at the end of the row, have no colour of their own, so their sliders add one: **Colour** chooses it, **Amount** sets how much, and **Luminance** makes that tone darker or lighter. They change that tone in the whole photo, so dark hair can change with a black jacket. A dot under a button marks the colours you have changed. **Reset oranges** (or the colour you chose) clears that colour.
- **Hue** — turn it towards its neighbours, for example green towards yellow or aqua
- **Saturation** — from grey to vivid
- **Luminance** — darker or brighter, for example a deeper blue sky

**Grading** (from v1.0.9): give the shadows, midtones and highlights colours that go together. Choose a shape, then drag any of its three dots on the wheel: round for the colour, outwards for more. The whole shape turns with it, and one Undo takes back the whole drag.
- **Near** — three neighbouring colours, calm and natural
- **Split** — shadows opposite midtones and highlights, the film look
- **One** — one colour, strongest in the highlights
- **Triad** — three colours evenly spread; bold, so keep it weak
- **Free** — move each dot by itself
- **Strength** — how much colour is added
- **Balance** — let more of the photo count as shadows (left) or as highlights (right)

Every shape starts with its own colours, whatever you chose before, and clicking the chosen shape again clears the grading. It changes colour, not brightness, and also tones black and white photos. With the wheel focused, the **arrow keys** turn and strengthen it, and **Page Up/Down** select another dot.

![Colour Grading with the One shape on the wheel, warming fireworks over Table Mountain](../../screenshots/v1.09/colour-grading.jpg)

**Detail** has three groups. Presence:
- **Texture** — bring out medium detail such as bark, fabric and skin, or soften it, without halos or extra noise
- **Clarity** — increase or soften midtone local contrast without pushing all colours
- **Dehaze** — clear mist, haze and glare, estimated from the whole photo, or add a misty look

Sharpen and noise:
- **Sharpen** — enhance small-scale image edges
- **Noise** — soften noise and fine texture while keeping edges (called Smooth up to v1.0.8)
- **Colour Noise** — even out coloured speckles in dark or high-ISO photos, without softening detail

Effects:
- **Vignette** — darken or lighten the corners
- **Grain** — add deterministic monochrome film texture; zero leaves the image unchanged

Move any slider and the preview updates instantly. The numbers next to each slider show exactly how far you've pushed it; two-sided sliders show a sign and fill from the middle, so a slider at 0 is empty. The mouse wheel scrolls the panel. Click a slider first and the wheel changes that slider until the pointer leaves it (or hold Ctrl over any slider). **Reset light**, **Reset colour** or **Reset detail**, at the bottom, returns the open tab to neutral and leaves RAW Auto. **Reset adjustments** does all three tabs and takes RAW Auto off too; filters, crop and layers stay. Each is one undo step. **Straighten** is on the Crop tab.

Drag the divider beside the panel to make it narrower. In Colour and Detail, a group you changed has a dot and a small reset arrow in its heading: the arrow puts only that group back to neutral, in one undo step.

The **curve** at the top of the Light tab lies over the histogram of your photo with its edits (red, green and blue). The curve and the faders work separately: moving one does not move the other. Shadows are on the left, highlights on the right.
- **Drag** anywhere to bend the curve there: up is brighter, down is darker. Drag a point to move it, or an end to set the black or white point.
- **RGB, R, G, B** choose what the curve changes: all colours together, or only red, green or blue. A colour shows only its own histogram, and a dot marks each curve you have changed.
- **Double-click or right-click** a point to remove it. **Reset curve** straightens the curve you are looking at; it shows only when that curve is bent.
- With the graph focused, the **arrow keys** nudge the selected point, **Page Up/Down** select another and **Delete** removes it.

A curve has up to ten points and is saved, copied, exported and undone like every other edit.

**Navigator:** when you zoom in, a small preview of the whole photo appears in the corner, in Edit and in the normal viewer. Drag its box, or click elsewhere in it, to move the view. It moves to the top corner when you look at the photo's bottom right corner.

### 🎨 Filters — one-tap looks with live previews

The Filters tab shows your photo as a grid of **live preview tiles** — every filter rendered on *your actual photo*, so what you see is exactly what you get. For instant impact try **Wow** (deep blacks, punchy contrast, vivid teal-and-orange colour) or **Clarendon**, **Gingham, Juno, Lark, Valencia, Walden**, plus fun ones like **Pencil Sketch, Disposable Film, Digicam Flash, Dream Glow, Cinematic** and **Golden Hour**, **Old Photo** (warm, faded film texture), and **Newspaper** (warm paper and ordered black-ink halftone). Click a tile to apply it, click **Original** to return to the unfiltered recipe.

Filter looks, Clarity, Grain, Auto Contrast, Auto Colour, Auto Brightness and Auto Enhance all use the same non-destructive recipe for editing and export. Auto Contrast protects against extreme percentile stretches; Auto Colour uses near-neutral areas rather than neutralising intentional sunsets or colourful subjects. Auto Enhance uses the CPU reference path while active; other GPU-supported edits retain GPU acceleration.

**Imported** holds your Lightroom presets. Press **Import…** and choose one or more `.xmp` files (or `.lrtemplate`, from older versions of Lightroom). They work like My Presets: click one to use it, right-click to rename, update or delete it, or use **Apply Preset** in the photo menu for many photos. The `.xmp` file Lightroom saved beside a photo works too, so you can bring in a look you never saved as a preset. PIC takes over the sliders, tone curves, colour mixer, colour grading, black and white, grain and vignette. It leaves out masks, the brightness part of colour grading, the parametric curve, camera profiles and a fixed white balance, and tells you so after the import. PIC develops photos differently from Lightroom, so brightness and colours can differ: adjust the photo, then choose **Update From This Photo**.

![The Filters tab with a saved preset under My Presets, and the Import button for Lightroom presets](../../screenshots/v1.09/presets.jpg)

![PIC V1 — edit mode - filters](../../screenshots/screenshots-V1/edit%20mode%20-%20filters.jpg)

### ✂️ Crop — trim and straighten

Full details in the next guide: [Crop Mode →](crop-mode.md)

### 🖼 Overlays — logos, badges & banners

Drop a PNG or JPG on top of your photo without touching the original file. Click **Import Overlay Image…**, pick a logo or banner, then **drag** it into place on the canvas and use the corner handle to resize (aspect ratio stays locked).

The panel lists every overlay on the photo. Select one to adjust:

- **Opacity** — fade the graphic in or out
- **Position** — jump the overlay to a corner or centre of the photo; the handle stays on the opposite corner while resizing
- **Fit to Width / Fit to Screen** — stretch across the photo, or shrink until fully visible
- **Reset Placement** — back to centre at full opacity
- **Remove Overlay** — delete it from this photo

Overlays composite last — after crop, rotation and tone — so they sit cleanly on top of every edit. Export and Print include them; the live editor preview draws them interactively on the canvas.

Edits are still non-destructive: import, move, and opacity all live in the edit recipe.

![PIC V1 — edit mode - add overlay](../../screenshots/screenshots-V1/edit%20mode%20-%20add%20overlay.jpg)

### 🔤 Text — captions, titles & callouts

Click **Add Text** to drop an editable text layer on the photo, then type your words straight into the editor or **drag** the text around on the canvas; the corner handle resizes it (the font scales with it). The panel lists every text layer. Select one to adjust:

- **Text** — edit the content; every line stays exactly as you typed it
- **Font, size & colour** — pick any installed font and a colour; size is a percentage of the photo height so it exports sharp at any resolution
- **Bold / Italic, Left / Centre / Right** — style the text; alignment lines up multiline entries inside their box
- **Opacity** — fade the text in or out
- **Position** — jump the text to a corner or centre of the photo
- **Reset Placement** — back to centre at full opacity (keeps your wording and styling)
- **Remove Text** — delete it from this photo

Since v1.0.7, the **Metadata** menu beside **+ Add text** inserts a photo detail: capture date, time or timestamp, camera, lens, focal length, aperture, shutter speed or ISO. Paste the text onto another photo and it shows that photo's details. Select several text layers in the list (Ctrl-click or Shift-click) to change their font, size, colour or style together, or press **Delete** to remove them.

Since v1.0.5, **+ Add text** sits beside the Text heading, position uses an **Offset X / Y** row and five placement buttons (left, top, centre, bottom, right), and the **Text Layers** list gives every layer its own trash button. Overlays work the same way.

![PIC v1.0.5 — editor Text panel with Text Layers](../../screenshots/v1.05/editor-text-layers.jpg)

Text layers live in the same edit recipe as overlays: they composite above everything else, survive copy/paste of edits, export at full quality, and **Undo / Redo** treats a burst of typing as one step.

![PIC V1 — edit mode - add text](../../screenshots/screenshots-V1/edit%20mode%20-%20add%20text.jpg)

### ✏️ Draw — pen, shapes and arrows

Draw freehand with the pen or highlighter, or add lines, arrows, rectangles, ellipses, triangles and hexagons on top of the photo; pick a colour, thickness and opacity, and erase. The colour in use shows a ring on its swatch. Since v1.0.7, **Outline | Filled** switches a rectangle, ellipse, triangle or hexagon between an outline and a solid shape, and **Corners** rounds straight-sided shapes. The InfoBar's **Draw** button opens the editor straight on this tab, with the pen ready.

![PIC v1.0.5 — editor Draw panel with Drawings](../../screenshots/v1.05/editor-draw-layers.jpg)

The **Drawings** list shows one row per drawing with its colour and shape; select a row to select that drawing, or use its trash button to remove it (one undo step). The Delete key removes a multi-selection. With the Select tool, drag a shape's bottom-right corner to resize it; hold **Shift** or **Ctrl** while dragging to keep its proportions. Drawings are part of the same non-destructive recipe as text and overlays.

**Copy and paste layers:** in the Text and Draw tabs, **Ctrl+C** copies the selected layers, **Ctrl+X** cuts them and **Ctrl+V** pastes them on top, a little down and to the right, already selected and as one undo step. Copies stay on the clipboard while PIC runs, so you can paste them onto another photo. In a text field these keys edit the text as usual.

**Select any layer from any tab:** clicking text, an overlay or a drawing on the photo opens its tab with it selected.

---

## Undo, Redo, Reset — Experiment Freely

- **Undo / Redo** (**Ctrl+Z** / **Ctrl+Y**) — step backwards and forwards through your changes.
- **Reset** — one click wipes *all* edits and returns the photo to its original look.
- **Zoom slider / 1:1 control** — inspect your edits up close while you work.

Because nothing touches the original file, you can experiment as wildly as you like. The worst case is clicking Reset.

## Copy Edits Between Photos

Fixed ten sunset photos from the same shoot? Edit one, **copy its edits**, select the others and **paste**. Consistent looks across a whole batch in seconds. Use **Copy Edits** and **Paste Edits** in the right-click menu, or **Ctrl+C** and **Ctrl+V** in the gallery and the viewer. In the editor those keys copy and paste text and drawings.

Right-click also offers **Paste Text & Overlays Only** — when the clipboard holds at least one overlay or text layer, this swaps only those layers onto the selected photos and leaves exposure, crop, and the rest of each photo's recipe alone. Pasting twice is safe: the destination layers are *replaced*, never duplicated.

## Export — Save Your Edited Photo

Editing happens inside PIC's library, so to get the edited version out as a real image file, click **Export**. PIC renders a fresh, full-quality copy with all your edits applied — your original stays untouched as always.

![PIC V1 — export photo](../../screenshots/screenshots-V1/export%20photo.jpg)

![PIC V1 — print](../../screenshots/screenshots-V1/print.jpg)

## Done!

When you're happy, click **Done** or press **Shift+E**. You return to where you opened the editor (the viewer, or the grid exactly where you left off), and edited photos wear a small **pencil badge** so you can spot them. The saved recipe is used for edited previews and exported results.

To edit several photos in a row, click the next one in the **photostrip** under the editor. PIC saves the open photo's edits first (a photo you only looked at is left as it was) and keeps the same tab open. **Close** then drops only the changes to the photo that is open now. The **Photostrip** button in the bottom bar, or **Shift+T**, hides and shows the strip. It is not shown for a photo outside the library or one opened from a collage.

---

**Previous guide:** [← Library](library.md) · **Next guide:** [Crop Mode →](crop-mode.md)

## V1 editing workflow

PIC keeps ordinary adjustments and creative edits as recipes in the library. Use the on-screen **Undo**, **Redo** and **Reset** controls to compare results, and **Export** to generate a separate image. V1 includes additional tonal/colour controls and effects, including clarity, grain, old-photo and newspaper-style looks. Exact available controls depend on the tool selected.

For a creator-facing walkthrough, see the [V1 demonstration outline](../creator-kit.md).
