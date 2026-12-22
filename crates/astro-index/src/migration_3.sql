-- Stand 3: Aufträge zum Archivieren, Zurückholen und Aufräumen (Phase 4, Crate astro-archive).
-- Jeder Schritt steht hier, bevor er auf der Platte passiert (Regel 5). Laufwerke stehen als Kennung
-- (`\\?\Volume{…}\`), Pfade relativ dazu, damit ein anderer Laufwerksbuchstabe nichts verwechselt (Regel 10).

CREATE TABLE job (
    id             INTEGER PRIMARY KEY,
    kind           TEXT NOT NULL CHECK (kind IN ('move', 'copy', 'recycle')),
    -- Bleibt im Verlauf, auch wenn das Projekt aus dem Index verschwindet.
    project_id     INTEGER REFERENCES project (id) ON DELETE SET NULL,
    title          TEXT NOT NULL,
    source_volume  TEXT NOT NULL,
    -- Ordner relativ zum Laufwerk, ohne führenden Backslash. Beim Aufräumen leer.
    source_dir     TEXT NOT NULL,
    target_volume  TEXT,
    target_dir     TEXT,
    write_manifest INTEGER NOT NULL DEFAULT 0,
    state          TEXT NOT NULL CHECK (state IN ('planned', 'comparing', 'copying', 'deleting', 'done',
                                                  'paused', 'conflict', 'cancelling', 'cancelled')),
    -- Letzte Meldung für den Nutzer, z. B. warum der Auftrag pausiert.
    message        TEXT,
    created_ms     INTEGER NOT NULL,
    updated_ms     INTEGER NOT NULL,
    finished_ms    INTEGER
);
CREATE INDEX job_state ON job (state);

CREATE TABLE job_file (
    job_id        INTEGER NOT NULL REFERENCES job (id) ON DELETE CASCADE,
    seq           INTEGER NOT NULL,
    -- Relativ zu source_dir und target_dir, Trennzeichen `\`. Beim Aufräumen relativ zum Laufwerk.
    rel_path      TEXT NOT NULL COLLATE NOCASE,
    size_bytes    INTEGER NOT NULL,
    -- Stempel der Quelle (astro_archive::FileStamp), FILETIME-Werte und Datei-ID als Hex.
    src_modified  INTEGER NOT NULL,
    src_changed   INTEGER NOT NULL,
    src_file_id   TEXT NOT NULL,
    -- BLAKE3 der Quelle als Hex, sobald sie gelesen ist.
    hash          TEXT,
    -- Datei-ID der fertigen Kopie am Ziel. Abbrechen entfernt nur Kopien mit dieser ID.
    dst_file_id   TEXT,
    -- Nur Aufräumen: Zwilling, dessen Bereich gleich sein muss, und sein Stempel beim Vergleich.
    twin_volume   TEXT,
    twin_path     TEXT,
    range_offset  INTEGER,
    range_len     INTEGER,
    twin_offset   INTEGER,
    twin_len      INTEGER,
    twin_size     INTEGER,
    twin_modified INTEGER,
    twin_changed  INTEGER,
    twin_file_id  TEXT,
    state         TEXT NOT NULL CHECK (state IN ('pending', 'same', 'conflict', 'skipped', 'copying', 'verified',
                                                 'deleting', 'deleted', 'kept', 'removing', 'removed',
                                                 'confirmed', 'recycling', 'recycled')),
    message       TEXT,
    PRIMARY KEY (job_id, seq),
    UNIQUE (job_id, rel_path)
) WITHOUT ROWID;

-- Ordner, die ein Auftrag am Ziel angelegt hat (relativ zum Laufwerk). Abbrechen entfernt sie wieder, falls leer.
CREATE TABLE job_dir (
    job_id  INTEGER NOT NULL REFERENCES job (id) ON DELETE CASCADE,
    rel_dir TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (job_id, rel_dir)
) WITHOUT ROWID;
