-- Stand 5: Qualität der Einzelaufnahmen (Phase 5, Crate astro-quality). Schlüssel ist dieselbe Kennung wie in der
-- Statistik (Dateiname ohne Groß-/Kleinschreibung und Größe). So übersteht eine Messung das Archivieren und gilt
-- für alle Kopien einer Aufnahme.

CREATE TABLE light_quality (
    file_name    TEXT NOT NULL COLLATE NOCASE,
    size_bytes   INTEGER NOT NULL,
    -- astro_quality::QUALITY_VERSION der Messung. Ältere Fassungen misst die App auf Wunsch neu.
    version      INTEGER NOT NULL,
    measured_ms  INTEGER NOT NULL,
    -- Helligkeiten als Anteil des Vollausschlags, Längen in Pixeln der Datei.
    background   REAL,
    noise        REAL,
    stars        INTEGER,
    saturated    INTEGER,
    fwhm         REAL,
    hfd          REAL,
    eccentricity REAL,
    -- Spuren als JSON: [{"x0":…,"y0":…,"x1":…,"y1":…}]
    trails       TEXT NOT NULL DEFAULT '[]',
    -- Bogensekunden je Pixel aus dem Dateikopf.
    pixel_scale  REAL,
    -- Gesetzt, wenn die Datei nicht messbar war. Die Messwerte sind dann NULL.
    error        TEXT,
    PRIMARY KEY (file_name, size_bytes)
) WITHOUT ROWID;
