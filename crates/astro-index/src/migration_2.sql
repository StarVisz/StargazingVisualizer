-- Stand 2: Kurztexte aus der deutschen Wikipedia. Sie werden nur auf Klick geladen und dann hier gemerkt,
-- damit das Objektfenster sie auch ohne Internet zeigt.

CREATE TABLE wiki_summary (
    query      TEXT PRIMARY KEY COLLATE NOCASE,
    -- NULL: Zu dieser Anfrage gibt es keinen passenden Artikel.
    title      TEXT,
    extract    TEXT,
    url        TEXT,
    fetched_ms INTEGER NOT NULL
);
