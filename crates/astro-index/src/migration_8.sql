-- Stand 8: Planung (Phase 7). Standorte, Zielzeiten und Merkliste.

-- Angaben des Nutzers zu einem Standort. Ein Standort ist eine Gruppe nahe beieinander liegender Aufnahmeorte (`site`),
-- gerechnet aus den Aufnahmen. Diese Zeile hängt an dem Ort, der den Standort bildet, und hält ihn dort fest.
CREATE TABLE place (
    site_id    INTEGER PRIMARY KEY REFERENCES site (id),
    name       TEXT,
    -- 1: Dach oder Balkon darüber, höher als bisher fotografiert geht es nicht.
    roof       INTEGER NOT NULL DEFAULT 0,
    -- Acht Angaben ab Nord über Ost als JSON-Liste: learned, free oder blocked.
    directions TEXT NOT NULL DEFAULT '[]'
);

-- Vom Nutzer geänderte Zielzeit je Projekt und Filter (Schreibweise wie in light.filter). Ohne Zeile gilt der Vorschlag
-- nach Objektart.
CREATE TABLE goal (
    project_id INTEGER NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    filter     TEXT NOT NULL COLLATE NOCASE,
    seconds    INTEGER NOT NULL,
    PRIMARY KEY (project_id, filter)
) WITHOUT ROWID;

-- Zielzeiten eines Projekts, dessen letzter Ordner aus der App entfernt wurde: {"LP": 14400}.
ALTER TABLE project_memory ADD COLUMN goals TEXT NOT NULL DEFAULT '{}';

-- Merkliste: Ziele für später, auf Wunsch mit geplantem Bildausschnitt.
CREATE TABLE wish (
    id        INTEGER PRIMARY KEY,
    -- Kennung im Katalog wie openngc:NGC7000. NULL bei frei gewählten Stellen am Himmel.
    object_id TEXT UNIQUE,
    title     TEXT NOT NULL,
    code      TEXT,
    ra        REAL NOT NULL,
    dec       REAL NOT NULL,
    note      TEXT NOT NULL DEFAULT '',
    -- Bildausschnitt als JSON: {"center":[ra,dec],"rotation":…,"columns":…,"rows":…,"overlap":…}
    frame     TEXT,
    added_ms  INTEGER NOT NULL
);
