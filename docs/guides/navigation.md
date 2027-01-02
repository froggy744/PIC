# PIC Guide 1 — Navigation

> **PIC V1 guide.** Screenshots show the supplied V1 interface.

*Part of the [PIC user guides](../../README.md).*

## The window

![PIC V1 — grid metadata view](../../screenshots/screenshots-V1/grid%20metadata%20view.jpg)

- **Sidebar:** Library destinations, Albums, Folders and Network Shares.
- **Top bar:** search, sorting, grouping, rating filtering and application controls.
- **Photo area:** the current collection as a grid, folder sections or Photo Wall.
- **Bottom bar:** selected-photo information, actions, the layout toggle and shared zoom slider.

The Library section includes **All Photos, Favourites, Recently Added and History**. Its heading opens the library overview. Albums are virtual collections; folders and shares reflect the locations you imported.

## Select and open

Click a thumbnail to select it. The bottom bar shows available metadata such as filename, date, camera, dimensions and size. Double-click, or press Enter or Space, to open the selected photo. Right-click a photo for actions such as Edit, Favourite, Add to album, Open in Folder, Export and Print; available actions depend on context.

Use arrow keys to move through thumbnails and **Ctrl + click** for multiple selection. **Ctrl+A** selects the current scope; in Folder view that is the active folder. **Ctrl+D** clears the selection. The bottom bar's actions have keys too: **Shift+E** edits, **Shift+X** exports, **Shift+P** prints and **Shift+F** adds to or removes from Favourites, in the gallery, the viewer and Compare. **Ctrl+C** copies a photo's edits and **Ctrl+V** pastes them onto the selected photos, or onto the photo on screen in the viewer and Compare.

## Grid, Photo Wall and zoom

The gallery layout controls switch between **Grid**, **Photo Wall** and **Masonry**, which fits photos into rows using their natural proportions. Use the zoom slider or **Ctrl + wheel** to resize thumbnails.

![PIC V1 — sort by](../../screenshots/screenshots-V1/sort%20by.jpg)

The shared slider adapts to the viewer and editor when they are active. It is disabled in contexts such as collage editing where that zoom control does not apply.

## The photo viewer

- **Left / Right or mouse wheel:** previous or next photo in the collection you opened.
- **Space or the 1:1 control:** toggle fit and native-size inspection.
- **Zoom slider, Shift and + / − or Ctrl + wheel:** zoom in or out.
- **Click and drag:** pan when the photo is zoomed in.
- **Esc or double-click:** close the viewer and return to the selection.
- **Photostrip:** the row of thumbnails above the bottom bar shows the photos you are browsing. Click one to open it; the wheel over the strip, or its scrollbar, scrolls it without changing the photo. Changing the sort or a filter while a photo is open updates the strip and the arrow keys too; if the open photo no longer matches, the nearest one that does opens. **Ctrl+click** picks more photos and **Shift+click** a range: the bottom bar then shows how many, and its stars, heart, album, export, print and Compare act on all of them until you open another photo. Drag the strip's top edge to make it higher or lower. Its corners follow **Settings > Interface > Corner style**. **Shift+T**, the right-click menu or **Settings > Effects** hides it or brings it back. It is hidden in full screen and Immersive Mode.
- **Show or hide the photostrip:** the **Photostrip** button in the bottom bar or **Shift+T**, in the viewer, Compare and the editor alike. Move or hide the button under **⋮ > Customise…**.
- **Filters:** with the filter panel open and pinned, it also shows above the photo, and the viewer browses what matches. Not pinned, a photo opens with the whole space; the **Filters** button in the header opens the panel for that visit.
- **F11:** toggle full-screen window mode.

A cached preview can appear first, followed by a higher-quality decode. Native image data is loaded when close inspection needs it. The window can show a viewer without being in full-screen mode.

![PIC V1 — 3 dots menu only](../../screenshots/screenshots-V1/3%20dots%20menu%20only.jpg)

The number keys **1–5 assign ratings**, and **0 clears a rating**. Use Space or the 1:1 control for magnification. They work in the gallery, the viewer, Compare and the editor. Shortcuts avoid text fields so typing does not rate or open photos.

**Shift+S** opens Settings. **Settings > Keyboard shortcuts** lists every key. PIC's own shortcuts are Shift with one key: a plain letter starts a search, and so does a capital letter that has no shortcut.

## Compare two photos

Press **Shift+C** or click **Compare** in the bottom bar, in the gallery or in the photo viewer. Press **Shift+C** or click **Compare** again to close it. (Plain **C** is left for typing a search.)

- **Two or more photos selected:** Compare browses only the selected photos.
- **One photo selected:** Compare starts on it and browses every photo in the current view (folder, album or All Photos, with its filter and order).
- **In the photo viewer:** Compare starts on the photo shown and browses the viewer's photos.

Compare opens on two photos side by side, with nothing pinned.

- **Mouse wheel or touchpad scroll over either photo, or Left / Right, while nothing is pinned:** both photos move together to the next pair (photos 1 and 2, then 3 and 4, and so on).
- **Pin (beside each file name):** keep that photo. Scrolling over the other photo, or Left / Right, then changes only the other side. Pin the other side to keep that photo instead; click the lit pin again to unpin and move in pairs again, carrying on from the photo you were browsing. **Ctrl + wheel** still zooms.
- **Shift+W or Swap (while a photo is pinned):** the two photos swap places; the pinned photo moves to the browsing side.
- **Stars and heart beside each file name:** rate that photo or make it a favourite. Clicking the same star again clears the rating. In a narrow window use the ones in the bottom bar.
- **Photostrip:** the photos Compare browses, along the bottom. The active photo has an outline in the accent colour, the other a white one. Click a photo to show it on the unpinned side, or on the active side while nothing is pinned. **Shift+T** hides it, as in the viewer.
- **Click a photo, or Shift+A:** make that side active. The bottom bar, Properties, ratings and favourites act on the active photo only.
- **Space, the 1:1 control, the zoom slider or Ctrl + wheel:** zoom the active side. With **Sync** on (the default, **Shift+L** toggles it) both photos zoom and pan together, to the same place in each photo.
- **Esc, Shift+C, Backspace or double-click:** close Compare and go back where it started, on the current photo (the side you last scrolled or clicked): to the photo viewer if Compare opened there, else to the gallery. With several photos selected, the gallery keeps that selection.
- **Reopening on the same photo** (for example Esc, then Shift+C): Compare shows the same two photos on the same sides again.
- **Back from the viewer:** when Compare opened in the viewer and Esc took you back there (for example to look at 1:1), the next **Esc** in the viewer returns to Compare on the same pair. Esc in that Compare then goes to the grid.

Compare is not restored when PIC restarts. Removing a photo (for example moving it to the Trash) drops it from Compare; Compare closes when fewer than two photos are left.

## Search and history

Search photo and folder names from the top bar. Use the suggestion list to choose a folder and **Enter** to open it; PIC clears the search and navigates to that folder. **Esc** clears search text. History collects recently edited photos and recorded editing operations.

Sorting includes date taken, name, file size, dimensions, date added and rating. Grouping by Day, Month or Year is available in library views and History; Folder view supplies its own folder sections.

## More space for photos

Use the sidebar toggle to hide or reveal the sidebar. Hover behavior and other interface preferences are available in Settings.

In the sidebar, **Up / Down** move between rows and **Left / Right** close and open folders. **Menu** or **Shift+F10** opens the menu of the focused row, and **F2** renames the focused album. **Tab** goes to the photos and back.

**Shift+I** turns Immersive Mode on and off.

The mouse's **Back** button closes what is open on top (viewer, search, Immersive Mode). In an open album with nothing else to close, it returns to the Albums page.

To add photos to an album, select them and drag any of the selected photos onto the album in the sidebar. Drop them on the **Albums** heading to make a new album with them. Smart Albums choose their own photos, so they do not take drops. Dragging from a photo that is not selected still draws the selection box.

![PIC V1 — sidebar hidden](../../screenshots/screenshots-V1/sidebar%20hidden.jpg)

## Open photos from outside the library

Drag photos or a folder from the file manager onto the PIC window, or choose **Open With PIC**, to open them in the viewer. Photos already in the library open as themselves; others open as photos outside the library, without being added to it. One photo opens among the other photos in its folder, several open as that set, and a folder opens its photos.

![PIC v1.0.5 — dragging a photo from Files onto the grid](../../screenshots/v1.05/drag-drop-quick-edit.jpg)

Use **Edit** for a quick fix such as cropping a screenshot: **Save Copy** writes the edited photo as `<name>_edit` next to the original (PNG and WebP keep their format, others are saved as JPEG) and never overwrites anything. Copy, Print and Export also work for these photos. Drops are refused while the editor or a collage is open, and images dragged from a web browser without a local file are ignored.

## New in v1.0.5

![PIC v1.0.5 — Focus mode](../../screenshots/v1.05/focus-mode.jpg)

- **Honeycomb** joins Grid, Photo Wall and Masonry as a gallery layout.
- **Focus mode**: the toggle left of the calendar button in All Photos dims every photo except the one under the pointer or the selected one. Arrow keys and clicks move the lit photo. The setting is saved per library.
- **Properties panel**: the InfoBar's Properties button opens a panel beside the gallery or the viewer. It shows the photo's preview, name, date, stars and favourite, its camera, and collapsible **Details**, **Location**, **Tags & albums** and **Notes** sections.
- **InfoBar**: **Draw** opens the editor straight on its Draw tab, and **Libraries** switches library in one click. In the ⋮ menu, **Show in InfoBar** chooses which buttons appear and, with Move up and Move down, their order.
- **Viewer Up / Down** moves to the next or previous sidebar destination with photos (Library views, albums, folder rows), in sidebar order. Alt, Ctrl and other modifiers with the arrow keys no longer change the photo.
- **Search** also matches capture dates ("May 2023", "14/05/2023") and album names. Searching over the viewer suggests photos from the open photo's folder. Closing the viewer, or Esc after clicking a result, clears the search.
- **Masonry**: Left / Right move to the tile beside on screen.

![PIC v1.0.5 — InfoBar with Edit, Draw and Libraries](../../screenshots/v1.05/infobar-edit-draw-libraries.jpg)

**Take Screenshot…** (since v1.0.7) in the InfoBar captures the desktop now or after 3, 5 or 10 seconds. PIC hides itself first; tick **Include PIC** to have PIC in the picture too. PIC saves it in `Pictures/Screenshots`, adds it to the library and opens it in Draw.

**Take Webcam Photo…** below it opens a window with the live picture of your webcam. Press **Take Photo** or the space bar; the timer gives you 3 or 10 seconds. PIC saves the photos in `Pictures/Webcam` and adds them to the library. **Mirror** only changes what you see in the window, never the photo. With more than one webcam, choose one beside the timer. The webcam is on only while this window is open. In the Flatpak, your desktop asks once whether PIC may use it.

**Next:** [Folders →](folders.md)

## V1 gallery choices

PIC V1 offers **Grid**, **Photo Wall** and **Masonry** layouts. Grid uses consistent slots; Photo Wall keeps image proportions in fitted rows; Masonry fills columns with images at varied heights. Photo selection and the displayed controls may differ with active modes and themes.

The bottom InfoBar keeps the selection count beside **Clear** and shows selected-image thumbnails when applicable. The count and Clear control remain visible as selection grows. Right-click metadata in the InfoBar for available properties-display options.
