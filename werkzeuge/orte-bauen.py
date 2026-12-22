# /// script
# requires-python = ">=3.11"
# ///
"""Baut die Ortsliste für „Standort nach Ort anlegen“ aus GeoNames (https://www.geonames.org, CC BY 4.0).

    uv run werkzeuge/orte-bauen.py <Ordner mit den Dateien von GeoNames>

Der Ordner braucht cities500.zip, alternateNamesV2.zip, admin1CodesASCII.txt und countryInfo.txt von
https://download.geonames.org/export/dump/. Ergebnis: crates/astro-places/data/orte.txt.gz, nach Einwohnern sortiert.
Je Zeile: Name, weitere Namen (mit ; getrennt), Land, Region, Breite, Länge, getrennt durch Tabulatoren.

Deutsche Namen haben Vorrang („Mailand“), der einheimische bleibt suchbar („Milano“). Koordinaten sind auf 0,001° gerundet,
das reicht für die Ortsmitte.
"""

import gzip
import io
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = ROOT / "crates/astro-places/data/orte.txt.gz"
# Stadtteile, verlassene und historische Orte
SKIPPED = {"PPLX", "PPLH", "PPLQ", "PPLW", "PPLCH"}
# Sprachen mit lateinischer Schrift, deren Ortsnamen man hier auch so eintippt
LATIN = set("cs da de en es et fi fr hr hu is it lb lt lv nl nn no pl pt ro sk sl sq sv tr ca".split())
SEATS = {"PPLC", "PPLA", "PPLA2"}
# Außerhalb Europas nur Orte ab dieser Größe und Verwaltungssitze, sonst wäre die Liste doppelt so groß.
MIN_ELSEWHERE = 5000
# Amtliche Namen, die niemand tippt oder lesen will
SHORT = {"DE": "Deutschland", "GB": "Großbritannien", "US": "USA", "CN": "China", "CZ": "Tschechien", "AE": "VAE"}


def lines(archive: Path, name: str):
    with zipfile.ZipFile(archive) as zipped, zipped.open(name) as raw:
        for line in io.TextIOWrapper(raw, encoding="utf-8", newline="\n"):
            yield line.rstrip("\r\n").split("\t")


def clean(text: str) -> str:
    return " ".join(text.replace(";", " ").split())


def main(folder: Path) -> None:
    places = {}
    regions = {}
    for line in (folder / "admin1CodesASCII.txt").read_text("utf-8").splitlines():
        code, name, _, number = line.split("\t")
        regions[code] = (name, number)
    countries = {}
    for line in (folder / "countryInfo.txt").read_text("utf-8").splitlines():
        if line and not line.startswith("#"):
            row = line.split("\t")
            # Name, Kennung, Erdteil, wichtigste Sprache
            countries[row[0]] = (row[4], row[16], row[8], row[15].split(",")[0].split("-")[0])

    for row in lines(folder / "cities500.zip", "cities500.txt"):
        big = row[7] in SEATS or int(row[14] or 0) >= MIN_ELSEWHERE or countries[row[8]][2] == "EU"
        if big and row[7] not in SKIPPED:
            places[row[0]] = row

    wanted = set(places) | {number for _, number in regions.values()} | {country[1] for country in countries.values()}
    german: dict[str, tuple[int, str]] = {}
    variants: dict[str, list[str]] = {}
    for row in lines(folder / "alternateNamesV2.zip", "alternateNamesV2.txt"):
        if row[1] not in wanted or row[6] == "1" or row[7] == "1":
            continue
        if row[1] in places and row[2] == countries[places[row[1]][8]][3] and (row[2] in LATIN or row[3].isascii()):
            variants.setdefault(row[1], []).append(clean(row[3]))
        if row[2] != "de":
            continue
        # Bevorzugte Namen vor kurzen vor den übrigen, sonst gewinnt der erste.
        rank = 2 if row[4] == "1" else 1 if row[5] == "1" else 0
        if row[1] in places:
            variants.setdefault(row[1], []).append(clean(row[3]))
        if row[1] not in german or rank > german[row[1]][0]:
            german[row[1]] = (rank, clean(row[3]))

    def name_of(number: str, fallback: str) -> str:
        return german[number][1] if number in german else clean(fallback)

    rows = []
    for number, row in places.items():
        local, plain, country, population = clean(row[1]), clean(row[2]), row[8], int(row[14] or 0)
        name = name_of(number, local)
        others = dict.fromkeys(other for other in (local, plain, *variants.get(number, [])) if other and other.casefold() != name.casefold())
        region = regions.get(f"{country}.{row[10]}")
        rows.append((-population, name, int(number), "\t".join([
            name, ";".join(others), SHORT.get(country) or name_of(countries[country][1], countries[country][0]),
            name_of(region[1], region[0]).removeprefix("Bundesland ") if region else "", f"{float(row[4]):.3f}", f"{float(row[5]):.3f}",
        ])))
    rows.sort(key=lambda entry: entry[:3])
    text = "".join(line + "\n" for *_, line in rows).encode("utf-8")
    TARGET.parent.mkdir(parents=True, exist_ok=True)
    # Ohne Zeitstempel und Dateiname, damit gleiche Daten dieselbe Datei ergeben.
    TARGET.write_bytes(gzip.compress(text, 9, mtime=0))
    print(f"{len(rows)} Orte, {len(text):,} Bytes, gepackt {TARGET.stat().st_size:,} Bytes")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]))
