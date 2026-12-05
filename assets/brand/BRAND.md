# No BS brand

Every No BS app shares one mark: a tile like a periodic-table entry, with
**NO** over **BS** in heavy black lettering and the app's glyph, in the app's
color, between them. A small leaf in the app's color sits in the top-right
corner. `brand-reference.png` is the original concept.

| Mark | App | Glyph | Accent |
| --- | --- | --- | --- |
| Black tile, white lettering | No BS (the family) | grid | white |
| Light tile, dark outline | NoBSPhotos (`nbp`) | camera aperture | cyan `#22C3E6` |
| Light tile, dark outline | NoBSVideo (`nbv`) | play triangle | red `#F2545B` |
| Light tile, dark outline | NoBSSounds (`nbs`) | waveform | orange `#F5A13B` |

Ink `#11141C`, tile `#F4F4F1`. Lettering is Segoe UI Black (Arial Black as a
fallback).

## Files

- `nobs-<app>-mark.png`: 1024 px master, with 512 to 16 px renders beside it.
- `nobs-<app>-mark.ico`: 256 to 16 px, for the Windows executable icon.
- `nobs-<app>-banner.png`: 1280 x 640 header for the README and social preview.
- `nobs-family-mark.png` and `nobs-family-banner.png`: the family mark.
- `make-brand.py`: regenerates all of the above. Change it rather than editing
  the images by hand: `python make-brand.py <photos|video|sounds|family> <outdir>`.
