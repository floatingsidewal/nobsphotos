"""No BS brand marks: a periodic-table-style "NO / BS" tile with the app's
glyph in its own color in the middle.

    python make-brand.py <app> <outdir>     app: photos | video | sounds | family

Writes <outdir>/nobs-<app>-mark.png (1024), mark-<n>.png sizes, a multi-size
.ico, and nobs-<app>-banner.png (1280x640, for README headers).
Needs Pillow and the Segoe UI Black font (Windows) or Arial Black.
"""
import math
import os
import sys

from PIL import Image, ImageDraw, ImageFont

INK = (17, 20, 28, 255)         # near-black outline and lettering
PAPER = (244, 244, 241, 255)    # tile background
WHITE = (255, 255, 255, 255)

APPS = {
    # name, accent, banner tagline
    "photos": ("NoBSPhotos", (34, 195, 230, 255), "View, edit, convert. One click, no questions."),
    "video": ("NoBSVideo", (242, 84, 91, 255), "Double-click a video. It plays. That's it."),
    "sounds": ("NoBSSounds", (245, 161, 59, 255), "Play and convert audio. Nothing else."),
    "family": ("No BS", (255, 255, 255, 255), "Small apps that do what you click."),
}

S = 2048  # supersampled working size; downscaled to 1024


def font(px):
    for name in ("seguibl.ttf", "ariblk.ttf", "arialbd.ttf"):
        for d in (os.environ.get("WINDIR", "C:/Windows") + "/Fonts", "/usr/share/fonts", "/Library/Fonts"):
            p = os.path.join(d, name)
            if os.path.exists(p):
                return ImageFont.truetype(p, px)
    return ImageFont.load_default(px)


def centered_text(d, cx, cy, text, f, fill):
    l, t, r, b = d.textbbox((0, 0), text, font=f)
    d.text((cx - (l + r) / 2, cy - (t + b) / 2), text, font=f, fill=fill)


def glyph_aperture(d, cx, cy, r, color, bg):
    d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=color)
    inner = r * 0.42
    w = max(6, int(r * 0.11))
    for i in range(6):
        a = math.radians(60 * i + 15)
        px, py = cx + inner * math.cos(a), cy + inner * math.sin(a)
        b = a + math.radians(70)
        d.line((px, py, px + r * 1.1 * math.cos(b), py + r * 1.1 * math.sin(b)), fill=bg, width=w)
    pts = [(cx + inner * math.cos(math.radians(60 * i + 15)), cy + inner * math.sin(math.radians(60 * i + 15))) for i in range(6)]
    d.polygon(pts, fill=bg)
    # trim the blade lines that overshoot the rim
    ring = int(r * 0.5)
    d.ellipse((cx - r - ring, cy - r - ring, cx + r + ring, cy + r + ring), outline=bg, width=ring)


def glyph_wave(d, cx, cy, r, color, bg):
    heights = [0.35, 0.65, 1.0, 0.75, 0.95, 0.6, 0.3]
    w = r * 0.17
    gap = (2 * r - w * len(heights)) / (len(heights) - 1)
    for i, h in enumerate(heights):
        x = cx - r + i * (w + gap)
        half = r * h
        d.rounded_rectangle((x, cy - half, x + w, cy + half), radius=w / 2, fill=color)


def glyph_play(d, cx, cy, r, color, bg):
    pts = [(cx - r * 0.7, cy - r * 0.85), (cx - r * 0.7, cy + r * 0.85), (cx + r * 0.95, cy)]
    d.polygon(pts, fill=color)
    d.line(pts + [pts[0]], fill=color, width=int(r * 0.12), joint="curve")


def glyph_grid(d, cx, cy, r, color, bg):
    d.rounded_rectangle((cx - r, cy - r * 0.9, cx + r, cy + r * 0.9), radius=r * 0.18, fill=color)
    pad, gap = r * 0.18, r * 0.11
    cw = (2 * r - 2 * pad - 2 * gap) / 3
    ch = (1.8 * r - 2 * pad - 2 * gap) / 3
    for i in range(3):
        for j in range(3):
            x = cx - r + pad + i * (cw + gap)
            y = cy - r * 0.9 + pad + j * (ch + gap)
            d.rounded_rectangle((x, y, x + cw, y + ch), radius=cw * 0.15, fill=bg)


GLYPHS = {"photos": glyph_aperture, "sounds": glyph_wave, "video": glyph_play, "family": glyph_grid}


def petal(cx, cy, r):
    """A leaf: two arcs meeting at points, tilted 45 degrees."""
    pts, k = [], 0.55
    for sign in (1, -1):
        for i in range(25):
            t = math.pi * i / 24
            x, y = -math.cos(t) * r, sign * math.sin(t) * r * k
            pts.append((x, y) if sign == 1 else (-x, y))
    a = math.radians(-45)
    return [(cx + x * math.cos(a) - y * math.sin(a), cy + x * math.sin(a) + y * math.cos(a)) for x, y in pts]


def mark(app):
    _, accent, _ = APPS[app]
    dark = app == "family"
    im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    inset, radius, stroke = S * 0.035, S * 0.17, int(S * 0.034)
    box = (inset, inset, S - inset, S - inset)
    if dark:
        d.rounded_rectangle(box, radius=radius, fill=INK)
        ink, bg = WHITE, INK
    else:
        d.rounded_rectangle(box, radius=radius, fill=PAPER, outline=INK, width=stroke)
        ink, bg = INK, PAPER

    # corner accent: a small leaf in the top right, like an element's tag
    lx, ly, lr = S * 0.855, S * 0.135, S * 0.05
    d.polygon(petal(lx, ly, lr), fill=WHITE if dark else accent)

    GLYPHS[app](d, S / 2, S * 0.515, S * 0.085, WHITE if dark else accent, bg)
    f = font(int(S * 0.33))
    centered_text(d, S / 2, S * 0.285, "NO", f, ink)
    centered_text(d, S / 2, S * 0.745, "BS", f, ink)
    return im.resize((1024, 1024), Image.LANCZOS)


def banner(app, m):
    name, accent, tagline = APPS[app]
    W, H = 1280, 640
    im = Image.new("RGBA", (W, H), PAPER)
    d = ImageDraw.Draw(im)
    tile = m.resize((400, 400), Image.LANCZOS)
    im.alpha_composite(tile, (90, 120))
    bar = INK if app == "family" else accent
    d.rectangle((0, H - 22, W, H), fill=bar)
    x = 550
    d.text((x, 205), name, font=font(104), fill=INK)
    small = ImageFont.truetype(os.path.join(os.environ.get("WINDIR", "C:/Windows"), "Fonts", "segoeuisl.ttf"), 34) if os.name == "nt" else font(34)
    words, lines, line = tagline.split(), [], ""
    for w in words:
        test = (line + " " + w).strip()
        if d.textlength(test, font=small) > W - x - 70:
            lines.append(line)
            line = w
        else:
            line = test
    lines.append(line)
    for i, ln in enumerate(lines):
        d.text((x, 360 + i * 46), ln, font=small, fill=(70, 74, 84, 255))
    return im.convert("RGB")


def main():
    app, out = sys.argv[1], sys.argv[2]
    os.makedirs(out, exist_ok=True)
    m = mark(app)
    base = os.path.join(out, f"nobs-{app}")
    m.save(base + "-mark.png")
    for n in (512, 256, 128, 64, 48, 32, 16):
        m.resize((n, n), Image.LANCZOS).save(f"{base}-mark-{n}.png")
    m.save(base + "-mark.ico", sizes=[(256, 256), (128, 128), (64, 64), (48, 48), (32, 32), (16, 16)])
    banner(app, m).save(base + "-banner.png")
    print("wrote", base + "-*")


if __name__ == "__main__":
    main()
