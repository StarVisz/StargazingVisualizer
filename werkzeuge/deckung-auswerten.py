# /// script
# requires-python = ">=3.11,<3.15"
# dependencies = ["numpy==2.4.*", "pillow==12.*"]
# ///
"""Vergleicht die Sterne in den Bildern von pruefung-deckung.mjs mit den Gaia-Örtern aus `sterne.bin`.

    uv run werkzeuge/deckung-auswerten.py <Ordner mit deckung.json> [<sterne.bin>]
"""

import json
import os
import struct
import sys
from pathlib import Path

import numpy as np
from PIL import Image

# Die Windows-Konsole kennt sonst weder ″ noch Umlaute.
sys.stdout.reconfigure(encoding="utf-8")

RAD = np.pi / 180
folder = Path(sys.argv[1])
default = Path(os.environ.get("LOCALAPPDATA", ".")) / "StargazingVisualizer" / "kataloge" / "sterne.bin"
raw = (Path(sys.argv[2]) if len(sys.argv) > 2 else default).read_bytes()

count, bands, order, _epoch = struct.unpack_from("<IIIf", raw, 8)
start = 24 + bands * 4 + (bands * (12 << (2 * order)) + 1) * 4
kind = np.dtype([("ra", "<u4"), ("dec", "<u4"), ("mag", "<u2"), ("color", "<u2")])
stars = np.frombuffer(raw, kind, count, start)
ra, dec, mag = stars["ra"] / 2**32 * 360 * RAD, (stars["dec"] / (2**32 - 1) * 180 - 90) * RAD, stars["mag"] / 1000 - 2
places = np.stack([np.cos(dec) * np.cos(ra), np.cos(dec) * np.sin(ra), np.sin(dec)], -1)
REACH = 5

for shot in json.loads((folder / "deckung.json").read_text("utf-8")):
    view, (left, top, width, height) = shot["view"], shot["box"]
    image = np.asarray(Image.open(folder / f"deckung-{shot['name']}.png").convert("RGB")).astype(float).sum(2)
    ra0, dec0 = view["ra"] * RAD, view["dec"] * RAD
    forward = np.array([np.cos(dec0) * np.cos(ra0), np.cos(dec0) * np.sin(ra0), np.sin(dec0)])
    east = np.array([-np.sin(ra0), np.cos(ra0), 0])
    scale = width / 2 / np.sin(view["fov"] / 2 * RAD)
    x = left + width / 2 - places @ east * scale
    y = top + height / 2 - places @ np.cross(forward, east) * scale
    low, high = (2, 5) if view["fov"] > 20 else (7.5, 11.2)
    inside = (x > left + 30) & (x < left + width - 30) & (y > top + 60) & (y < top + height - 60)
    chosen = (places @ forward > 0) & inside & (mag > low) & (mag < high)
    offsets = []
    for sx, sy in zip(x[chosen], y[chosen]):
        column, row = int(sx), int(sy)
        patch = image[row - REACH : row + REACH + 1, column - REACH : column + REACH + 1]
        # Nur deutliche Sterne, sonst zählt Nebel oder Rauschen mit.
        if patch.max() < 240 or patch.max() - np.median(patch) < 120:
            continue
        light = np.clip(patch - np.percentile(patch, 60), 0, None)
        peak = np.unravel_index(light.argmax(), light.shape)
        r0, c0 = max(0, peak[0] - 2), max(0, peak[1] - 2)
        core = light[r0 : peak[0] + 3, c0 : peak[1] + 3]
        rows, columns = np.mgrid[0 : core.shape[0], 0 : core.shape[1]]
        offsets.append(
            (
                column - REACH + c0 + (columns * core).sum() / core.sum() + 0.5 - sx,
                row - REACH + r0 + (rows * core).sum() / core.sum() + 0.5 - sy,
            )
        )
    if len(offsets) < 5:
        print(f"{shot['name']:12s} zu wenige Sterne ({len(offsets)})")
        continue
    offset = np.median(offsets, 0)
    arcsec = 3600 / (scale * RAD)
    print(f"{shot['name']:12s} {len(offsets):4d} Sterne, Versatz {np.hypot(*offset):.2f} px = {np.hypot(*offset) * arcsec:.1f}″")
