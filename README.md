![NoBSPhotos](assets/brand/nobs-photos-banner.png)

# NoBSPhotos (`nbp`)

A fast photo viewer, editor and converter that does what you click and never asks
"are you sure?". It is one self-contained binary.

Part of the **No BS** family of small apps that do what you click, with
NoBSVideo (`nbv`) and NoBSSounds (`nbs`).

## Screenshots

![Viewer with filmstrip and the one-click export bar](docs/screenshots/viewer.png)
*Viewer: filmstrip on the bottom, one-click export bar below it.*

| | |
|---|---|
| ![Text annotation](docs/screenshots/annotate.png) | ![Drawing an arrow and a circle](docs/screenshots/draw.png) |
| *Text, with outline, shadow and label styles* | *Pen, highlighter, line, arrow, box and circle* |
| ![Background removed in one click](docs/screenshots/background.png) | ![Batch convert](docs/screenshots/batch.png) |
| *Background removed in one click* | *Batch: pick a format, every file converts* |

<sub>Photos: NASA (Apollo 8, Apollo 11, Apollo 17, ISS Expedition 43), public domain.</sub>

## What it does

- **View**: opens a photo and lets you step through its folder with ← / →. Has a
  filmstrip, zoom at the cursor, fit or 100 %, full screen, and an info panel.
- **One-click export**: click JPG, PNG, WEBP, AVIF, GIF, TIFF, BMP, ICO or PDF
  (or TGA, QOI or PPM under More). A copy is saved in the same folder with the new
  extension. An existing file is never overwritten: if the name is taken, you get
  `photo (1).png`.
- **Save** (Ctrl+S) writes your edits back over the original.
- **Batch**: drop several files or a folder (or use the grid button) and click a
  format. Each file is converted next to its original, in parallel.
- **Remove background**: one click cuts out the subject. Batch mode can do this
  for many files at once (output: `name (no background).png`).
- **Annotate**: text with a font, size, color and style (plain, outline, shadow,
  label); a pen, highlighter, line, arrow, box and circle.
- **Edit**: crop (free or fixed aspect), rotate, flip, and resize (by pixels,
  percent or longest side). Adjust exposure, brightness, contrast, highlights,
  shadows, saturation, warmth, tint, vignette and sharpening. One-click filters:
  Auto enhance, B&W, Sepia, Vivid, Fade, Warm, Cool and Invert.
- Undo and redo, copy and paste images (Ctrl+V pastes a screenshot), and Delete
  moves the file to the Recycle Bin.
- Unsaved edits are kept while you browse other photos in the same session.
  Leaving a tool keeps its work: text is placed and adjustments are applied.

## Formats

| | Formats |
|---|---|
| Read (built in) | JPG, PNG/APNG, WEBP, GIF, BMP, TIFF, ICO, TGA, PNM/PPM/PGM/PBM/PAM, QOI, HDR, EXR, DDS, Farbfeld, SVG |
| Read (through the OS codecs) | HEIC/HEIF, AVIF, camera RAW (CR2, CR3, NEF, ARW, DNG, ORF, RW2, RAF, SRW, PEF), JPEG XR, JPEG XL where a codec is installed. Windows uses WIC; macOS uses `sips`. |
| Write | JPG, PNG, WEBP (lossy, q90), AVIF, GIF, TIFF, BMP, ICO (multi-size), PDF, TGA, QOI, PPM |

Formats without transparency (JPG, PDF, PPM) are flattened onto white.
Metadata (EXIF) is not copied to exports, and orientation is baked into the pixels.

## Install

**Windows**
```
winget install floatingsidewal.NoBSPhotos
```
This puts `nbp` on your PATH, on x64 and ARM64 PCs alike. The winget listing is
not live yet; until it is, download from
[Releases](https://github.com/floatingsidewal/nobsphotos/releases):
`nbp-<version>-windows-x64.exe` for most PCs, or `nbp-<version>-windows-arm64.exe`
for Windows on ARM (Snapdragon and other ARM laptops). Run it from anywhere.
A direct download isn't code-signed yet, so the first time, SmartScreen asks;
click **More info > Run anyway**. winget installs don't get that prompt.
A downloaded exe also needs the Microsoft Visual C++ 2015–2022 Redistributable
(most PCs already have it; if `nbp` reports a missing `VCRUNTIME140.dll`, install
it from Microsoft). winget installs it for you.

To make it your photo app, open **••• > Register locally**. This does the
following, all for your user only:

- adds NoBSPhotos to *Open with* and to Default Apps. A downloaded copy is first
  copied to `%LOCALAPPDATA%\Programs\NoBSPhotos\`; a winget copy is registered
  where it is, so `winget upgrade` keeps it current;
- adds a **Convert with NoBSPhotos** submenu to Explorer for image files and
  folders (on Windows 11 it is under *Show more options*);
- opens Settings so you can click *Set default*. Windows does not let apps set
  themselves as the default.

**Unregister** removes all of it.

**macOS** (13.4 Ventura or later, Apple silicon)

The current release is not signed yet. Download
`NoBSPhotos-<version>-macos-unsigned.zip` from Releases, unzip it, and move
NoBSPhotos to Applications. The first time you open it, macOS blocks it: go to
**System Settings > Privacy & Security** and click **Open Anyway**. Then choose
**••• > Register locally** to make it the default for common image types.

Once releases are signed and notarized, this will be:
```
brew install --cask floatingsidewal/tap/nobsphotos
```
The cask also puts `nbp` on your PATH.

## Command line

```
nbp photo.jpg                       open
nbp --convert png a.jpg b.heic dir  convert files and folders (never overwrites)
nbp --remove-bg *.jpg               cut out subjects to PNG
nbp --register | --unregister
```

## Background removal model

The first background removal downloads the ISNet general-use model (Apache-2.0,
from the DIS project; ONNX export by rembg, about 170 MB) to
`%LOCALAPPDATA%\NoBSPhotos\models` (macOS: `~/Library/Application Support/NoBSPhotos/models`).
For a fully offline copy, put `isnet-general-use.onnx` in a `models` folder next
to `nbp.exe`. Inference uses ONNX Runtime, which is linked into the binary.

## Build

- Windows: needs Rust (MSVC toolchain) and the VS 2022 Build Tools (C++).
  Run `pwsh ./build.ps1`; the output is `dist\nbp.exe`. `pwsh ./build.ps1 -Arch arm64` cross-builds for Windows on ARM (needs the VS "MSVC ARM64 build tools").
- macOS: needs Rust and the Xcode command line tools. Run `./build-macos.sh`.

Releases are built, signed and published by GitHub Actions; see
[RELEASING.md](RELEASING.md).
For UI tests, setting `NBP_SNAPSHOT=out.png` makes the app capture its own
window and quit. `NBP_SNAPSHOT_SETUP` picks the state to capture: adjust, text,
draw, crop, info or bg.

## Known gaps

- HEIC/AVIF/RAW reading depends on the OS codecs. On Windows that means the HEIF
  Image Extensions, AV1 Video Extension and Raw Image Extension from the Store.
- Animated GIF/WEBP open as their first frame.
- The Windows exe is not code-signed yet, and it needs the Visual C++
  Redistributable (ONNX Runtime links against the shared C++ runtime).
- No Intel Mac build: ONNX Runtime, used for background removal, publishes none.

## Licence

MIT. The background-removal model (ISNet) is Apache-2.0.
