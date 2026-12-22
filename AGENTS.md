# Projektregeln (für Entwickler und KI-Agents)

**StargazingVisualizer** ist eine Windows-App für Astrofotos: Bibliothek mit Statistiken, FITS-Viewer mit zoomabhängiger Beschriftung, Observatorium (eigene Fotos an ihrer echten Stelle am Himmel) und sicheres Verschieben von Rohdaten zwischen Bibliothek und Archiv.

Hier steht nur, was dauerhaft gilt.

## Feste Regeln

**Dateien des Nutzers**
- Die Foto- und Archivordner des Nutzers enthalten echte, teils unersetzliche Daten. Entwicklung und Tests greifen **nur lesend** darauf zu. Dasselbe gilt für das Seestar: Die App liest von dort nur.
- Die App ändert nie FITS-, JPG- oder PNG-Dateien. Koordinaten, Markierungen und Notizen stehen nur in der Datenbank.
- Verschieben und Löschen gibt es nur im Archiv-Modul, nach festen Regeln (`crates/astro-archive`): Eine Quelle wird erst gelöscht, wenn die Kopie vom Ziel zurückgelesen ist und die Prüfsumme stimmt. Auch Aussortieren und der Import vom Seestar laufen darüber, nie an ihm vorbei. Tests dazu laufen ausschließlich in temporären Ordnern mit künstlichen Dateien. Der erste Lauf mit echten Daten braucht die ausdrückliche Freigabe des Nutzers.
- `process\lights.fit` ist oft der einzige Original-Stack und darf nie als Zwischenmüll gelten.
- `aussortiert` liegt immer neben `lights` auf demselben Laufwerk und zählt nirgends zur Belichtung. Aussortieren benennt nur um und lässt sich im Verlauf rückgängig machen. Was der Nutzer in der Durchsicht behält, steht in `light_kept` und wird nicht wieder vorgeschlagen.

**Datenbank**
- `%LOCALAPPDATA%\StargazingVisualizer\index.db` ist bei Nutzern in Gebrauch und enthält ihre Notizen, Anzeigenamen, Hauptbilder und gelöste Koordinaten. `schema.sql` ist Stand 1 und bleibt unverändert. Jede Schemaänderung kommt als neue Datei `migration_<n>.sql` in `MIGRATIONS` (`crates/astro-index/src/db.rs`) mit höherer `user_version`, nie Löschen und Neuanlegen. Vor jeder Migration legt die App `index-vor-stand-<n>.db` daneben.
- Angaben des Nutzers (Notiz, Name, Status, festgelegtes Hauptbild) gehen nie still verloren. Ein Projekt verschwindet nur über `merge.rs` (zusammenlegen) oder nachdem `memory.rs` sie gemerkt hat, nie über ein eigenes `DELETE FROM project`.
- Der Scan räumt nur auf, was er vollständig gelesen hat. Ein Lesefehler (`ScannedLocation::unread`, `ScanReport::unread`) heißt: unbekannt, nicht gelöscht.
- Wer eine Bilddatei zum Anzeigen oder Rechnen öffnet, nimmt `Library::current_image` bzw. `current_light`. Sie prüfen Größe und Änderungszeit gegen den Index. `image_path` ist nur für Explorer, Siril und das Archiv. Gelöste Koordinaten gelten nur für die Fassung, die gelöst wurde.
- Abgeleitete Werte im Index (z. B. Helligkeitswerte für den Autostretch) tragen eine Fassungsnummer. Ändert sich ihre Berechnung, die Nummer erhöhen, dann rechnet die App alte Werte neu. Dasselbe gilt für Himmelsvorschauen (`SKY_STYLE` im Dateinamen, `src-tauri/src/previews.rs`).
- `himmel.db` neben dem Index ist nur ein Kachelspeicher für den DSS2-Fotohimmel (`astro-hips`, Fassung 1). Stammt er aus einer anderen Fassung, legt die App ihn neu an. Nichts davon gehört in `index.db`. Quellen, die die App nicht mehr benutzen darf, löscht sie beim Start (`RETIRED_SURVEY` in `src-tauri/src/sky.rs`).
- Selbst gesetzte Standorte tragen `place.manual = 1` (Stand 9). Nur sie lassen sich verschieben und löschen, dabei ändert sich ihre Kennung (`site_id`).
- Deckkraft, „Aufhellen“ und „Ausblenden“ der Fotos im Himmel sind reine Anzeige und stehen im Speicher der WebView (`src/lib/sky/fotostil.ts`), nicht im Index.
- Aufnahmen ohne Ort im Dateikopf (DWARF) bekommen den Standort ihres Projekts: `light.site_assumed = 1`, gemerkt in `project_place` (Stand 10). Den setzt der erste Scan auf den voreingestellten Standort, danach ändert ihn nur der Nutzer. Ein echter Ort gewinnt immer, und angenommene zählen in `NightSites` nie mit. Zeiten in DWARF-Dateien sind Ortszeit am Ende der Belichtung, `capture_time.rs` rechnet sie in UTC am Beginn um.
- Zielzeiten: Die drei Vorgaben (`setting`, Schlüssel `zielzeiten`) gelten nur für Projekte ohne eigene. Nie eigene Werte damit überschreiben.
- Wer ändert, was aus Dateiköpfen gelesen wird, muss auch dafür sorgen, dass unveränderte Dateien neu gelesen werden. Der Scan überspringt sie sonst.

**Teilen**
- Jede Exportdatei geht über `saveCanvas` oder `saveSeries` (`src/lib/export.ts`). Sie tragen die Druckauflösung ein und lehnen Dateien mit EXIF, XMP oder Textblöcken ab.
- Maße, Beschnitt und verdeckte Streifen stehen nur in `TARGETS` (`src/lib/teilen/vorgaben.ts`). Schrift liegt immer in `safeArea`, das Foto läuft bis in den Beschnitt.
- Belichtung je Fassung oder Jahr kommt aus `light_summaries` (Einzelaufnahmen, jede einmal), nie aus dem Bild: Siril verdoppelt sie beim Zusammensetzen.
- Die Angaben zum Poster stehen je Jahr im Index (`setting`, Schlüssel `poster-<Jahr>`) und hängen an Katalogkennung oder Ordnername, nicht an Projektnummern.

- Der Name fürs Copyright steht im Index (`setting`, Schlüssel `urheber`) und nur in `src/lib/teilen/autor.svelte.ts`.

**Tasten**
- Jede Taste steht in `SHORTCUTS` (`src/lib/tasten.ts`). Daraus kommen die Übersicht hinter `?` und über `actionOf` die Wirkung. Nie `event.key` an anderer Stelle auswerten, außer `Escape` in Dialogen und Eingaben in Feldern.
- Kürzel gelten nicht beim Tippen und nicht, solange ein Dialog mit `aria-modal="true"` offen ist. Jeder neue Dialog braucht das Attribut.

**Datenschutz**
- FITS-Header enthalten den Aufnahmestandort (`SITELAT`, `SITELONG`). Er kommt in keinen Export, in kein Protokoll, in keinen Test und nicht ins Repo. Einzige Ausnahme: Für das Wetter in der Planung darf Rust den auf 0,1° gerundeten Ort an Open-Meteo senden, nur nach ausdrücklichem Einschalten und nur beim Öffnen der Planung. Voreinstellung ist aus.
- Die Oberfläche bekommt den Standort nicht, auch nicht in der Planung: nur Höhen, Zeiten, Abstände und Richtungen (`HorizonFrame`). Aus Rust heraus gibt ihn `Library::place_site`, zum Rechnen und fürs Wetter. **Einzige Ausnahme**: die Karte in den Einstellungen über `place_positions` (`src-tauri/src/maps.rs`), und nur sie. „Orte verbergen“ (`src/lib/orte.svelte.ts`) blendet Karte und Namen überall aus.
- Screenshots der Planung verraten über die Höhen den Breitengrad. Prüfläufe nehmen deshalb eine Kopie des Index mit verschobenen Orten (`werkzeuge/orte-verschieben.py`), erst recht für die Karte.
- Testdaten sind künstlich erzeugt. Kataloge, Himmelsdaten und Himmelskacheln gehören nicht ins Repo.
- Lizenztexte der Bibliotheken: Nach jeder Änderung an Paketen `pnpm lizenzen` ausführen, sonst bricht der Bau ab. Neue Lizenzarten oder fehlende Texte trägt man in `werkzeuge/lizenzen-bauen.mjs` ein. GPL und LGPL sind ausgeschlossen, weil der Code unter MIT steht.
- Alle Quellen und Lizenzen stehen in `src/lib/quellen.ts` (Einstellungen, Tafeln, Exporte) und `ATTRIBUTIONS.md`. Neue Daten immer an beiden Stellen. Geteilte Bilder tragen die vollständige Angabe der wirklich gezeigten Quellen: Urheber, Adresse der Quelle und der Lizenz im Klartext, „bearbeitet“ (`imprint` in `quellen.ts`, gesetzt von `src/lib/teilen/impressum.ts`). Sie wird nie gekürzt, das Layout hält ihr den Platz frei.
- Gaia, Hipparcos, DSS2 und der kostenlose Zugang von Open-Meteo sind nur nicht-kommerziell frei.

**Netzwerk**
- Nur Rust geht ins Internet (`src-tauri/src/net.rs`, allgemeiner User-Agent ohne persönliche Daten). Die Oberfläche darf das laut Content-Security-Policy nicht, und das muss so bleiben.
- Wikipedia nur auf Klick des Nutzers, Ergebnis im Index gemerkt. Nur dorthin geht die Repo-Adresse als Kontakt mit, weil Wikimedia eine verlangt. Anfragen laufen nacheinander und gepackt, neben dem Text stehen Links zum Artikel und zur Lizenz. Sterne fragt die App unter der lateinischen Bezeichnung ab („Alpha Lyrae“, `latin_names` in `astro-sky`, `src/lib/labels/wikipedia.ts`): Eigennamen wie „Atlas“ oder „Alcyone“ führen dort oft woandershin.
- Siril läuft nur mit Kopie des Bildes und kopierter Konfiguration in einem Temp-Ordner. Es beachtet die EXIF-Drehung nicht und schreibt bei PNG und TIFF ein falsches `ROWORDER`, beides fängt `solve.rs` ab.
- Nach einer neuen Version fragt die App nur auf Knopfdruck (`src-tauri/src/updates.rs`, eine Anfrage an die Release-Liste auf GitHub). Sie lädt nichts herunter, sondern öffnet die Seite im Browser. Als App-Version zählen nur Kennungen wie `v1.2.3`.
- Karten der Standorte: Kacheln kommen nur aus Dateien auf der Platte (`karte://`, `crates/astro-map`), **nie einzeln aus dem Netz**. Ein Kartenserver sähe sonst, wo der Nutzer wohnt, und OpenStreetMap verbietet Apps das Laden auf Vorrat. Welche Pakete es gibt, steht mit Ausschnitt, Ländern, Zoomstufe, Größe, Prüfsumme und Release in `src-tauri/karten.json`. Welches ein Standort vorgeschlagen bekommt, entscheidet das Land des nächsten Orts (`package_for` in `maps.rs`), nicht das Rechteck: München liegt auch in dem der Alpen. Gebaut werden sie mit `werkzeuge/karte-bauen.ps1 -Paket <id>` (jedes unter 2 GiB, sonst nimmt GitHub es nicht), die App lädt sie auf Knopfdruck. Eine veröffentlichte `id` bleibt für immer gleich, sonst findet die App die Datei `karte-<id>.pmtiles` bei Nutzern nicht wieder. Neue Dateien brauchen ein neues Release, alte bleiben für ältere Fassungen der App stehen. Fehlende Kacheln beantwortet Rust mit 404, dann vergrößert MapLibre die Weltkarte (`sparse`).
- Orte nach Namen findet `crates/astro-places` in einer eingebauten Liste (GeoNames, gebaut mit `werkzeuge/orte-bauen.py`), nie über einen Dienst im Netz. Die Oberfläche bekommt nur Namen und eine Nummer, den Standort legt Rust an (`add_town`).
- Wetter nur über `src-tauri/src/weather.rs`: ausgeschaltet geht keine Anfrage hinaus, sonst nur der auf 0,1° gerundete Ort. Zwei Anfragen: die einfache Vorhersage und das Ensemble (91 Varianten von DWD und ECMWF), aus dem die klaren Fenster kommen. Open-Meteo bewahrt Anfragen 90 Tage auf und verlangt einen sichtbaren Verweis neben den Daten (CC BY 4.0).
- Himmelsbilder zu den Zielen der Planung (`himmel://…/ziel/`, `src-tauri/src/cutouts.rs`) kommen nur vom Ausschnittsdienst des CDS (hips2fits, beide Rechner in Straßburg) und bleiben in `zielbilder` neben dem Index. Gesendet werden nur die Koordinaten des Ziels.
- Himmelskacheln laufen nur über `himmel://` (`src-tauri/src/sky.rs`). Dauerhaft gespeichert wird nur, was vom Hauptserver eines HiPS mit `hips_status … clonableOnce` kommt (Straßburg). Der Spiegel der ESA ist `unclonable`: anzeigen ja, speichern nein.
- Milchstraße (`milchstrasse-8k.jpg`) und Sterne (`sterne.bin`) liegen im Katalogordner. Fehlen sie, lädt die App sie mit Prüfsumme aus dem GitHub-Release `himmel-1` und versucht es bei Fehlern weiter (`src/lib/sky/nachladen.ts`). Kann der PC das große Bild nicht öffnen, liefert Rust es verkleinert (`?breite=4096`). Gebaut hat sie `werkzeuge/himmel-bauen.py`. Ändert sich das Format von `sterne.bin`, braucht es eine neue Kennung im Dateikopf, ein neues Release und neue Prüfsummen in `sky.rs`.

## Aufbau

| Ordner | Inhalt |
| --- | --- |
| `crates/astro-fits` | FITS lesen, Helligkeitswerte, Stretch, Vorschaubilder |
| `crates/astro-sky` | Himmelskoordinaten (TAN, SIP), Objektkatalog (`seiza` gekapselt), deutsche Namen, Sternbilder |
| `crates/astro-index` | Ordner einlesen, Regeln (Hauptbild, Rollen, Nächte), SQLite |
| `crates/astro-hips` | HiPS-Himmelskacheln: Adressen prüfen, SQLite-Speicher mit Schutz für das Panorama und Obergrenze |
| `crates/astro-night` | Sonne, Mond, Objekthöhe, Dämmerung offline nach Meeus (Nacht-Statistik). Der Aufnahmeort kommt nur als Parameter herein |
| `crates/astro-plan` | Planung ohne Daten und Netz: nutzbare Zeit je Nacht und Jahr, Bewertung, Sichtfenster aus den eigenen Aufnahmen (`window.rs`), Standorte, Horizontrahmen, Teleskop-Vorlagen (`scope.rs`). Geprüft gegen Astronomy Engine |
| `crates/astro-quality` | Qualität der Einzelaufnahmen: Hintergrund, Rauschen, Sterne, FWHM/HFD, Exzentrizität, Satellitenspuren (`QUALITY_VERSION`) |
| `crates/astro-galaxies` | Galaxien mit Rotverschiebung: NED-LVS-FITS beim Laden Stück für Stück nach SQLite (`galaxien.db` im Katalogordner), Kegelsuche |
| `crates/astro-map` | Kartendatei der Standorte lesen (PMTiles 3), kennt weder Netz noch Standorte |
| `crates/astro-places` | Orte nach Namen finden, ohne Netz: gepackte Liste aus GeoNames, Suche mit und ohne Umlaute |
| `crates/astro-import` | Teleskop per USB (Seestar: `MyWorks`, DWARF: `Astronomy`): Gerät erkennen, Dateinamen lesen, neue von bekannten Aufnahmen trennen, Zielordner vorschlagen. Kopiert selbst nichts, das macht `astro-archive` |
| `crates/astro-archive` | Archivieren, Zurückholen, Aufräumen, Aussortieren und Import nach den zehn Regeln: Auftragsbuch in `index.db` (Stand 3), Ablauf (`run.rs`), Windows-Dateisystem (`win.rs`) und Fehler-Simulation (`fake.rs`) hinter `trait Fs` |
| `src-tauri` | Tauri-Programm: Befehle, Bildprotokolle, Hintergrundaufgaben, Sicherung |
| `src` | Oberfläche (Svelte 5, TypeScript). Farben und Schriften in `src/app.css` stammen aus den Infotafeln des Nutzers. Himmel: eigener WebGL2-Renderer in `src/lib/sky/` (`engine.ts` Schnittstelle und Maus, `camera.ts`, `healpix.ts`, `stars.ts` Rechnung, `renderer.ts`, `tiles.ts`, `shaders.ts` Grafik). Die Bildschleife gehört `Sky.svelte`: erst `step`, dann `render`, dann Rahmen und Namen. Sie schläft, wenn sich nichts ändert (`FrameLoop` in `bildschleife.ts`): Wer im Himmel etwas ändert, ruft `redraw()`, in `src/lib/sky/` `wake()`. Tafeln in `src/lib/tafeln/` (Inhalt, Raster, Einzeichnungen, Zeichnen), Gitter, Maßstab und Kompass in `src/lib/himmelsraster.ts`. Teilen: `src/lib/teilen/` (Ziele mit Maßen, Beschnitt und Schärfe, dpi in PNG und JPG), `src/lib/poster/` (Auswahl, Raster, Motiv je Kachel, Zeichnen), `src/lib/vergleich/` (gemeinsame Fläche, Stand der Fassung, Zeichnen). Rundgang: alle Texte und Ankerpunkte in `src/lib/rundgang/schritte.ts` |
| `werkzeuge` | Skripte zum Prüfen und Einrichten |

Die `crates` kennen Tauri nicht und sind einzeln testbar. `src/lib/types.ts` bildet `model.rs` von Hand nach, beide zusammen ändern.

## Bauen und Prüfen

```powershell
pnpm install
node werkzeuge/kataloge-laden.mjs    # einmalig, rund 380 MB nach %LOCALAPPDATA%
uv run werkzeuge/himmel-bauen.py     # einmalig, Milchstraße und Sternkatalog (10 bis 30 min, ESA-Archiv)
pwsh -File werkzeuge/karte-bauen.ps1  # einmalig, Karte von Deutschland (1,8 GB)
pnpm tauri dev                       # App mit automatischem Neuladen
pnpm tauri build --no-bundle         # App des Nutzers: target\release\stargazing-visualizer.exe
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
pnpm check
pnpm test
node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-bibliothek.mjs --daten <leerer Ordner>
```

- **Oberfläche immer ansehen, nicht nur kompilieren.** `werkzeuge/app-fernsteuern.mjs` startet die gebaute App, führt einen Auftrag aus und macht Screenshots. `pruefung-bibliothek.mjs` ist ein vollständiges Beispiel.
- Ohne `--daten` (Umgebungsvariable `STARGAZING_DATA`) läuft die App mit dem echten Index: dann nur ansehen, nichts verändern. Mit `--daten` nimmt sie die geladenen Kataloge des Nutzers (`STARGAZING_KATALOGE`), `--kataloge <leerer Ordner>` prüft das Laden.
- Prüfungen an echten Bildern (`pruefung-viewer`, `-stretch`, `-beschriftung`, `-loesen`, `-objektfenster`, `-bildrate`, `-himmel`) laufen mit einer **Kopie** des Index: `index.db*` in einen eigenen Ordner kopieren und den als `--daten` übergeben. Für `pruefung-himmel` auch `vorschau\*-1600.jpg` mitkopieren, sonst entstehen alle Himmelsvorschauen aus den FITS-Dateien. `pruefung-deckung.mjs` mit `deckung-auswerten.py` misst, wie genau Fotos und DSS2 auf den Gaia-Sternen liegen. Der Kopf jedes Skripts nennt den Aufruf.
- `STARGAZING_OFFLINE=1` hält die App vom Netz fern (Himmelskacheln). So lässt sich prüfen, was ohne Internet sichtbar bleibt.
- Die WebView merkt sich Einstellungen der Oberfläche (zuletzt gesehener Himmelsausschnitt, Schalter) je Kennung der App. Läuft eine Prüfung mit der Exe des Nutzers, ist das sein Profil, auch mit `--daten`. Prüfskripte stellen geänderte Schalter deshalb am Ende zurück.
- `cargo run --release -p astro-fits --example kachel_zeit`, `-p astro-sky --example feld` und `--example loesen` messen Kacheln, Feldabfrage und Plate Solving an einzelnen Dateien (nur lesend), `-p astro-quality --example qualitaet_zeit` die Qualität von Einzelaufnahmen.
- `pruefung-bild-extras.mjs` klickt Export, Infotafel, Vergleich, Galaxien-Tafel und Objektnamen im Himmel durch, speichert nichts. Für die Galaxien-Tafel `--kataloge` mit einer Kopie der Kataloge plus `galaxien.db` (`cargo run --release -p astro-galaxies --example bauen -- <NEDLVS.fits> <galaxien.db>`).
- `pruefung-tafeln.mjs` klickt alle Tafelarten des Infotafel-Dialogs durch und legt jede Tafel in voller Größe als JPG ab (`BILDER` = Ordner von `--bilder`), mit `--kataloge` samt `galaxien.db` auch die Galaxien-Gesamtübersicht. Speichert nichts in der App.
- `pruefung-teilen.mjs` speichert jede Vorgabe, jede Posterform und die Vergleichstafel in einen Temp-Ordner und liest Maße, dpi und Zusatzangaben aus den Dateien. Den Speicherdialog ersetzt es im Fenster. `TEIL=export,tafel,vergleich,poster` beschränkt den Lauf.
- `pruefung-extras.mjs` misst echte Einzelaufnahmen nur lesend und schreibt die Werte in die Kopie des Index; `PROJEKT=<Ordner>` wählt das Projekt.
- Text mit JavaScript-Template-Strings (``${…}``) oder deutschen Anführungszeichen („“) nie per PowerShell-String ersetzen: PowerShell setzt `${…}` still als Variable ein und hält „“ für Stringgrenzen. Dafür das Edit-Werkzeug nehmen.
- Ist die App offen, kann der Build die Exe nicht ersetzen. Agents bitten den Nutzer, sie zu schließen, und beenden sie nie selbst.
- Manche Virenscanner (gesehen bei Bitdefender) sperren neue Testprogramme, die in einem Temp-Ordner Dateien anlegen, das Verzeichnis lesen und wieder löschen (danach `os error 32` oder `5`). Solche Logik als reine Funktion testen, nie in den Virenscanner eingreifen. Das Archiv testet deshalb nur mit `FakeFs` (`crates/astro-archive/src/fake.rs`), das echte Dateisystem prüft `werkzeuge/pruefung-archiv.mjs` in der App (die App selbst sperrt Bitdefender nicht).
- `pruefung-archiv.mjs` braucht `--daten` mit einem Ordner im Temp-Verzeichnis. Es legt dort künstliche Bibliothek und Archive an (gut 5 GB) und legt beim Aufräumen künstliche Testdateien in den echten Papierkorb des Laufwerks C:. Für den Import zusätzlich `STARGAZING_SEESTAR=<Ordner unter target>`: Dieser Ordner spielt das Gerät und wirkt nur zusammen mit `--daten`. Danach beide Ordner löschen.
- `pruefung-index.mjs` prüft mit künstlichen Dateien in einem leeren Ordner im Temp-Verzeichnis, dass Einlesen, Überschreiben und Entfernen nichts verlieren (Viewer, Kacheln, Notizen, unlesbarer Ordner, Ordner umziehen, Archivprojekt). `BILD=<JPG eines Sternfelds>` prüft zusätzlich, dass die App überschriebene Bilder selbst neu löst.
- `pruefung-alltag.mjs` klickt Statusliste, Speicher, Durchsicht und Import-Ansicht durch und startet keinen Auftrag. Braucht eine frische Kopie des Index, sonst ist der Status schon festgelegt.
- `pruefung-himmelsobjekte.mjs` klickt mit echten Mausereignissen auf Namen im Himmel: Objektfenster, Esc, Ziehen, Fotokarten daneben. Braucht eine frische Kopie des Index samt `vorschau\*-1600.jpg`. `WIKI=1` fragt dabei einmal wirklich die Wikipedia.
- `pruefung-himmel-ruhe.mjs` prüft, dass der ruhende Himmel nichts zeichnet und bei jedem Anlass sofort aufwacht. Nach jeder Änderung an der Bildschleife oder an den Kacheln laufen lassen.
- `pruefung-leistung.mjs` misst Start, Bereiche, Projekt, Speicher und Leerlauf. Zum Vergleichen alte und neue Fassung abwechselnd laufen lassen, sonst täuscht der Dateispeicher von Windows.
- `pruefung-tasten.mjs` drückt alle Kürzel und ändert Zielzeiten, Copyright-Name und Speichergrenze in der Kopie des Index. Mit `STARGAZING_OFFLINE=1` geht dabei nichts zu GitHub.
- `pruefung-dwarf.mjs` holt Aufnahmen von einem nachgebauten DWARF (Ersatzordner unter `target`, wie bei `pruefung-archiv.mjs`). `pruefung-installer.ps1` installiert die Prüf-Fassung, prüft den ersten Start und entfernt sie wieder.
- **Installer:** Zum Weitergeben nur `pwsh -File werkzeuge/installer-bauen.ps1`: baut die öffentliche Fassung des letzten Commits nach `target\veroeffentlichung`. Ein normaler Bau (`pnpm tauri build --bundles nsis`) schreibt den Windows-Benutzernamen in die Exe. Installiert wird nach `%LOCALAPPDATA%\<productName>`, die Daten liegen in `%LOCALAPPDATA%\StargazingVisualizer` (`identifier`). Beides darf nie derselbe Ordner sein, sonst nimmt das Entfernen den Index mit. `src-tauri/installer/hooks.nsh` fragt vor dem Löschen der App-Daten nach.
- `pruefung-rundgang.mjs` klickt Ersteinrichtung und alle Führungen durch, mit leerem Datenordner und mit einer Kopie. Wer eine Ansicht umbaut, prüft damit, ob die Ankerpunkte noch stimmen.
- `pruefkarte-bauen.py` baut eine erfundene Karte um 50 N / 10 O für Prüfläufe der Standortkarte (`--kataloge`).
- `pruefung-planung.mjs` klickt Planung, Horizont und Bildausschnitt durch und schreibt in die Kopie, deren Orte vorher `orte-verschieben.py` verschiebt. `WETTER=1` fragt dabei wirklich bei Open-Meteo, mit dem verschobenen Ort. `cargo run --release -p astro-sky --example ziele -- <Katalogordner>` prüft die Zielliste `crates/astro-sky/data/ziele.csv`.
- **Prüf-Fassung:** `pnpm tauri build --no-bundle --config src-tauri/tauri.pruefung.conf.json` mit `CARGO_TARGET_DIR=<Projekt>/target/pruefung` baut dort `release\stargazing-pruefung.exe` mit eigener Kennung und eigenem WebView-Profil. Mit `--exe <datei>` läuft sie neben der offenen App des Nutzers, aber nur zusammen mit `--daten`. Erst was darin geprüft ist, wird nach `target\release` gebaut.
- Ein reines `cargo build --release` zeigt ein leeres Fenster. Findet die Shell `cargo` nicht, liegt es in `%USERPROFILE%\.cargo\bin`.
- Oberfläche und Meldungen sind deutsch, Bezeichner im Code englisch, Kommentare deutsch und nur dort, wo das Warum nicht offensichtlich ist.
- `app.say(text)` zeigt einen Fehler mit rotem Rand. Erfolge brauchen ausdrücklich `"info"`. Hinweise stehen untereinander (`src/lib/hinweise.ts`), keiner darf einen anderen verdrängen.
- Fehler nie verschlucken. Eine kaputte Datei darf den Scan nicht abbrechen, muss aber sichtbar gemeldet werden.
- Versionen junger Bibliotheken (`seiza`) sind exakt festgeschrieben.

