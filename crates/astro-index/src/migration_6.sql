-- Stand 6: Projektstatus, aussortierte Aufnahmen, erstes Auftauchen jeder Aufnahme, neue Auftragsarten (Phase 6).
-- Läuft mit ausgeschalteten Fremdschlüsseln (siehe `Library::migrate`), weil `job` und `job_file` neu entstehen:
-- Mit eingeschalteten löschte `DROP TABLE job` über ON DELETE CASCADE alle Dateien der Aufträge mit.

-- Abgeschlossen wird nur von Hand. Neue Aufnahmen öffnen ein Projekt wieder.
ALTER TABLE project ADD COLUMN status TEXT NOT NULL DEFAULT 'open';
-- Letzte Entscheidung des Nutzers, NULL: noch nie entschieden.
ALTER TABLE project ADD COLUMN status_ms INTEGER;
-- Neue Aufnahmen haben das abgeschlossene Projekt wieder geöffnet. Die nächste Entscheidung setzt es auf NULL.
ALTER TABLE project ADD COLUMN reopened_ms INTEGER;

-- 1: Ordner `aussortiert`. Seine Aufnahmen zählen nirgends mit und werden nur getrennt angezeigt.
ALTER TABLE light_set ADD COLUMN rejected INTEGER NOT NULL DEFAULT 0;

-- Ende des ersten vollständigen Einlesens. NULL: neu eingerichteter Ordner, seine Aufnahmen gelten als Bestand.
ALTER TABLE root ADD COLUMN scanned_ms INTEGER;
UPDATE root SET scanned_ms = 0;

-- Wann eine Aufnahme zum ersten Mal aufgetaucht ist, 0 für den Bestand. Bleibt stehen, auch wenn die Datei verschwindet:
-- So erkennt der Import, was schon einmal da war. Schlüssel wie in light_quality.
CREATE TABLE light_seen (
    file_name  TEXT NOT NULL COLLATE NOCASE,
    size_bytes INTEGER NOT NULL,
    first_ms   INTEGER NOT NULL,
    PRIMARY KEY (file_name, size_bytes)
) WITHOUT ROWID;
INSERT OR IGNORE INTO light_seen (file_name, size_bytes, first_ms) SELECT file_name, size_bytes, 0 FROM light;

-- Auffällige Aufnahmen, die der Nutzer bei der Durchsicht behalten hat: Die App legt sie ihm nicht noch einmal vor.
-- Nicht in light_quality, denn eine neue Messung ersetzt dort die ganze Zeile.
CREATE TABLE light_kept (
    file_name  TEXT NOT NULL COLLATE NOCASE,
    size_bytes INTEGER NOT NULL,
    kept_ms    INTEGER NOT NULL,
    PRIMARY KEY (file_name, size_bytes)
) WITHOUT ROWID;

-- Neue Auftragsarten 'sort' (aussortieren und zurücklegen) und 'import' (vom Seestar), neue Dateizustände 'moving' und
-- 'moved'. Die erlaubten Werte prüft seit diesem Stand nur noch astro-archive, damit eine neue Art keine Tabelle mehr
-- umbaut.
CREATE TABLE job_neu (
    id             INTEGER PRIMARY KEY,
    kind           TEXT NOT NULL,
    project_id     INTEGER REFERENCES project (id) ON DELETE SET NULL,
    title          TEXT NOT NULL,
    source_volume  TEXT NOT NULL,
    source_dir     TEXT NOT NULL,
    target_volume  TEXT,
    target_dir     TEXT,
    write_manifest INTEGER NOT NULL DEFAULT 0,
    state          TEXT NOT NULL,
    message        TEXT,
    created_ms     INTEGER NOT NULL,
    updated_ms     INTEGER NOT NULL,
    finished_ms    INTEGER,
    -- Dieser Auftrag macht einen früheren rückgängig (nur 'sort').
    undo_of        INTEGER
);
INSERT INTO job_neu (id, kind, project_id, title, source_volume, source_dir, target_volume, target_dir, write_manifest,
                     state, message, created_ms, updated_ms, finished_ms)
SELECT id, kind, project_id, title, source_volume, source_dir, target_volume, target_dir, write_manifest,
       state, message, created_ms, updated_ms, finished_ms
FROM job;

CREATE TABLE job_file_neu (
    job_id        INTEGER NOT NULL REFERENCES job (id) ON DELETE CASCADE,
    seq           INTEGER NOT NULL,
    rel_path      TEXT NOT NULL COLLATE NOCASE,
    size_bytes    INTEGER NOT NULL,
    src_modified  INTEGER NOT NULL,
    src_changed   INTEGER NOT NULL,
    src_file_id   TEXT NOT NULL,
    hash          TEXT,
    dst_file_id   TEXT,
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
    state         TEXT NOT NULL,
    message       TEXT,
    dst_size      INTEGER,
    dst_modified  INTEGER,
    dst_changed   INTEGER,
    PRIMARY KEY (job_id, seq),
    UNIQUE (job_id, rel_path)
) WITHOUT ROWID;
INSERT INTO job_file_neu (job_id, seq, rel_path, size_bytes, src_modified, src_changed, src_file_id, hash, dst_file_id,
                          twin_volume, twin_path, range_offset, range_len, twin_offset, twin_len, twin_size,
                          twin_modified, twin_changed, twin_file_id, state, message, dst_size, dst_modified, dst_changed)
SELECT job_id, seq, rel_path, size_bytes, src_modified, src_changed, src_file_id, hash, dst_file_id,
       twin_volume, twin_path, range_offset, range_len, twin_offset, twin_len, twin_size,
       twin_modified, twin_changed, twin_file_id, state, message, dst_size, dst_modified, dst_changed
FROM job_file;

DROP TABLE job_file;
DROP TABLE job;
ALTER TABLE job_neu RENAME TO job;
ALTER TABLE job_file_neu RENAME TO job_file;
CREATE INDEX job_state ON job (state);
