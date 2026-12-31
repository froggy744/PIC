# Editor: recipes, tools, rendering, export

Non-destructive editing. `edit::render::render_decoded` is the one CPU rendering path; the live preview in `live_gpu.rs` is a second implementation of the same maths.

See also: RAW develop and RAW Auto in [thumbnails and RAW](thumbnails-raw.md); `docs/experimental-live-gpu.md`.

## Tasks

| I want to change... | Read first | Then edit / rules / tests |
|---|---|---|
| Editor UI | `src/edit/editor.rs` (`EditEditor`, `build`) | panels in `edit/controls.rs`, `draw_ui.rs`, `text_ui.rs` (shared pieces in `panel_ui.rs`), `overlays_ui.rs`, `crop.rs` (all `include!`d into `editor.rs`) |
| Something that changes the open edit, or shows it | `src/edit/edit_change.rs` (`EditChanges::edit` / `report`, `follow`) | never refresh controls, Undo buttons or the preview from a handler; a new kind of change is one line in `follow_up` |
| Editor zoom, 1:1, Fit | `src/edit/zoom.rs` (`CanvasZoom`) | the zoom slider and 1:1 button hear every change through `on_zoom` / `on_one_to_one` |
| What Escape does in the editor | `src/edit/editor.rs` (`cancels` in `escape_action`: picker, stroke, layer drag, crop, then close) | each part cancels itself and answers whether it had something to cancel; `window/key_dispatch.rs` sends Escape here first |
| Editor slider or typing → Undo steps | `src/edit/continuous_edit.rs` (`bind_scale` for a `gtk::Scale`, `ContinuousEdit::type_change` + `settle` for typing) | `EditSession::begin_action`/`mutate_active`/`end_action` in `edit/model.rs`; panels never keep their own `dragging` cell; tests: `edit::continuous_edit` unit tests, display `a_scale_drag_cancelled_by_gtk_is_one_undo_step` |
| A new edit effect / recipe field | `src/edit/model.rs` (`EditRecipe`), `src/edit/render.rs` | every field: a part in `edit/recipe_parts.rs` (does not compile without). A Tools slider: one line in `edit/adjustments.rs` + the recipe field, then both kernels; one that reads neighbours is a stage in `edit/detail.rs`. A filter: one entry in `edit/filters.rs` (`filters!`). Otherwise add to model + `render::render_decoded`; GPU path in `edit/live_gpu.rs` |
| Export | `src/edit/export_batch.rs`, `src/edit/export_metadata.rs` | + dialogs in `window/build.rs` (`show_photo_export_dialog`) |

## How the files fit together

`src/edit/mod.rs` declares the modules. `src/edit/editor.rs` `include!`s the UI files (`preview`, `zoom`, `crop`, `controls`, `curve_ui`, `light_ui`, `colour_ui`, `histogram_ui`, `canvas_pick`, `mixer_ui`, `grading_ui`, `white_balance_ui`, `undo`, `export`, `panel_ui`, `layer_hit`, `overlays_ui`, `draw_ui`, `text_ui`, `presets_ui`) into one flat `editor` module.

**A new effect touches both paths:** CPU in `render.rs` / `tone.rs`, GPU in `live_gpu.rs`. Test their parity; changing one never updates the other.

Export: `export_batch.rs` (batch) or `show_photo_export_dialog` in `window/build.rs` -> `render::render_for_export` + `export_metadata.rs`. It runs on plain threads, so it takes plain Rust values and no GTK objects.

## Files

| File | What it owns |
|---|---|
| `src/window/edit_photostrip.rs` | The editor's **photostrip** (`EditPhotostrip`): the photos Edit was opened from, beside the page the editors come and go on. A click runs the save and the move wired in `window/build.rs` (`edit_moving`, `edit_visit`): `EditEditor::save_changes_handle` (writes only a changed edit; false keeps the photo open), then a new editor with `restore_view` (tab, panel width). Display tests `the_edit_strip_saves_and_keeps_the_tab_from_*` (`immersive_tests.rs`). **With:** `window/build.rs`, `edit/editor.rs`, `photostrip` |
| `src/edit/model.rs` | `EditRecipe` - the recipe data model (crop, straighten, overlays, text, drawings, filters). The non-destructive unit of truth, stored in `photos.edit_recipe`. |
| `src/edit/original_pane.rs` | **Original pane**: Edit's side by side. Draws the original where the canvas's photo lies, so zoom, 1:1 and pan cannot differ; rendered off the GTK thread at screen size, full size only when zoomed past it, again only when the geometry changes. Wired in `editor.rs` (`sync_beside`); test `side_by_side_keeps_both_pictures_in_the_same_place`. |
| `src/edit/original_view.rs` | **Original view** (pure): `original_of` (geometry only, Scene2), `OriginalView` (Edit's hold/click button; a changed edit ends it; asked for while loading, it waits for the first picture), `viewer_recipes` / `always_develops` (Compare's view-only recipe texts, with a marker `EditRecipe` never reads or writes). Wired in `editor.rs` (`connect_original_button`, `sync_original`) and `window/compare_widgets.rs` (`version_of`). |
| `src/edit/render.rs` | **The rendering chokepoint.** `render_decoded` (`apply_recipe` in tests) / `apply_geometry` / `render_thumbnail` / `render_for_viewer` / `render_for_export` - every CPU surface (thumb, lightbox, export, print, collage) renders through here. Add rendering here. |
| `src/edit/editor.rs` | `EditEditor` - the editor window UI: canvas, pan/zoom, tool wiring, live preview. |
| `src/edit/live_gpu.rs` | GPU live-preview renderer: `EditRendererMode` (env `PIC_EDIT_RENDERER` = auto/gpu/cpu), auto GPU decision with retry, shaders on a `gtk::GLArea` (`LiveGpuCanvas`), CPU `Picture` kept behind the GLArea as fallback. `draws` decides whether the GPU draws the finished frame: with Auto corrections on it needs the CPU's findings (`keep_auto`). Largest editor file. Doc: `docs/experimental-live-gpu.md`. |
| `src/edit/overlays_ui.rs` | Overlay layer UI: drag/resize/move, layer selection. |
| `src/edit/export_batch.rs` | Batch export: `ExportFormat`, unique naming, per-file export on `std::thread`. |
| `src/edit/overlays.rs` | Overlay loading and compositing: `overlay_file` draws the original while readable, else the copy; decode/scale caches keyed by file identity, so an edited original is decoded anew. `PreparedOverlay` validation. |
| `src/edit/overlay_store.rs` | **Overlay store**: `import` (copy a chosen image), `CopyPass::refresh` (copies follow originals; link-only and legacy-cache recipes gain a managed copy), `copy_library_overlays` (startup and library switch, no History event), `remove_unused_copies` (Settings > Clean Overlays; checks every known library, removes nothing if one is unreadable). Trace `PIC_OVERLAY_TRACE=1`. |
| `src/edit/filters.rs` | The `filters!` table: every built-in filter once (stored key, label, picker section, settings); `FilterPreset` and `params` follow it. CPU filter code; the shader is in `live_gpu.rs`. |
| `src/edit/look.rs` | **Look** (pure): the one tile chosen in the Filters tab (Original, a filter, B&W or Sepia): the picker's `sections`, `put_on`, `is_on`. |
| `src/edit/recipe_parts.rs` | **Recipe parts** (pure): which `EditRecipe` fields belong together (`Part`), each in exactly one part. `take` / `clear` / `for_photo`; used by presets, Paste, Original view, Reset adjustments, the photo proxy and `gpu_base_recipe`. |
| `src/edit/style_tiles.rs` | **Style tiles**: `StyleTiles` draws the open photo in every look and preset through `ProxyFeed::styles`; a tile is drawn again only when what it would show changed. Display test `tiles_follow_the_edit_and_the_rotation_and_a_failed_one_is_tried_again`. |
| `src/edit/presets.rs` | **Presets**: `style_of` takes the style out of an edit, `apply` puts it on another photo's, `import_lightroom` saves preset files and reports what was left out. Used by the editor and the photo menu (`BulkRecipePlan::Preset`). Rows: `db/presets.rs`. |
| `src/edit/lightroom.rs` | Reads a Lightroom develop preset (`.xmp`, `.lrtemplate`) as a style: `read`. Text in, no GTK or database. |
| `src/edit/presets_ui.rs` | My Presets and Imported in the Filters tab (included in `editor.rs`): tiles, dialogs, tile menu. Pictures: `style_tiles.rs`. |
| `src/edit/panel_ui.rs` | Shared inspector panel components (section heading/divider, a Tools group's reset `SectionReset`, equal-width button group, colour palette, side-by-side slider columns, offset row and position buttons, bottom action row, destructive button) used by Draw, Text and Overlays; styled in `src/css/edit_mode.css` under `.pic-editor-panel`. |
| `src/edit/draw_ui.rs` | Drawing tools panel UI. |
| `src/edit/draw_pointer.rs` | **Draw pointer**: the mouse pointer for the selected Draw tool, made from the tool's own icon (`cursor(Pointer { icon, filled }, fallback)`, `hotspot`); closed shapes are solid while Filled is chosen; called by `cursor_for_tool` in `draw_ui.rs`. Drawn at the screen's scale through `gdk_cursor_new_from_callback`, looked up at run time (GTK 4.16+), else a plain texture. Test `every_tool_has_its_own_pointer_for_light_and_dark_photos`. |
| `src/edit/frame_colours.rs` | **Frame colours**: the lines drawn over the photo round a chosen overlay (`FrameColours::overlay`) and round a drawing or a drag box (`FrameColours::dashed`), read from `pic_overlay_frame`, `pic_dashed_frame` and `pic_frame_edge` in `src/css/base.css`. |
| `src/edit/text_ui.rs` | Text layer panel UI (position grid, fonts). |
| `src/edit/auto_develop.rs` | Auto-correct: region analysis, challenge scoring, auto plan. |
| `src/edit/controls.rs` | Tools and Filters controls (`Controls::sync`) and slider wiring. |
| `src/edit/export_benchmark.rs` | `PIC_EXPORT_BENCH_ALBUM` resize-method benchmark (debug builds). |
| `src/edit/preview.rs` | Preview base caching for the editor. |
| `src/edit/zoom.rs` | **Canvas zoom**: `Zoom` (Fit, a multiple of Fit, 1:1; pure, table tests) and `CanvasZoom`, the only owner of the editor's zoom: it lays the photo out and tells the 1:1 button and the zoom slider (`show`, `show_scale`, `show_native`, `step`, `photo_rect`). Display test `every_way_back_to_fit_tells_the_zoom_slider`. |
| `src/edit/export_metadata.rs` | EXIF rebuild (orientation-normalised) for exports. |
| `src/edit/text_render.rs` | Pango text measurement/render for text layers. |
| `src/edit/perspective.rs` | **Perspective** (pure): the Vertical and Horizontal sliders of the Crop tab (`Perspective`, stored as `persp=` only when on) and `Upright`, the photo after Straighten and Perspective, before the crop: its size and which point of the photo each point shows. `render::apply_geometry`, `render::change_upright` (drawings stay in place) and `GpuGeometry` all use it. Tests: `gtk_gl_area_geometry_crop_and_straighten_match_cpu` (GPU against CPU), `perspective_makes_leaning_walls_upright_in_one_undo_step` (display). |
| `src/edit/crop.rs` | **Crop workspace** (`CropWorkspace`: `start`, `apply`, `cancel`, `reset`, shape), its frame on the canvas and the aspect presets. Display tests `crop_again_starts_at_fit_and_escape_cancels_it`, `reset_crop_puts_the_whole_tab_back_in_one_undo_step`. |
| `src/edit/undo.rs` | History/undo button wiring. |
| `src/edit/edit_change.rs` | **Edit change**: what follows an edit. A caller reports the kind (`EditChange`) through `EditChanges`, which holds the session; `follow_up` (table test) decides which of controls, layers, history, canvas and preview follow. Panels register with `follow`; `close` on editor drop. |
| `src/edit/layer_hit.rs` | **Layer hit test** for Text, Overlays and Draw (`layer_at`, `drawing_at`), and `followed_index`, which keeps the same image selected when the list changes. Display test `a_dragged_text_moves_on_the_photo_and_escape_puts_it_back`. |
| `src/edit/continuous_edit.rs` | **Continuous edit**: a slider drag or typing burst is one Undo step (`ContinuousEdit`, pure, table tests) and `bind_scale`, its GTK adapter (press, physical release, cancel) used by every editor slider (Adjust, Text size/opacity, Overlay opacity, Draw width/opacity). |
| `src/edit/adjustments.rs` | **Adjustments**: the one list of Tools sliders (`ALL`: stored key, label, section, range, stage, GLSL uniform). Storage, neutral, the stages (`tone::before_mixer`, `display_stage`), the panel's sections and the GPU upload all follow it. A new slider: one entry, its `EditRecipe` field, and its maths in `render::apply_tone_scaled` and the `live_gpu` shader. |
| `src/edit/tone_curve.rs` | **Tone curves** (#307, pure): one shared and one each for red, green and blue (`ToneCurves`; a colour's curve runs before the shared one): points and their rules, monotone interpolation (`CurveNodes::eval`), stored form (`curve=`, `curver=`, `curveg=`, `curveb=` in the recipe) and the same formula as GLSL for `live_gpu`. Applied after Contrast, before B&W/Sepia. |
| `src/edit/photo_proxy.rs` | **Photo proxy** (#307): `ProxyFeed` renders a 512 px copy of the edited photo through `render::render_sized` on its own thread, only while a viewer is looking (GPU and CPU mode alike, layers left out). Feeds the histogram and Edit's navigator. While the photo opens, `stand_in` counts the picture shown in its place. `colour_at` gives the colour at a point as a `PickStage` sees it; `neutral_at` the Warmth and Tint that make it grey. |
| `src/navigator.rs` | **Navigator** (#307): the small preview with a draggable view box over a zoomed photo, shared by Edit (`editor.rs`) and the viewer (`lightbox/pane.rs::viewer_navigator`). Off in Crop and Compare. |
| `src/edit/detail.rs` | **Detail stages**: which neighbour-reading adjustments run between Clarity and Sharpen, and in what order (`stages`), for the CPU and the GPU; and Dehaze, Colour Noise Reduction and Texture as Rust and GLSL. GPU against CPU: `smooth_and_vignette_match_the_cpu`, `texture_matches_the_cpu`, `dehaze_matches_the_cpu`. |
| `src/edit/colour_grading.rs` | **Colour grading** (pure): `ColourGrading` is a shape (`Harmony`) of three tints for shadows, midtones and highlights, with strength and balance; `choose` always starts a shape afresh, `toggle` also clears it, `drag` holds it together, `kernel` gives the pixel formula as Rust and GLSL. Last in the tone kernel, after B&W. Stored as `grade=` only when on. GPU against CPU: `colour_grading_matches_the_cpu`. |
| `src/edit/colour_mixer.rs` | **Colour mixer** (pure): hue, saturation and luminance for eight colours, and a tint and luminance for blacks, greys and whites (`ColourMixer`), stored as `mixer=` and `neutrals=` in the recipe only when on, and the same formula as GLSL. GPU against CPU: `the_colour_mixer_matches_the_cpu`. |
| `src/edit/white_balance.rs`, `src/edit/white_balance_ui.rs` | **White balance Auto and Pick** in Colour > Adjust. Auto: `automatic` finds the greys (`Greys`: where casts gather, weighed by how likely such a light is) and refuses when there are none; to judge a change to its numbers, run `auto_white_balance_of_real_photos` (ignored, writes before/after pictures). Pick: `neutralise` finds Warmth and Tint by measuring the clicked spot through the real rendering (RAW and other photos apply them differently). Tests `a_picked_grey_is_neutral_afterwards` and, with `PIC_TEST_RAW`, `a_picked_grey_in_a_raw_is_neutral_afterwards`. |
| `src/edit/grading_ui.rs` | Grading screen of the Colour tab (`GradingControls`): shape buttons, the wheel (`GradeWheel` maps tints to the widget), drag as one Undo step, arrow keys, Strength and Balance. |
| `src/edit/mixer_ui.rs` | Colour mixer on the Colour tab's Adjust screen (`MixerControls`): colour buttons, picking a colour from the photo, three sliders with coloured tracks, and the resets. Pointer and click come from `CanvasPick` (`canvas_pick.rs`), which shows `colour_loupe.rs` (ring in the colour under the pointer, with its name), the colour from `ProxyFeed::colour_at`, its range from `MixerColour::of`. Display test `the_colour_mixer_changes_the_photo_on_screen`. |
| `src/edit/histogram_ui.rs` | The histogram strip of the Colour and Detail tabs (`histogram_strip`) and the clipping marks (`clipping_marks`, `add_clipping_corners`; `photo_proxy::Clipping`). Display test `the_histogram_says_which_colours_are_clipped`. |
| `src/edit/colour_ui.rs` | The Colour tab (`ColourPanel`): screens Adjust and Grading (setting `editor-colour-view`), and their change dots. |
| `src/edit/light_ui.rs` | **Tools tabs** (`ToolsTabs`: Light, Colour, Detail; `ToolsTab::changes` is the count, `clear` the reset, setting `editor-tools-tab`) and the Light tab (`LightPanel`: faders under the curve, in the same columns (`fader_lines`), Contrast, Fill Light, RAW Auto's amber marks), the rows and groups all tabs use (`tools_row`, `tools_group`, `slider_group`) and the Detail tab (`detail_panel`). Styles in `css/components/editor_tools_tabs.css`. Display tests `tab_follows_the_order_of_each_tools_tab`, `every_tools_tab_fits_a_narrow_panel`, `a_real_mouse_and_keys_move_a_fader_and_scrolling_does_not`. |
| `src/edit/curve_ui.rs` | The tone curve at the top of the Light tab (`curve_panel`): the curve over the histogram (one colour chosen: the other two faintly behind it), the RGB/R/G/B choice, its pointer and keyboard gestures. Display test `a_blue_curve_drag_is_one_undo_step`. |
| `src/edit/export.rs` | Export action hookup. |
| `src/edit/tone.rs` | **Tone**: rules and constants the CPU and GLSL tone kernels share; the GLSL constants are generated from these. |
| `src/edit/render/measure.rs` | `measure_auto`: what Auto Brightness and Auto Enhance find, from only the pixels they look at, exactly as `apply_tone_scaled` would. Edit's worker gives it to the GPU with the first frame. `can_measure`: not with Straighten or a filter with grain, glow, strokes or halftone (the CPU draws those first). |
| `src/edit/render/float_tone.rs` | Float storage for the shared tone pipeline (`apply_float_tone_scaled`). |
| `src/edit/rotation.rs` | **Rotation**: a quarter turn of the photo carries its recipe along (`rotate_recipe`). |
| `src/edit/quick_save.rs` | Save a copy beside the original, or copy the edited image to the clipboard, through the export path. |
| `src/edit/text_metadata.rs` | Text layers with photo fields: the template is kept beside the resolved caption. |
| `src/edit/canvas_pick.rs` | **Canvas pick**: the pointer over the photo while a panel picks a colour from it. |
| `src/edit/colour_loupe.rs` | **Colour loupe**: the ring around the pointer that shows the colour being picked. |
| `src/edit/raw_golden_tests.rs` | RAW golden gate: `raw_renders_match_the_recorded_baseline`. Never re-record it. |

## What a change here can break

| Change | At risk | Check first |
|---|---|---|
| Editor recipe / `edit/model.rs` + `edit/render.rs` | GPU live preview, export, printed photos, collage, persistence | `editor-quality.yml` (incl. `gtk_gl_area_*` parity tests under xvfb); compare preview and exported image |
