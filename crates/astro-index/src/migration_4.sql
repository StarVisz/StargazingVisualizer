-- Stand 4: voller Stempel der Kopie am Ziel (Größe, Änderungszeit, ChangeTime; die Datei-ID steht schon in
-- dst_file_id). Vor dem Löschen einer Quelle muss die Kopie noch genau so sein wie beim Prüfen, sonst liest die App
-- sie neu und vergleicht die Prüfsumme (unabhängige Prüfung von Phase 4, Befund R2).

ALTER TABLE job_file ADD COLUMN dst_size INTEGER;
ALTER TABLE job_file ADD COLUMN dst_modified INTEGER;
ALTER TABLE job_file ADD COLUMN dst_changed INTEGER;
