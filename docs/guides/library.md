# PIC Guide 3 — Library, ratings, albums and search

> **PIC V1 guide.** Screenshots show the supplied V1 interface.

*Part of the [PIC user guides](../../README.md).*

## Library destinations

The sidebar provides **All Photos**, **Favourites**, **Recently Added** and **History**. The Library heading opens the overview; choose a destination to browse that collection. Folder and Network Shares sections navigate the physical locations you imported.

![PIC V1 — library index](../../screenshots/screenshots-V1/library%20index.jpg)

## Grid and Photo Wall

The regular grid uses consistent thumbnail slots. **Photo Wall** arranges photos in rows at their natural proportions, while **Masonry** offers a varied-height tiled layout. Switch using the gallery layout controls. Both use the same collection and selection.

![PIC V1 — grid metadata view](../../screenshots/screenshots-V1/grid%20metadata%20view.jpg)

Resize previews with the zoom slider or **Ctrl + wheel**. **Settings → Interface** controls filenames below thumbnails, portrait presentation and **Thumbnail quality**: Standard (320 px), High (640 px) or Extra (1024 px, for a Grid of two or three columns). Larger previews are made as photos are shown; **Settings → Maintenance → Make all thumbnails** makes them for the whole library at once, and **Damaged photos** there lists the files that are empty or cannot be read.

![PIC V1 — settings - interface](../../screenshots/screenshots-V1/settings%20-%20interface.jpg)

Portrait collections can also be browsed in the regular grid. Choose portrait-thumbnail presentation in Interface settings to suit your collection.

![PIC V1 — sort by date taken](../../screenshots/screenshots-V1/sort%20by%20date%20taken.jpg)

## Group, sort and filter

Group library photos by **Day**, **Month** or **Year**, or use an ungrouped view. Each group starts on its own row under its own heading. Folder browsing uses folder headings. Sort by date taken, name, file size, dimensions, date added or **Rating**, with ascending and descending choices.

The rating filter is independent of sorting: choose **Clear**, **All Stars**, **Unrated**, or an individual star level.

![PIC V1 — filter by ratings](../../screenshots/screenshots-V1/filter%20by%20ratings.jpg)

![PIC V1 — sort by](../../screenshots/screenshots-V1/sort%20by.jpg)

## Favourites and ratings

Heart a photo from the bottom bar or context menu to include it in Favourites. Ctrl+click several photos to apply actions to a selection.

![PIC V1 — ratings](../../screenshots/screenshots-V1/ratings.jpg)

Assign **1–5 stars** with the star control or the number keys; **0** clears a rating. In the gallery, shortcuts rate the selection; in the viewer, they rate the current photo. Ratings appear on thumbnails and are stored in the database rather than the original file. These shortcuts do not run while you are typing in a text field.

## Albums

Use **+** beside Albums to create a collection. Select photos and choose **Add to album** from the context menu. A photo can belong to several albums without duplication. Removing a photo from an album does not delete its original.

Album context actions include renaming, cover customisation and **Export Album…**, which opens the Export dialog with every photo in the album. **Delete Albums…** on the Albums page deletes several albums at once: search, tick or **Select All Shown**, and confirm once; photos stay in their folders. An album is a virtual collection; it does not create a matching folder on your disk.

![PIC V1 — albums index](../../screenshots/screenshots-V1/albums%20index.jpg)

![PIC V1 — add new album](../../screenshots/screenshots-V1/add%20new%20album.jpg)

## Smart Albums (v1.0.5)

A **Smart Album** chooses its photos by rules instead of by hand. Use **+** beside Albums, pick **Smart Album**, name it and add conditions: camera, lens, capture date, aperture, ISO, rating, favourite, tags, edited and more. A photo must match every condition; choosing several values for one condition matches any of them. The dialog shows how many photos match as you go.

![PIC v1.0.5 — New Smart Album rules](../../screenshots/v1.05/smart-album-rules.jpg)

- **Save as Smart Album…** in the metadata filter row turns the filters you are browsing with into a Smart Album.
- **Edit Rules…** in the album's menu changes its rules later; its name, cover and layout stay.
- Smart Albums stay up to date as photos are rated, tagged, edited, imported or deleted. They are read-only: photos cannot be added to or removed from them by hand.
- The Albums page's **Type** control shows all albums, only manual albums or only Smart Albums.

### Time blocks (v1.0.7)

![PIC v1.0.7 — Time blocks in a new Smart Album](../../screenshots/v1.07/smart-album-time-blocks.jpg)

For an event with thousands of photos, add a **Time blocks** condition to a new Smart Album. Choose **every hour** or **every 30 minutes**, then pick blocks from **Choose…** (the times your photos were taken, with counts) or tick **All times**. PIC makes one Smart Album per chosen block and day. **Album Names** sets the names: the time (`09:00–09:30`), date and time (`131226 - 09:00–09:30`), name and time, or name, date and time. Add a Capture date or Source folder condition to keep to one event. Photos imported later join the block they were taken in.

## A photo's albums and tags (v1.0.5)

![PIC v1.0.5 — In Albums in the photo menu](../../screenshots/v1.05/context-menu-in-albums.jpg)

- The photo menu keeps its album items together: **Add to Album**, **Set as Album Cover** and **Remove from Album** (inside an album), and **In Albums**.
- **In Albums** in the photo menu lists the albums and Smart Albums the photo is in; choose one to open it.
- **Add to Album** is the same list everywhere (InfoBar, photo menu, Properties) and offers manual albums only. **New Album…** at its end creates one with the photo in it.
- **Add Tag…** in the photo menu adds one tag to every selected photo.
- In **Properties → Tags & albums**, the photo's tags and albums are listed under each other. Click an album to open it. The small × removes a tag, or takes the photo out of a manual album. **Add tag** and **Add to album** sit below.

## Search and return to a folder

Search matches photo and folder names and, since v1.0.5, capture dates ("May 2023", "14 May 2023", "14/05/2023"), album names and tags. Matching albums appear in the suggestions and open the album. Choose a folder suggestion with the keyboard and press Enter to navigate there; Esc clears search. **Open in Folder** on a photo returns to its folder section. Closing the viewer restores the photo selection and browsing position.

History shows recently edited photos and recorded operations, including saved edits and collage work. It is distinct from Recently Added, which reflects catalogue additions. Since v1.0.7, the switch at the top shows **All**, **Collages** or **Photos**, each with its count. A collage you have not exported is there too, under the day you last changed it; double-click it to change it. Clearing History keeps every collage in **Collages**.

![PIC v1.0.7 — History's All, Collages and Photos switch](../../screenshots/v1.07/history-switch.jpg)

History keeps its own sort: **Date edited**, newest first, groups it by edit date; any other sort and Group by work as in the Library.

![PIC V1 — search](../../screenshots/screenshots-V1/search.jpg)

![PIC V1 — history](../../screenshots/screenshots-V1/history.jpg)

## Create from your selection

Select multiple photos and open the collage workspace. Choose Grid, Mosaic or Smart AI, adjust the layout and appearance, then create an exported JPEG. Save a project when you want to resume work later; saved collage work also appears in History. Since v1.0.7, the border has **Thickness** (from a hairline), **Gap** and **Opacity** sliders, and the export dialog offers **Open** and **Open With…**.

![PIC v1.0.7 — collage border with Thickness, Gap and Opacity](../../screenshots/v1.07/collage-border-gap.jpg)

![PIC V1 — collage create](../../screenshots/screenshots-V1/collage%20create.jpg)

## Separate libraries and backups

Open **Settings → Database** to manage catalogue databases:

- Create a library or open an existing `.db` file.
- Choose from known libraries and change the library name and description.
- Back up the database or restore a database backup.
- Export the metadata of a library's photos to a CSV file: choose **Export metadata…** in the library's menu. The file has one row per photo, without the trash: file, date, camera and exposure details, rating, favourite, tags, note and albums. A photo without an EXIF date shows its file date, and unknown values are blank.

Separate libraries can represent different projects or archives. Photo files and the shared thumbnail cache are not copied by database management. A database backup protects organisation and edit recipes, not the original photographs; keep separate photo backups. Imported text/overlay assets also need to remain available for their edits.

![PIC V1 — settings - multiple libraries](../../screenshots/screenshots-V1/settings%20-%20multiple%20libraries.jpg)

**Since v1.0.5**, the InfoBar's **Libraries** button lists every library, with the open one checked; click one to switch to it. **Manage Libraries…** opens the Database page.

![PIC v1.0.5 — quick library switching](../../screenshots/v1.05/quick-switch-libraries.jpg)

## Thumbnail colour

For standalone JPEGs, thumbnails and the viewer use the embedded ICC profile when it is valid, converting source RGB to sRGB before resizing. ProPhoto RGB and Adobe RGB files therefore receive actual profile conversion rather than a saturation adjustment. JPEGs without a profile retain their previous treatment, and bad profiles fall back to usable decoded pixels.

Existing JPEG thumbnails from before this fix are regenerated through normal lazy/background caching. The library does not synchronously recolour every photo on startup.

**Previous:** [← Folders](folders.md) · **Next:** [Edit Mode →](edit-mode.md)

## V1 albums and bookshelf display

The Albums page offers Grid, Bookshelf and Cover Flow layouts. Choose one from the **Layout** control above the albums or the page's context menu. Cover Flow centers the selected album and shows neighboring covers with reflections. Use Left/Right or Home/End to browse, the wheel or touchpad to move one album at a time, and Enter or **Open Album** to open the selected album. Click a neighboring cover to bring it to the center; click the centered cover to open it. GTK's reduced-motion setting turns off the sweep animation.

Cover and bookshelf artwork is configured separately from the app's appearance theme. Bookshelf themes can add short reflections and cover shadows where the shelf art leaves room. Switching layouts keeps the chosen cover frame and bookshelf background. Photo membership remains virtual and original folders are untouched.

The screensaver also has a **Cover Flow** style. It displays individual photos from the source chosen in screensaver settings, including an album, folder, favourites or selected photos. The existing shuffle, portrait exclusion, captions, clock and timing settings continue to apply. It advances automatically and wraps to the start; reduced motion keeps each focused photo still between advances.

**Three gallery layouts:** Grid, Photo Wall and Masonry. Rating controls and rating filtering work in the catalogue and folder browsing views; filter by an individual star level, all rated pictures or unrated pictures.

![PIC V1 — albums bookshelf theme](../../screenshots/screenshots-V1/albums%20bookshelf%20theme.jpg)
