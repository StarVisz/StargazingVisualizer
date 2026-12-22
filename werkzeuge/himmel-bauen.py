# /// script
# requires-python = ">=3.11,<3.15"
# dependencies = ["numpy==2.4.*", "openexr==3.4.*", "pillow==12.*"]
# ///
"""Baut die beiden Himmelsdateien der App aus den Originalen von NASA und ESA.

    uv run werkzeuge/himmel-bauen.py                    # legt sie in den Katalogordner der App
    uv run werkzeuge/himmel-bauen.py --ziel <Ordner>

- `milchstrasse-8k.jpg`: „Deep Star Maps 2020“ der NASA, Fassung ohne die hellen Sterne (Hipparcos und Tycho).
- `sterne.bin`: alle Sterne bis 11,5 mag aus Gaia DR4, dazu helle Sterne aus Hipparcos, die in Gaia fehlen.

Beides gehört nicht ins Repo. Quellen und Lizenzen: ATTRIBUTIONS.md. Das Archiv der ESA bricht anonyme Abfragen nach
60 s ab und kürzt Antworten still auf 50.000 Zeilen, meldet dabei aber COMPLETED. Deshalb holt das Skript eine
Himmelszelle nach der anderen, teilt zu volle und zählt am Ende gegen COUNT(*). Abfragen nach Helligkeit statt nach
Zelle bleiben ab 11,4 mag hängen. Fertige Zellen bleiben im Arbeitsordner, ein zweiter Lauf macht dort weiter.
"""

import argparse
import csv
import hashlib
import io
import os
import struct
import sys
import time
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
import OpenEXR
from PIL import Image

NASA = "https://assets.science.nasa.gov/content/dam/science/cds/svs/a000000/a004800/a004851/milkyway_2020_8k.exr"
NASA_SHA256 = "361d1961647af073b3b3e4aea4fca85f15b3c9d915e0c8c4befb02520dadd10a"
TAP = "https://gea.esac.esa.int/tap-server/tap"
AGENT = {"User-Agent": "StargazingVisualizer-himmel-bauen"}

LIMIT = 11.5
ROW_CAP = 50_000
# `source_id` beginnt mit der HEALPix-Zelle der Stufe 12 (nested), eine Himmelszelle ist also ein Nummernbereich.
QUERY_ORDER, SOURCE_ORDER, SOURCE_SHIFT = 2, 12, 35
# Gaia DR4 gilt für 2017,5, Hipparcos für 1991,25. Die Sterne sollen auf heutigen Fotos liegen.
GAIA_EPOCH, HIP_EPOCH, EPOCH = 2017.5, 1991.25, 2026.0
COLUMNS = "source_id, ra, dec, phot_g_mean_mag, bp_rp, pmra, pmdec"

# Helligkeitsgruppen und HEALPix-Stufe, muss zu src/lib/sky/stars.ts passen.
BANDS = [6.5, 8.0, 9.0, 10.0, 10.75, 11.5]
CELL_ORDER = 2
MAG_OFFSET, COLOR_OFFSET, UNKNOWN_COLOR = 2.0, 2.0, 0xFFFF
RAD = np.pi / 180


def open_url(url, data=None, timeout=300):
    return urllib.request.urlopen(urllib.request.Request(url, data, AGENT), timeout=timeout)


def query(adql):
    """Antwort als Text oder `None`, wenn das Archiv die Abfrage abgebrochen hat."""
    fields = {"REQUEST": "doQuery", "LANG": "ADQL", "FORMAT": "csv", "PHASE": "RUN", "QUERY": adql}
    with open_url(f"{TAP}/async", urllib.parse.urlencode(fields).encode()) as response:
        job = response.geturl()
    while True:
        with open_url(f"{job}/phase") as response:
            phase = response.read().decode().strip()
        if phase == "COMPLETED":
            with open_url(f"{job}/results/result") as response:
                return response.read().decode()
        if phase in ("ERROR", "ABORTED"):
            return None
        time.sleep(1.5)


def rows(adql, attempts=4):
    for attempt in range(attempts):
        text = query(adql)
        if text is not None:
            return list(csv.reader(io.StringIO(text)))[1:]
        time.sleep(5 * (attempt + 1))
    sys.exit(f"Das Archiv bricht diese Abfrage immer wieder ab: {adql}")


def save(path, data):
    partial = path.with_name(path.name + ".teil")
    partial.write_bytes(data)
    os.replace(partial, path)


def gaia_cell(work, order, cell):
    """Alle Sterne einer Himmelszelle als CSV ohne Kopfzeile."""
    file = work / f"gaia-{order}-{cell}.csv"
    if file.exists():
        return file.read_bytes()
    width = 1 << (SOURCE_SHIFT + 2 * (SOURCE_ORDER - order))
    text = query(
        f"SELECT {COLUMNS} FROM gaiadr4.gaia_source WHERE source_id >= {cell * width} "
        f"AND source_id < {(cell + 1) * width} AND phot_g_mean_mag < {LIMIT}"
    )
    if text is None or text.count("\n") - 1 >= ROW_CAP:
        if order >= QUERY_ORDER + 3:
            sys.exit(f"Himmelszelle {order}/{cell} lässt sich nicht laden. Später noch einmal starten, Fertiges bleibt.")
        return b"".join(gaia_cell(work, order + 1, cell * 4 + child) for child in range(4))
    data = text.partition("\n")[2].strip().encode()
    data = data + b"\n" if data else b""
    save(file, data)
    return data


def gaia_stars(work):
    [[count]] = rows(f"SELECT COUNT(*) AS n FROM gaiadr4.gaia_source WHERE phot_g_mean_mag < {LIMIT}")
    cells = 12 << (2 * QUERY_ORDER)
    print(f"Gaia DR4: {count} Sterne in {cells} Himmelszellen", flush=True)
    parts = []
    with ThreadPoolExecutor(3) as pool:
        for number, data in enumerate(pool.map(lambda cell: gaia_cell(work, QUERY_ORDER, cell), range(cells)), 1):
            parts.append(data)
            if number % 16 == 0:
                print(f"  {number} von {cells}", flush=True)
    return parse_gaia(b"".join(parts), int(count))


def parse_gaia(data, expected):
    table = np.genfromtxt(io.BytesIO(data), delimiter=",", usecols=(1, 2, 3, 4, 5, 6))
    ids = [line.partition(b",")[0] for line in data.splitlines()]
    if len(table) != expected or len(set(ids)) != expected:
        sys.exit(f"Unvollständig: {len(table)} Zeilen, {len(set(ids))} verschiedene, erwartet {expected}")
    return table


def move(ra, dec, pm_ra, pm_dec, years):
    """Eigenbewegung in mas/Jahr, `pm_ra` enthält cos(Dec) schon."""
    shift = np.nan_to_num(np.stack([pm_ra, pm_dec])) * years / 3.6e6
    return (ra + shift[0] / np.maximum(np.cos(dec * RAD), 1e-6)) % 360, np.clip(dec + shift[1], -90, 90)


def vectors(ra, dec):
    return np.stack([np.cos(dec * RAD) * np.cos(ra * RAD), np.cos(dec * RAD) * np.sin(ra * RAD), np.sin(dec * RAD)], -1)


def bright_stars(gaia):
    """Sterne aus Hipparcos heller als 7 mag, zu denen Gaia binnen 5 Bogensekunden keinen hellen Stern kennt."""
    table = np.array(
        [
            [float(value) if value else np.nan for value in row]
            for row in rows(
                "SELECT ra, dec, hp_mag, b_v, pm_ra, pm_de FROM public.hipparcos_newreduction WHERE hp_mag < 7"
            )
        ]
    )
    if not 10_000 < len(table) < ROW_CAP:
        sys.exit(f"Hipparcos unerwartet groß oder klein: {len(table)}")
    ra, dec = move(table[:, 0], table[:, 1], table[:, 4], table[:, 5], GAIA_EPOCH - HIP_EPOCH)
    known = gaia[gaia[:, 2] < 9]
    known = vectors(known[:, 0], known[:, 1]).T
    place = vectors(ra, dec)
    nearest = np.concatenate([(place[i : i + 500] @ known).max(1) for i in range(0, len(place), 500)])
    missing = nearest < np.cos(5 / 3600 * RAD)
    # BP-RP liegt für normale Sterne nahe am 1,2-Fachen von B-V, das reicht für die Farbe am Bildschirm.
    return np.stack([ra, dec, table[:, 2], table[:, 3] * 1.2, table[:, 4], table[:, 5]], -1)[missing]


def healpix_cell(ra, dec, order):
    """Nummer der HEALPix-Zelle (nested).

    Nach `loc2hpc` und `hpd2nest` aus healpix_bare 1.0, BSD-3-Clause, Copyright (C) 1997-2019 Krzysztof M. Gorski,
    Eric Hivon, Martin Reinecke u. a., voller Wortlaut in ATTRIBUTIONS.md.
    """
    z = np.sin(dec * RAD)
    quarters = (ra % 360) / 90
    # Gürtel: Fläche und Lage (0..1) aus den auf- und absteigenden Kanten
    ascending, descending = 0.5 + quarters - 0.75 * z, 0.5 + quarters + 0.75 * z
    rise, fall = np.floor(ascending), np.floor(descending)
    face = np.where(rise == fall, rise % 4 + 4, np.where(rise < fall, rise, fall + 8))
    x, y = descending - fall, 1 + rise - ascending
    # Polkappen: Abstand zu den beiden Kanten, die sich am Pol treffen
    quarter = np.minimum(3, np.floor(quarters))
    along = quarters - quarter
    reach = np.sqrt(3 * np.maximum(0, 1 - np.abs(z)))
    near, far = np.minimum(1, along * reach), np.minimum(1, (1 - along) * reach)
    north, south = z > 2 / 3, z < -2 / 3
    face = np.select([north, south], [quarter, quarter + 8], face).astype(int)
    x, y = np.select([north, south], [1 - far, near], x), np.select([north, south], [1 - near, far], y)
    # Lage in ganze Schritte, dann die Bits von x und y abwechselnd
    size = 1 << order
    column, row = (np.clip((side * size).astype(int), 0, size - 1) for side in (x, y))
    cell = face << (2 * order)
    for bit in range(order):
        cell += ((column >> bit) % 2 << (2 * bit)) + ((row >> bit) % 2 << (2 * bit + 1))
    return cell


def write_catalog(gaia, bright, target):
    """Kopf, Tabelle der Anfänge je Gruppe und Zelle, dann 12 Bytes je Stern: RA, Dec, Helligkeit, Farbe."""
    ra, dec = move(gaia[:, 0], gaia[:, 1], gaia[:, 4], gaia[:, 5], EPOCH - GAIA_EPOCH)
    bra, bdec = move(bright[:, 0], bright[:, 1], bright[:, 4], bright[:, 5], EPOCH - GAIA_EPOCH)
    ra, dec = np.concatenate([ra, bra]), np.concatenate([dec, bdec])
    mag, color = (np.concatenate([gaia[:, i], bright[:, i]]) for i in (2, 3))
    cells = 12 << (2 * CELL_ORDER)
    group = np.searchsorted(BANDS, mag, side="right") * cells + healpix_cell(ra, dec, CELL_ORDER)
    # Auch gleich helle Sterne in fester Reihenfolge, das Archiv liefert sie mal so, mal so: Sonst hätte jeder Lauf eine
    # andere Prüfsumme.
    order = np.lexsort((dec, ra, mag, group))
    starts = np.searchsorted(group[order], np.arange(len(BANDS) * cells + 1))
    stars = np.zeros(len(ra), np.dtype([("ra", "<u4"), ("dec", "<u4"), ("mag", "<u2"), ("color", "<u2")]))
    stars["ra"] = np.round(ra[order] / 360 * 2**32).astype(np.int64) % 2**32
    stars["dec"] = np.round((dec[order] + 90) / 180 * (2**32 - 1)).astype(np.int64)
    stars["mag"] = np.round((mag[order] + MAG_OFFSET) * 1000)
    tint = np.round((np.clip(color[order], -1.5, 8) + COLOR_OFFSET) * 1000)
    stars["color"] = np.where(np.isnan(tint), UNKNOWN_COLOR, tint)
    header = struct.pack("<8sIIIf", b"STERNE01", len(ra), len(BANDS), CELL_ORDER, EPOCH)
    header += np.array(BANDS, "<f4").tobytes() + starts.astype("<u4").tobytes()
    save(target, header + stars.tobytes())


def check_catalog(gaia, bright):
    """Die bekanntesten hellen Sterne müssen da sein, sonst stimmt die Ergänzung nicht."""
    ra, dec = np.concatenate([gaia[:, 0], bright[:, 0]]), np.concatenate([gaia[:, 1], bright[:, 1]])
    mag = np.concatenate([gaia[:, 2], bright[:, 2]])
    known = {
        "Sirius": (101.287, -16.716), "Canopus": (95.988, -52.696), "Arktur": (213.915, 19.182),
        "Wega": (279.235, 38.784), "Capella": (79.172, 45.998), "Rigel": (78.634, -8.202),
        "Beteigeuze": (88.793, 7.407), "Altair": (297.696, 8.868), "Deneb": (310.358, 45.280),
        "Polaris": (37.955, 89.264), "Antares": (247.352, -26.432), "Spica": (201.298, -11.161),
    }  # fmt: skip
    places = vectors(ra, dec)
    for name, (star_ra, star_dec) in known.items():
        near = places @ vectors(np.float64(star_ra), np.float64(star_dec)) > np.cos(0.02 * RAD)
        if not (near & (mag < 2.6)).any():
            sys.exit(f"{name} fehlt im Katalog")
        if (near & (mag < 2.6)).sum() > 1:
            print(f"  Hinweis: {name} steht mehrfach hell im Katalog", flush=True)


def milky_way(work, target):
    source = work / "milkyway_2020_8k.exr"
    if not source.exists():
        print("NASA-Milchstraße wird geladen (131 MB)", flush=True)
        with open_url(NASA) as response:
            save(source, response.read())
    if hashlib.sha256(source.read_bytes()).hexdigest() != NASA_SHA256:
        source.unlink()
        sys.exit("Die NASA-Karte hat eine andere Prüfsumme als beim Entwickeln. Bitte prüfen, nicht einfach ersetzen.")
    channels = OpenEXR.File(str(source)).channels()
    linear = channels["RGB"].pixels.astype(np.float32)
    # Linear gespeichert, hier in Bildschirmwerte umgerechnet. Der Faktor hebt die Milchstraße auf die Helligkeit an,
    # die der Nutzer anhand der Probebilder gewählt hat.
    shown = np.clip(linear * 2.2, 0, 1) ** (1 / 2.2)
    image = Image.fromarray(np.round(shown * 255).astype(np.uint8))
    buffer = io.BytesIO()
    image.save(buffer, "JPEG", quality=90, subsampling=0, optimize=True, progressive=False)
    save(target, buffer.getvalue())


def main():
    # Die Windows-Konsole zeigt sonst keine Umlaute.
    sys.stdout.reconfigure(encoding="utf-8")
    default = Path(os.environ.get("LOCALAPPDATA", ".")) / "StargazingVisualizer" / "kataloge"
    parser = argparse.ArgumentParser(description="Baut Milchstraße und Sternkatalog für den Himmel der App")
    parser.add_argument("--ziel", type=Path, default=default)
    parser.add_argument("--arbeit", type=Path, default=Path(__file__).resolve().parent.parent / "target" / "himmel-bau")
    options = parser.parse_args()
    options.ziel.mkdir(parents=True, exist_ok=True)
    options.arbeit.mkdir(parents=True, exist_ok=True)
    milky_way(options.arbeit, options.ziel / "milchstrasse-8k.jpg")
    gaia = gaia_stars(options.arbeit)
    bright = bright_stars(gaia)
    print(f"Aus Hipparcos ergänzt: {len(bright)} Sterne, davon {(bright[:, 2] < 3).sum()} heller als 3 mag")
    check_catalog(gaia, bright)
    write_catalog(gaia, bright, options.ziel / "sterne.bin")
    for name in ("milchstrasse-8k.jpg", "sterne.bin"):
        file = options.ziel / name
        print(f"{name}  {file.stat().st_size} Bytes  sha256 {hashlib.sha256(file.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()
