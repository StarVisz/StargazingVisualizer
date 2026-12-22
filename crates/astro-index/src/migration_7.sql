-- Stand 7: Angaben des Nutzers überleben das Entfernen eines Ordners, überschriebene Bilder löst die App neu.

-- Was der Nutzer einem Projekt gegeben hat, dessen letzter Ordner aus der App entfernt wurde. Bleibt ihm noch einer, steht
-- hier nur, was an den entfernten Bildern hing (Hauptbild, gelöste Bilder). Taucht ein Ordner dieses Namens wieder auf,
-- auch auf einem anderen Laufwerk, bekommt sein Projekt alles zurück und die Zeile verschwindet.
CREATE TABLE project_memory (
    folder      TEXT PRIMARY KEY COLLATE NOCASE,
    title       TEXT,
    notes       TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'open',
    status_ms   INTEGER,
    reopened_ms INTEGER,
    -- Festgelegtes Hauptbild, relativ zum Projektordner.
    main_image  TEXT,
    -- Bilder, deren Koordinaten die App bestimmt hatte, relativ zum Projektordner, als JSON-Liste.
    solved      TEXT NOT NULL DEFAULT '[]',
    removed_ms  INTEGER NOT NULL
) WITHOUT ROWID;

-- Vom Nutzer bestätigte Zuordnung eines Archivordners, dessen Archiv aus der App entfernt wurde.
CREATE TABLE link_memory (
    folder         TEXT PRIMARY KEY COLLATE NOCASE,
    project_folder TEXT NOT NULL COLLATE NOCASE
) WITHOUT ROWID;

-- 1: Die Datei wurde überschrieben, ihre früher bestimmten Koordinaten gelten nicht mehr. Die App bestimmt sie neu.
-- 2: Für diese Fassung der Datei ist das misslungen. Erst wenn sie sich wieder ändert, versucht es die App erneut.
ALTER TABLE image ADD COLUMN solve_pending INTEGER NOT NULL DEFAULT 0;
