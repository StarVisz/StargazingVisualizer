-- Stand 10: Standort für Aufnahmen ohne Ortsangabe, je Projekt.
ALTER TABLE light ADD COLUMN site_assumed INTEGER NOT NULL DEFAULT 0;

CREATE TABLE project_place (
    project_id INTEGER PRIMARY KEY REFERENCES project (id) ON DELETE CASCADE,
    site_id    INTEGER NOT NULL REFERENCES site (id),
    -- 1: vom Nutzer gewählt, 0: beim ersten Einlesen angenommen
    manual     INTEGER NOT NULL DEFAULT 0
);

-- Vom Nutzer gewählter Standort für Aufnahmen ohne Ortsangabe eines Projekts, dessen letzter Ordner entfernt wurde.
ALTER TABLE project_memory ADD COLUMN place_site_id INTEGER REFERENCES site (id);
