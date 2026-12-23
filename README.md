![NoBSPhotos](assets/brand/nobs-photos-banner.png)

# NoBSPhotos

**Look at a photo. Fix it. Convert it. One click, no questions.**

Double-click a photo and it's there, with the rest of its folder a key press
away. Crop it, brighten it, draw an arrow on it, cut out the background. Need a
JPG instead? Click **JPG**. NoBSPhotos is a small, free, open source photo app for
Windows and Mac: a viewer, an editor and a converter in one window.

**[Download NoBSPhotos](https://github.com/floatingsidewal/nobsphotos/releases/latest)**

On Windows it's one file, with nothing to unpack. Take the `x64` one for Intel and
AMD PCs, or `arm64` for ARM PCs such as Snapdragon laptops. It isn't code-signed
yet, so the first time, SmartScreen asks: click **More info > Run anyway**. The
Mac version is the `macos` zip, for Apple silicon. [More about installing](#install).

Like it? [Buy me a coffee](https://buymeacoffee.com/floatingsidewalk). The app
will never ask you to.

## See it

![A photo open, with the folder's other photos below it and a row of export buttons](docs/screenshots/viewer.png)
*The photo, the folder it lives in, and every format one click away.*

| | |
|---|---|
| ![An astronaut cut out from the background, on a transparent checkerboard](docs/screenshots/background.png) | ![An arrow and a circle drawn on a photo](docs/screenshots/draw.png) |
| *Background gone, in one click* | *Point at the thing you mean* |
| ![Outlined text being placed on a photo](docs/screenshots/annotate.png) | ![Four photos selected, ready to convert together](docs/screenshots/batch.png) |
| *Say something* | *Convert a whole folder at once* |

<sub>Photos: NASA (Apollo 8, Apollo 11, Apollo 17, ISS Expedition 43), public domain.</sub>

## What it does

### Look

- **Step through the folder** with ← and →, or click along the filmstrip.
- **Zoom where you point** with the mouse wheel, and drag to move around.
  Double-click switches between fit and 100%.
- **Full screen**, with nothing on it but the photo.
- **File info**: dimensions, megapixels, file size, type and whether it has
  transparency.
- **Opens the usual formats and plenty of the odd ones**, including iPhone HEIC,
  AVIF, SVG and camera RAW. [The full list](#formats).

### Fix

- **Crop**, freehand or to a shape: original, 1:1, 4:3, 3:2, 16:9 or 9:16.
- **Rotate and flip.**
- **Resize** by pixels, by percent or by the longest side.
- **Adjust** exposure, brightness, contrast, highlights, shadows, saturation,
  warmth, tint, vignette and sharpness, and watch it change as you drag.
- **One-click filters**: Auto enhance, B&W, Sepia, Vivid, Fade, Warm, Cool and
  Invert.
- **Undo and redo**, up to 40 steps (fewer on very large photos).
- **Edits wait for you.** Move on to another photo and come back: your unsaved
  edits are still there, for as long as the window is open.

### Cut out the background

- **One click** and the background is transparent.
- **It happens on your PC.** Your photo isn't uploaded anywhere. The first time, the
  app downloads the model that does the work, about 170 MB. After that it needs no
  connection. [More about the model](#the-background-model).

### Point and write

- **Draw** with a pen, highlighter, line, arrow, box or circle, in any colour and
  thickness.
- **Add text** in a choice of fonts, plain or with an outline, a shadow or a label
  behind it. Drag it to where it belongs.
- **Paste a screenshot**, mark it up, and copy or export the result.

### Convert

- **Click a format, get a copy**: JPG, PNG, WEBP, AVIF, GIF, TIFF, BMP, ICO or PDF,
  with TGA, QOI and PPM under **More**. It lands next to the original.
- **An export never replaces a file.** If the name is taken, you get
  `photo (1).png`.
- **Your location stays with you.** Copies carry the picture only. If you want the
  date, camera, location and colour profile in them too, tick **Preserve metadata** in
  the **•••** menu.
- **Do a pile at once.** Drop in several files or a folder, pick the ones you want
  and click a format. Removing backgrounds works on a whole pile too.
- **Right in Explorer**, if you want it: register the app and image files and folders
  get a **Convert with NoBSPhotos** menu.
- **Or from a terminal**, with [`nbp --convert`](#command-line).

That's the whole list.

### What it doesn't do

No accounts. No ads. No upsells. No telemetry. No cloud. No albums, and no library
to import into: your folders are already the library. No updater running in the
background. No tray icon. No startup entry. It goes online for exactly one thing,
that background model, and only when you first ask for it.

## Why I built it

Think about what you usually do with a photo. You look at it. You cut the edge off.
You need it as a JPG because some website won't take the file your phone made. Each
of those is a few seconds of work.

Then look at what the usual apps make of it: a sign-in, a cloud plan, a gallery that
wants to organise your life, a feature held back for the paid version, and
a converter website that would like you to upload your family pictures first.

I don't want any of that between me and a photo. So I put the parts I use in one
window and left the rest out. A button does what it says, right away. I made it for
me. If that's what you were looking for too, help yourself.

## Make it yours

Take it. The code in this repository is [MIT licensed](LICENSE): fork it, strip it
down, add the tool I left out, put your own name on it. You don't need my
permission, only to keep the licence notice.

There's a useful piece here for a lot of projects. The converter, the background
remover and the drawing tools each sit in a file of their own under [src](src), so
you can lift out one and leave the window behind. The [build](#build) is one
command.

The finished app also contains other people's work under their own licences, among
them ONNX Runtime (MIT) and libwebp (BSD), and the background model is Apache-2.0. If
you pass on a build of your own, pass their notices along too.

## Thanks

The clever part of the background remover isn't mine. Thank you to
[ONNX Runtime](https://github.com/microsoft/onnxruntime), to the researchers behind
[DIS and its ISNet model](https://github.com/xuebinqin/DIS), and to
[rembg](https://github.com/danielgatis/rembg) for publishing it in a form an app can
use. Thank you to the people of the
[image](https://github.com/image-rs/image) and
[resvg](https://github.com/linebender/resvg) projects, who have worked through more
file formats than anyone should have to, and to
[egui](https://github.com/emilk/egui) for the window.

Thank you as well to [PowerToys](https://github.com/microsoft/PowerToys). Its Image
Resizer put a useful photo tool on the right-click menu, where it belongs, and gave
it away. It's a great collection, and a lot of us learned from it what a small
utility can be.

It's also a big collection by now, with many years and many tools in it. That's a
fair price for being useful to everybody. The people who built it, and all the
utilities before it, had to make something for everyone, because making software was
hard. It's a lot less hard today. You can start from an app like this one, change
the three things that bother you, and have a photo tool made for exactly one person.
They cleared the path. We get to wander off it.

## The No BS family

Same idea, same mark: each one does its job and nothing else.

- **NoBSPhotos**: you're here.
- **[NoBSVideo](https://github.com/floatingsidewal/nobsvideo)**: double-click a
  video. It plays.
- **[NoBSSounds](https://github.com/floatingsidewal/nobssounds)**: play a sound,
  or convert it in one click.
- **[NoBSPdf](https://github.com/floatingsidewal/nobspdf)**: read a PDF, fill it in,
  sign it, save a copy.

---

# The details

## Install

### Windows

1. Get `nbp-<version>-windows-x64.exe` (Intel and AMD PCs) or
   `nbp-<version>-windows-arm64.exe` (ARM PCs) from
   [Releases](https://github.com/floatingsidewal/nobsphotos/releases/latest).
   `SHA256SUMS.txt` is there too, if you like to check.
2. Run it from anywhere. The first time, SmartScreen asks, because the exe isn't
   code-signed yet: click **More info > Run anyway**.
3. If Windows says `VCRUNTIME140.dll` or `MSVCP140.dll` is missing, install
   Microsoft's
   [Visual C++ Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist)
   and start it again. Many PCs already have it.

It isn't on winget yet.

**To make it your photo app**, open **••• > Register locally** (or run
`nbp --register`), then click **Set default** in the Settings page that opens.
Windows doesn't let apps make themselves the default, which is fine by me.
Registering, for your user only:

- copies the exe to `%LOCALAPPDATA%\Programs\NoBSPhotos` (a previous copy is kept as
  `nbp.old.exe`);
- adds NoBSPhotos to **Open with** and to Windows' list of default apps;
- adds the **Convert with NoBSPhotos** menu in Explorer, for image files and for
  folders. On Windows 11 it's under *Show more options*.

**Unregister** takes the menus and the registration out again. The copied exe stays
in that folder until you delete it.

### Mac

You need Apple silicon and macOS 13.4 or later.

1. Get `NoBSPhotos-<version>-macos-unsigned.zip` from
   [Releases](https://github.com/floatingsidewal/nobsphotos/releases/latest), unzip
   it and move NoBSPhotos to Applications.
2. Open it. macOS blocks it, because it isn't signed with an Apple certificate yet.
   Go to **System Settings > Privacy & Security** and click **Open Anyway**.

**••• > Register locally** makes it the default for common image types.

## Keys

| Key | Does |
|---|---|
| ← / →, Page Up / Page Down | Previous / next photo in the folder |
| Home / End | First / last photo |
| Mouse wheel, + / - | Zoom |
| Drag | Move around |
| Double-click | Fit, or 100% |
| 0 / 1 | Fit / 100% |
| F, F11 | Full screen |
| I | File info |
| C / T / D / A | Crop / Text / Draw / Adjust |
| Ctrl+R | Rotate right |
| Enter | Apply the crop, adjustments or resize |
| Ctrl+Enter | Place the text you're writing |
| Esc | Cancel the current tool, leave full screen |
| Ctrl+Z | Undo |
| Ctrl+Y, Ctrl+Shift+Z | Redo |
| Ctrl+S | Save over the original |
| Ctrl+C / Ctrl+V | Copy the image / paste an image |
| Ctrl+O | Open |
| Ctrl+A | Select everything, in batch |
| Delete | Move to the Recycle Bin, without asking |
| F1 | About, and this list |

On a Mac, Ctrl is Cmd.

## Formats

| | Formats |
|---|---|
| Opens by itself | JPG, PNG/APNG, WEBP, GIF, BMP, TIFF, ICO, TGA, PNM/PPM/PGM/PBM/PAM, QOI, HDR, EXR, DDS, Farbfeld, SVG |
| Opens with your system's help | HEIC/HEIF, AVIF, camera RAW (CR2, CR3, NEF, ARW, DNG, ORF, RW2, RAF, SRW, PEF), JPEG XR, JPEG XL |
| Writes | JPG, PNG, WEBP (lossy), AVIF, GIF, TIFF, BMP, ICO (several sizes in one), PDF (one page), TGA, QOI, PPM |

The second row uses the codecs Windows or macOS has installed. If a HEIC, AVIF or RAW
file won't open on Windows, get the **HEIF Image Extensions**, **AV1 Video Extension**
or **Raw Image Extension** from the Microsoft Store.

JPG, PDF and PPM can't be transparent, so transparent parts turn white.

## Command line

```
nbp photo.jpg                               open
nbp --convert png a.jpg b.heic folder       convert files and folders
nbp --remove-bg a.jpg folder                cut out the subject, save as PNG
nbp --register | --unregister
nbp --version
```

Formats: `jpg png webp avif gif tif bmp ico pdf tga qoi ppm`. Like the buttons,
`--convert` and `--remove-bg` never replace a file. A folder means the images directly
in it. **Preserve metadata** in the app's menu counts here too. Wildcards such as
`*.jpg` aren't expanded on Windows; name the folder instead.

## The background model

The first time you remove a background, the app downloads the ISNet general-use model
(Apache-2.0, from the DIS project, in the version rembg publishes on GitHub) to
`%LOCALAPPDATA%\NoBSPhotos\models`, or
`~/Library/Application Support/NoBSPhotos/models` on a Mac. It's about 170 MB, once.

Would you rather it never went online? Put `isnet-general-use.onnx` in a `models`
folder next to `nbp.exe` yourself.

## Known gaps

- **Exports leave the metadata behind** unless you tick **Preserve metadata**: the date,
  the camera, the location and the colour profile. Save (Ctrl+S) always keeps them. Some
  formats can't hold everything, and the app tells you what didn't fit. Turned photos
  stay the right way up either way.
- **Animations open as their first frame**, and a TIFF with several pages as its first
  page. Save never replaces such a file: your edit goes into a new one next to it.
- Photos are edited in 8 bits per colour, and colour profiles aren't used on screen, so
  wide-gamut photos can look a little different.
- Ctrl+S on a format it can't write, such as HEIC or RAW, saves a PNG next to the
  original.
- The exe needs the Visual C++ Redistributable, because ONNX Runtime does.
- No build for Intel Macs, because ONNX Runtime doesn't publish one.
- Neither the exe nor the Mac app is signed yet.

## Build

- **Windows**: Rust (MSVC toolchain) and the VS 2022 C++ Build Tools.
- **Mac**: Rust and the Xcode command line tools.

```
pwsh ./build.ps1               # dist\nbp.exe, for this PC
pwsh ./build.ps1 -Arch arm64   # cross-build for ARM64 (needs the VS ARM64 build tools)
./build-macos.sh               # on a Mac: dist/NoBSPhotos.app and a zip
```

For screenshots and UI checks, `NBP_SNAPSHOT=out.png` makes the app capture its own
window and quit, and `NBP_SNAPSHOT_SETUP` picks what to show: adjust, text, draw, crop,
info or bg. Releases are built by GitHub Actions; see [RELEASING.md](RELEASING.md).

## Licence

My code is [MIT](LICENSE). The background model (ISNet) is Apache-2.0, and the
libraries built into the app keep their own licences.
