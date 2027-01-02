# Next release (draft)

Collect notes here; rename the file when the version is known.

## Videos

PIC now shows and plays your videos, next to your photos. Switch them on in **Settings > File formats > Show videos**; they are off at first. ([#240](https://github.com/froggy744/PIC/issues/240))

- MP4, MOV, MKV, AVI, WebM, MPEG, 3GP and AVCHD, each with its own switch.
- From local folders and from SMB and NFS shares without a password.
- A camera and the length in the badge of each video.
- Previous and next video, beside Play in the player. ([#337](https://github.com/froggy744/PIC/issues/337))
- A volume slider beside the speaker button.
- The player has the colours of your theme.
- Loop, Fit (the whole video, as large as possible) and Fill (the whole window), beside the volume in the player.
- A **Videos** row in the sidebar, and a **Photos or videos** filter that also works in Smart Albums.
- Favourites, ratings, albums, tags, search, delete and card import work on videos.

More in the [Videos guide](../guides/videos.md).

## Webcam

**Take Webcam Photo…** in the InfoBar menu takes photos with a webcam, with a timer if you like. They are saved in `Pictures/Webcam` and added to the library. It works with and without PipeWire. ([#321](https://github.com/froggy744/PIC/issues/321))

## Screenshots

**Take Screenshot…** can have PIC itself in the picture: tick **Include PIC** under the timer. ([#338](https://github.com/froggy744/PIC/issues/338))

## Fixed

- **Import all** from a camera card closed PIC before anything was copied (in v1.10.0). The card and the photos on it were not harmed.
- The text in the Webcam, network share, Import Photos and other small windows was dark on dark in the PIC Default theme. ([#336](https://github.com/froggy744/PIC/issues/336))
