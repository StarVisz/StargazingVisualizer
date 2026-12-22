-- Index der Astrofotos. Zeiten in Millisekunden seit 1970 (UTC), Winkel in Grad, Größen in Bytes.

CREATE TABLE root (
    id          INTEGER PRIMARY KEY,
    path        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    role        TEXT NOT NULL CHECK (role IN ('library', 'archive')),
    -- Kennung des Laufwerks (Volume-GUID-Pfad). Bleibt gleich, wenn sich der Buchstabe ändert.
    volume_guid TEXT,
    online      INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE project (
    id                INTEGER PRIMARY KEY,
    name              TEXT NOT NULL,
    -- Vom Nutzer vergebener Anzeigename.
    title             TEXT,
    kind              TEXT NOT NULL CHECK (kind IN ('deepsky', 'solarsystem', 'other')),
    -- Häufigster OBJECT-Eintrag aus den Dateiköpfen, z. B. 'NGC 2237'.
    object_code       TEXT,
    center_ra         REAL,
    center_dec        REAL,
    main_image_id     INTEGER REFERENCES image (id) ON DELETE SET NULL,
    main_image_pinned INTEGER NOT NULL DEFAULT 0,
    notes             TEXT NOT NULL DEFAULT ''
);

-- Ein Ordner, der zu einem Projekt gehört: der Projektordner selbst oder ein Archivordner auf D:.
CREATE TABLE location (
    id          INTEGER PRIMARY KEY,
    project_id  INTEGER NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    root_id     INTEGER NOT NULL REFERENCES root (id) ON DELETE CASCADE,
    folder      TEXT NOT NULL COLLATE NOCASE,
    -- 'library': Projektordner, 'auto': automatisch zugeordnetes Archiv, 'user': vom Nutzer bestätigt.
    link_source TEXT NOT NULL CHECK (link_source IN ('library', 'auto', 'user')),
    present     INTEGER NOT NULL DEFAULT 1,
    UNIQUE (root_id, folder)
);
CREATE INDEX location_project ON location (project_id);

-- Unterordner mit Größe (nur die Dateien direkt darin). rel_path '' ist der Ordner selbst.
CREATE TABLE folder (
    location_id INTEGER NOT NULL REFERENCES location (id) ON DELETE CASCADE,
    rel_path    TEXT NOT NULL,
    kind        TEXT NOT NULL,
    file_count  INTEGER NOT NULL,
    size_bytes  INTEGER NOT NULL,
    PRIMARY KEY (location_id, rel_path)
) WITHOUT ROWID;

CREATE TABLE image (
    id            INTEGER PRIMARY KEY,
    location_id   INTEGER NOT NULL REFERENCES location (id) ON DELETE CASCADE,
    rel_path      TEXT NOT NULL,
    role          TEXT NOT NULL,
    size_bytes    INTEGER NOT NULL,
    modified_ms   INTEGER NOT NULL,
    width         INTEGER,
    height        INTEGER,
    channels      INTEGER,
    object_name   TEXT,
    filter        TEXT,
    stack_count   INTEGER,
    live_time_s   REAL,
    date_obs      TEXT,
    program       TEXT,
    camera        TEXT,
    -- astro_sky::Wcs als JSON und daraus abgeleitete Werte.
    wcs           TEXT,
    wcs_source    TEXT CHECK (wcs_source IN ('header', 'sibling', 'solved', 'manual')),
    center_ra     REAL,
    center_dec    REAL,
    scale_arcsec  REAL,
    north_angle   REAL,
    field_width   REAL,
    field_height  REAL,
    history       TEXT NOT NULL DEFAULT '[]',
    -- Wird erst beim Erzeugen der Vorschau bekannt.
    is_linear     INTEGER,
    stats         TEXT,
    error         TEXT,
    UNIQUE (location_id, rel_path)
);

CREATE TABLE light_set (
    id          INTEGER PRIMARY KEY,
    location_id INTEGER NOT NULL REFERENCES location (id) ON DELETE CASCADE,
    rel_path    TEXT NOT NULL,
    -- 'present': Ordner vorhanden, 'missing': Ordner fehlt, obwohl das Laufwerk da ist.
    state       TEXT NOT NULL DEFAULT 'present' CHECK (state IN ('present', 'missing')),
    UNIQUE (location_id, rel_path)
);

CREATE TABLE light (
    id            INTEGER PRIMARY KEY,
    light_set_id  INTEGER NOT NULL REFERENCES light_set (id) ON DELETE CASCADE,
    file_name     TEXT NOT NULL,
    size_bytes    INTEGER NOT NULL,
    modified_ms   INTEGER NOT NULL,
    object_name   TEXT,
    filter        TEXT,
    exposure_s    REAL,
    gain          REAL,
    sensor_temp_c REAL,
    focus_pos     INTEGER,
    date_obs      TEXT,
    -- Aufnahmenacht als Datum des Abends, 'JJJJ-MM-TT'.
    night         TEXT,
    ra            REAL,
    dec           REAL,
    camera        TEXT,
    site_id       INTEGER REFERENCES site (id),
    error         TEXT,
    UNIQUE (light_set_id, file_name)
);
CREATE INDEX light_identity ON light (file_name, size_bytes);
CREATE INDEX light_night ON light (night);

-- Aufnahmestandort, auf 0,01 Grad gerundet. Nur für Mond- und Höhenrechnung, nie exportieren.
CREATE TABLE site (
    id        INTEGER PRIMARY KEY,
    latitude  REAL NOT NULL,
    longitude REAL NOT NULL,
    UNIQUE (latitude, longitude)
);

CREATE TABLE setting (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;
