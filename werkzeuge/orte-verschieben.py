"""Verschiebt alle Aufnahmeorte in einer KOPIE des Index auf den erfundenen Ort 50 N / 10 O.

Aufruf: python werkzeuge/orte-verschieben.py <Kopie>/index.db

Abstände zwischen den Orten bleiben ungefähr gleich. Danach verraten weder Screenshots noch eine Wetteranfrage den echten
Standort. Den echten Index lehnt das Skript ab.
"""

import os
import sqlite3
import sys
from pathlib import Path

path = Path(sys.argv[1]).resolve()
real = Path(os.environ.get("LOCALAPPDATA", "")).resolve() / "StargazingVisualizer"
if not path.is_file() or path.is_relative_to(real):
    sys.exit("Nur für eine Kopie des Index, nicht für den echten")

db = sqlite3.connect(path)
main = db.execute(
    "SELECT s.latitude, s.longitude FROM site s JOIN light l ON l.site_id = s.id GROUP BY s.id ORDER BY count(*) DESC LIMIT 1"
).fetchone()
if main is None:
    sys.exit("Keine Aufnahmeorte im Index")
rows = db.execute("SELECT id, latitude, longitude FROM site").fetchall()
with db:
    # Erst weit weg, sonst stößt ein verschobener Ort an einen noch nicht verschobenen (eindeutiger Schlüssel).
    db.executemany("UPDATE site SET latitude = ?, longitude = ? WHERE id = ?", [(-80 + 0.01 * i, -170.0, r[0]) for i, r in enumerate(rows)])
    db.executemany(
        "UPDATE site SET latitude = ?, longitude = ? WHERE id = ?",
        # Selbst gesetzte Orte liegen auf der Karte genauer als 0,01° und dürfen beim Runden nicht zusammenfallen.
        [(round(max(-85, min(85, 50 + la - main[0])), 5), round((10 + lo - main[1] + 540) % 360 - 180, 5), i) for i, la, lo in rows],
    )
print(f"{len(rows)} Orte verschoben")
