"""Writes the engine's tables of stock grain measurements our stand-ins are drawn from
(crates/engine/src/stock_spectra.rs), for the grain images in a folder:

- spectra (see `textures::spectral_grain_at`): the image's width; the side it was measured at (the
  power of two nearest its own, at most 2048); the seed of the phases our noise is drawn at; the root
  of its mean power in each half octave of size (from a cycle across to 1024) and each of four ways
  (across, the falling diagonal, down, the rising diagonal); its few sharpest repeats (a weave's
  threads, a ribbing: frequencies far stronger than the rest of their half octave), each as its
  cycles across and down and its strength; all of those as shares of the strongest, in 65535ths; and
  its values at the nine shares of the engine's tone table (none, 5%, 10%, a quarter, half, three
  quarters, 90%, 95%, all) at the side it was measured at;
- marks (see `textures::marks_grain_at`), for an image of separate marks (dots, rods, flecks): its
  width; the seed our marks are scattered by; how many marks there are; their median width (a share
  of the side, in 65535ths) and its spread, their median length over width and its spread (natural
  logarithms, in thousandths); the way they lie (hundredths of a degree) and how far they keep to it
  (thousandths, none for any way); how soft their edges are (the ramp over the width, thousandths);
  how evenly they are spaced (the mean distance to the nearest over a random scatter's, thousandths);
  and the levels of the marks and of what lies between (65535ths).

Measured as the engine reads an image (its luminance times its alpha). Each is keyed by a hash of its
file's name, so the tables hold measurements only: neither the images nor their names, and nothing of
where anything lies in them (no phases, no places of marks), so a grain drawn from them shares none of
an image's picture.

A list of seeds can be given (lines of a file's name, a seed, 1 or 0 for whether its repeats are drawn,
and "spectrum" or "marks" for how it is drawn, tab apart): each image's noise or marks is drawn at its
seed (7 where none is given), picked so that it lies far from the image it was measured from, and
without its repeats where they would line it up with it; images the list leaves out are left out.

usage: python -I tools/brushes/grain_spectra.py <folder of grain images> [<list of seeds>]
(needs Pillow, numpy and scipy)
"""
import math
import os
import sys

from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "crates/engine/src/stock_spectra.rs")
BANDS = 20
WAYS = 4
MOST = 2048
PEAKS = 8
SHARES = (0.0, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95, 1.0)
# a repeat: a frequency (with its neighbours REACH either way, as a repeat not quite even spreads)
# this many times as strong as its half octave's mean over as many, and at least PEAK_LEAST cycles
# across
REACH = 2
PEAK_OVER = 30.0
PEAK_LEAST = 3
# the side marks are measured at
MARKS_SIDE = 1024


def fnv1a(text):
    """FNV-1a, 64 bits, of the name in lower case (as the engine hashes it)."""
    h = 0xCBF29CE484222325
    for b in text.lower().encode("utf-8"):
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def grid_side(n):
    """The power of two nearest `n`, as near in the ratio either way, from 64 up to MOST."""
    below = 1 << int(math.floor(math.log2(max(n, 1))))
    side = below * 2 if n * n >= 2 * below * below else below
    return int(min(max(side, 64), MOST))


def values(path):
    """The image as the engine reads it: luminance times alpha, 0..1."""
    import numpy as np

    im = Image.open(path)
    im.load()
    if im.mode in ("RGBA", "LA", "PA") or (im.mode == "P" and "transparency" in im.info):
        a = np.asarray(im.convert("RGBA")).astype(np.float64)
        g = (a[..., 0] * 0.299 + a[..., 1] * 0.587 + a[..., 2] * 0.114) * a[..., 3] / 255
    else:
        g = np.asarray(im.convert("L")).astype(np.float64)
    return g / 255.0, im.size[0]


def square(g, n):
    """`g` averaged (or eased, bigger) to an `n` square."""
    import numpy as np

    if g.shape == (n, n):
        return g
    smaller = n < max(g.shape)
    im = Image.fromarray(g.astype(np.float32), "F")
    return np.asarray(im.resize((n, n), Image.Resampling.BOX if smaller else Image.Resampling.BICUBIC), np.float64)


def spectrum(path):
    """[width, side, BANDS x WAYS amplitudes, PEAKS x (cycles across + 32768, down + 32768,
    amplitude), 9 tones] of the image at `path`."""
    import numpy as np

    g, width = values(path)
    n = grid_side(max(g.shape))
    g = square(g, n)
    flat = np.sort(np.clip(g, 0, 1).ravel())
    tones = [int(round(float(flat[round(s * (flat.size - 1))]) * 255)) for s in SHARES]
    x = g - g.mean()
    power = np.abs(np.fft.fft2(x)) ** 2 / (n * n)
    k = np.fft.fftfreq(n) * n
    kx, ky = np.meshgrid(k, k)
    r = np.hypot(kx, ky)
    ok = r >= 1
    band = np.floor(2 * np.log2(np.where(ok, r, 1))).astype(int)
    way = np.floor(((np.degrees(np.arctan2(ky, kx)) % 180.0 + 22.5) % 180.0) / 45.0).astype(int)
    sel = ok & (band < BANDS)

    def band_means(keep):
        total = np.zeros((BANDS, WAYS))
        count = np.zeros((BANDS, WAYS))
        s = sel & keep
        np.add.at(total, (band[s], way[s]), power[s])
        np.add.at(count, (band[s], way[s]), 1)
        mean = np.where(count > 0, total / np.maximum(count, 1), 0.0)
        # a half octave too short to reach a diagonal: those ways take the others' mean
        for b in range(BANDS):
            empty = count[b] == 0
            if empty.any() and (~empty).any():
                mean[b, empty] = mean[b, ~empty].mean()
        return mean

    # the sharpest repeats: frequencies whose power about them stands far over their half octave's
    mean = band_means(np.ones_like(sel))
    shifts = range(-REACH, REACH + 1)
    around = sum(np.roll(np.roll(power, dy, 0), dx, 1) for dy in shifts for dx in shifts)
    most = np.maximum.reduce([np.roll(np.roll(power, dy, 0), dx, 1) for dy in range(-2, 3) for dx in range(-2, 3)])
    level = np.where(sel, mean[np.clip(band, 0, BANDS - 1), way] * (2 * REACH + 1) ** 2, np.inf)
    half_plane = (ky > 0) | ((ky == 0) & (kx > 0))
    candidate = sel & half_plane & (r >= PEAK_LEAST) & (power >= most) & (around > PEAK_OVER * level)
    order = np.argsort(-np.where(candidate, around, -1).ravel())[:PEAKS]
    peaks = [(int(kx.flat[i]), int(ky.flat[i]), float(np.sqrt(around.flat[i]))) for i in order if candidate.flat[i]]
    # the half octaves' means without the repeats (each with its neighbours, both ways)
    keep = np.ones_like(sel)
    for px, py, _ in peaks:
        for sx, sy in ((px, py), (-px, -py)):
            for dy in shifts:
                for dx in shifts:
                    keep[(sy + dy) % n, (sx + dx) % n] = False
    amp = np.sqrt(band_means(keep))
    top = max(float(amp.max()), max((a for _, _, a in peaks), default=0.0))
    scale = 65535 / top if top > 0 else 0.0
    out = [min(65535, width), n] + [int(round(float(v) * scale)) for v in amp.ravel()]
    for i in range(PEAKS):
        px, py, a = peaks[i] if i < len(peaks) else (0, 0, 0.0)
        out += [px + 32768, py + 32768, min(65535, int(round(a * scale)))]
    return out + tones


def marks(path):
    """[width, count, median width, width spread, median length over width, its spread, way,
    keeping to it, softness, evenness, the marks' level, the level between] of the image at `path`,
    or None for one that isn't of separate marks: each mark the image's minority (lighter or darker
    than half way between its 2% and 98% values) in one piece."""
    import numpy as np
    from scipy import ndimage

    g, width = values(path)
    n = min(MARKS_SIDE, max(g.shape))
    g = square(g, n)
    lo, hi = np.percentile(g, 2), np.percentile(g, 98)
    if hi - lo < 0.1:
        return None
    light = g > (lo + hi) / 2
    marks_light = light.mean() < 0.5
    b = light if marks_light else ~light
    lab, k = ndimage.label(b)
    if k < 3:
        return None
    idx = np.arange(1, k + 1)
    area = ndimage.sum(np.ones_like(g), lab, idx)
    keep = area >= max(4, (n / 512) ** 2 * 3)
    if keep.sum() < 3 or area.max() > 0.15 * n * n:
        return None
    yy, xx = np.mgrid[0:n, 0:n].astype(np.float64)
    cy, cx = ndimage.mean(yy, lab, idx), ndimage.mean(xx, lab, idx)
    vyy = ndimage.mean(yy * yy, lab, idx) - cy * cy
    vxx = ndimage.mean(xx * xx, lab, idx) - cx * cx
    vxy = ndimage.mean(xx * yy, lab, idx) - cx * cy
    tr, det = vxx + vyy, vxx * vyy - vxy * vxy
    disc = np.sqrt(np.maximum(tr * tr / 4 - det, 0))
    # each mark's length and width from its second moments along and across it, sized by its area
    length = np.sqrt(12 * np.maximum(tr / 2 + disc, 1e-6))
    across = np.sqrt(12 * np.maximum(tr / 2 - disc, 1e-6))
    grow = np.sqrt(area / np.maximum(length * across, 1e-6))
    length, across = (length * grow)[keep], (across * grow)[keep]
    turn = (0.5 * np.arctan2(2 * vxy, vxx - vyy))[keep]
    elong = np.log(np.maximum(length / np.maximum(across, 1e-6), 1.0))
    weights = np.maximum(np.exp(elong) - 1, 0)
    way, keeping = 0.0, 0.0
    if weights.sum() > 1e-6 and np.median(np.exp(elong)) > 1.3:
        z = (weights * np.exp(2j * turn)).sum() / weights.sum()
        keeping, way = float(abs(z)), float(np.degrees(np.angle(z) / 2) % 180)
    count = int(keep.sum())
    # how even: Clark and Evans' mean distance to the nearest over a random scatter's
    pts = np.stack([cx[keep], cy[keep]], 1) / n
    d = pts[:, None, :] - pts[None, :, :]
    d -= np.round(d)
    dist = np.sqrt((d ** 2).sum(-1))
    np.fill_diagonal(dist, 9)
    even = float(dist.min(1).mean() / (0.5 / math.sqrt(count)))
    # how soft: the pixels between a tenth and nine tenths of the way across, over the edges' length,
    # as a share of the median width
    gn = np.clip((g - lo) / (hi - lo), 0, 1)
    ramp = ((gn > 0.1) & (gn < 0.9)).sum()
    edge = (b ^ ndimage.binary_erosion(b)).sum()
    soft = min(float(ramp / max(edge, 1)) / max(float(np.median(across)), 1.0), 2.0)
    mark = float(np.percentile(g[b], 90 if marks_light else 10))
    between = float(np.median(g[~b]))
    u16 = lambda v: int(min(max(round(v), 0), 65535))  # noqa: E731
    return [u16(width), u16(count), u16(float(np.median(across)) / n * 65535), u16(float(np.std(np.log(across))) * 1000),
            u16(float(np.exp(np.median(elong))) * 1000), u16(float(np.std(elong)) * 1000), u16(way * 100), u16(keeping * 1000),
            u16(soft * 1000), u16(even * 1000), u16(mark * 65535), u16(between * 65535)]


def main():
    folder = sys.argv[1]
    seeds = None
    if len(sys.argv) > 2:
        seeds = {}
        with open(sys.argv[2], encoding="utf-8") as f:
            for line in f:
                parts = line.rstrip("\n").split("\t")
                if len(parts) >= 3 and parts[1].isdigit():
                    how = parts[3] if len(parts) > 3 else "spectrum"
                    seeds[parts[0]] = (int(parts[1]), parts[2] == "1", how)
    spectra, scattered = [], []
    for name in sorted(os.listdir(folder)):
        if name.lower().rsplit(".", 1)[-1] not in ("png", "jpg", "jpeg"):
            continue
        if seeds is not None and name not in seeds:
            continue
        seed, repeats, how = seeds.get(name, (7, True, "spectrum")) if seeds is not None else (7, True, "spectrum")
        path = os.path.join(folder, name)
        if how == "marks":
            m = marks(path)
            if m is not None:
                scattered.append((fnv1a(name), m[:1] + [seed] + m[1:]))
            continue
        m = spectrum(path)
        cut = 2 + BANDS * WAYS
        if not repeats:
            m[cut:cut + 3 * PEAKS] = [32768, 32768, 0] * PEAKS
        spectra.append((fnv1a(name), m[:2] + [seed] + m[2:]))
    spectra.sort()
    scattered.sort()
    header = """//! Written by tools/brushes/grain_spectra.py (don't edit by hand): the measurements the stand-ins
//! of the stock grains they hold are drawn from, keyed by a hash of each image's file name.
//! - How strong each grain's texture is at each size and way (see [`stock_grain_spectrum_of`]): its
//!   width, the side it was measured at, the seed of its noise's phases, its strength in each half
//!   octave and way and its sharpest repeats (cycles across and down, each from 32768, and
//!   strength), in 65535ths of the strongest, and its tones at the side measured.
//! - The marks of each grain of separate marks (see [`stock_grain_marks_of`]): its width, the seed
//!   they are scattered by, how many, their width and its spread, their length over width and its
//!   spread, the way they lie and how far they keep to it, how soft and how evenly spaced they are,
//!   and their level and the level between.
//!
//! [`stock_grain_spectrum_of`]: crate::textures::stock_grain_spectrum_of
//! [`stock_grain_marks_of`]: crate::textures::stock_grain_marks_of

#![cfg_attr(rustfmt, rustfmt_skip)]

"""
    body = lambda rows: "\n".join(f"    (0x{h:016x}, [{', '.join(str(v) for v in t)}])," for h, t in rows)  # noqa: E731
    text = (header
            + f"pub(crate) const STOCK_GRAIN_SPECTRA: &[(u64, [u16; {3 + BANDS * WAYS + 3 * PEAKS + 9}])] = &[\n{body(spectra)}\n];\n\n"
            + f"pub(crate) const STOCK_GRAIN_MARKS: &[(u64, [u16; 13])] = &[\n{body(scattered)}\n];\n")
    with open(OUT, "w", encoding="utf-8", newline="") as f:
        f.write(text)
    print(f"{len(spectra)} grains by their spectra, {len(scattered)} by their marks: {OUT}")


if __name__ == "__main__":
    main()
