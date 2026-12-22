-- Stand 9: Standorte, die der Nutzer selbst auf der Karte gesetzt hat.
ALTER TABLE place ADD COLUMN manual INTEGER NOT NULL DEFAULT 0;
