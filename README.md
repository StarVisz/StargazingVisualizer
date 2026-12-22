# StargazingVisualizer

Windows-App für Astrofotos. Sie ordnet deine Aufnahmen, beschriftet die Objekte darauf, legt fertige Fotos an ihre echte Stelle am Himmel und hilft bei der Planung der nächsten klaren Nacht. Gemacht für Smart-Teleskope wie Seestar und DWARF, kostenlos und ohne Werbung.

*A free Windows desktop app (Tauri, Rust, Svelte) for organising astrophotos, labelling the objects in them, viewing them at their true position on the sky and planning the next clear night. The user interface is in German.*

![Herz- und Seelennebel als eigene Fotos im Himmel, mit den Namen der Objekte](docs/bilder/himmel.jpg)

**[Herunterladen](https://github.com/StarVisz/StargazingVisualizer/releases/latest)** · [Installieren](#installieren) · [Datenschutz](#datenschutz) · [Quellen und Lizenzen](#lizenz) · [Impressum](IMPRESSUM.md)

## Was die App kann

### Bibliothek

![Bibliothek mit Projektkarten](docs/bilder/bibliothek.jpg)

- Jeder Ordner mit Aufnahmen wird zu einem Projekt. Die App erkennt das Objekt, sucht das beste Bild heraus und zählt die Belichtung je Filter und Nacht.
- Suche nach Name, Katalognummer oder Sternbild, dazu Filter, Sortierung, Notizen und der Stand „offen“ oder „abgeschlossen“.
- **Vom Teleskop holen:** Seestar oder DWARF per USB anschließen. Die App findet neue Einzelaufnahmen, schlägt für jede den passenden Ordner vor und kopiert sie mit Prüfsumme. Am Teleskop ändert und löscht sie nichts.

### Bilder ansehen und beschriften

![Projekt Herznebel mit beschrifteten Objekten, Belichtung und Nächten](docs/bilder/projekt.jpg)

- Öffnet FITS, JPG, PNG und TIFF, mit Autostretch und Zoom bis auf den einzelnen Pixel.
- Namen und Umrisse von Nebeln, Galaxien, Sternhaufen und Sternen. Je näher du heranzoomst, desto mehr erscheinen. Ein Klick auf einen Namen zeigt Angaben zum Objekt und auf Wunsch den Kurztext aus der Wikipedia.
- Fehlen einem Bild die Himmelskoordinaten, bestimmt die App sie auf Knopfdruck, ohne Internet. Gelingt das nicht, hilft Siril aus, falls es installiert ist.
- Zwei Fassungen eines Bildes übereinanderlegen und vergleichen.
- Je Nacht der Verlauf mit Höhe des Objekts, Mond und Dämmerung.

### Himmel

- Deine Fotos an ihrer echten Stelle zwischen Milchstraße, Sternen und Fotohimmel. Ziehen dreht den Himmel, das Mausrad zoomt hinein.
- Suche nach Fotos, Objekten, Sternen und Sternbildern, dazu Sternbildlinien und anklickbare Objektnamen.
- **Horizont** zeigt den Himmel über deinem Standort, mit einem Regler durch die Nacht.
- **Ausschnitt** legt den Rahmen deines Teleskops über den Himmel, auch gedreht oder als Mosaik. Die Koordinaten zum Abtippen stehen daneben.

### Planung

![Planung mit sieben Nächten, klaren Stunden und Zielen](docs/bilder/planung.jpg)

- Die nächsten sieben Nächte mit den Stunden, in denen es voraussichtlich klar wird, und wie sicher die Vorhersage ist. Sie rechnet mit 91 Varianten der Wettermodelle von DWD und ECMWF.
- Rund 320 Ziele, sortiert danach, wie lange sie in dieser Nacht gut stehen und wie sie ins Bildfeld deines Teleskops passen.
- Die App lernt aus deinen Aufnahmen, in welche Richtungen der Blick an deinem Standort frei ist.
- **Weiter belichten** zeigt offene Projekte mit der Zeit, die noch fehlt, die **Merkliste** sammelt Ideen für später.

- Standorte legst du über den Ortsnamen, mit Koordinaten oder per Klick auf die Karte an. Karten gibt es für Deutschland, große Teile Europas, die Kanaren, Namibia, die USA und die ganze Welt in der Übersicht. Du lädst nur, was du brauchst.

### Einzelaufnahmen durchsehen

Die App misst Hintergrund, Rauschen, Sternschärfe, Sternform und Satellitenspuren und legt dir auffällige Aufnahmen vor, mit Lupe und Vergleich. Du entscheidest. Aussortiertes landet in einem Ordner neben den übrigen Aufnahmen und lässt sich zurückholen.

### Speicher

![Speicher mit Laufwerken, Vorschlägen und Platzbedarf je Projekt](docs/bilder/speicher.jpg)

- Zeigt, welches Projekt wie viel Platz braucht und was sich freiräumen lässt.
- Verschiebt Rohdaten auf eine andere Platte und holt sie zurück. Eine Quelle wird erst gelöscht, wenn die Kopie zurückgelesen ist und die Prüfsumme stimmt. Nach einem Absturz fragt die App, ob sie dort weitermachen soll.
- Findet doppelte Aufnahmen und Zwischendateien von Siril. Aufgeräumt wird in den Papierkorb und nur, wenn du es startest.

### Teilen und Statistik

- **Export** für Handy, Instagram, AstroBin und Druck bis 30 × 40 cm mit 300 dpi und Beschnitt, mit oder ohne Beschriftung.
- **Infotafeln** in vier Arten, eine Tafel aller Galaxien im Bild samt Entfernung, Vergleichstafeln und ein **Jahresposter**.
- **AstroBin:** Belichtungstabelle zum Einfügen.
- **Statistik:** Stunden je Monat und Filter, ein Kalender deiner Nächte, Mond und Dunkelheit.

Die Taste `?` zeigt alle Tastenkürzel, das Fragezeichen oben rechts startet einen Rundgang durch jeden Bereich.

## Installieren

Geprüft ist die App unter Windows 11.

1. Unter [Releases](https://github.com/StarVisz/StargazingVisualizer/releases/latest) die Datei `Stargazing_…_x64-setup.exe` laden. Administratorrechte braucht sie nicht.
2. Windows warnt beim Öffnen („Der Computer wurde durch Windows geschützt“), weil der Installer nicht signiert ist: Ein Zertifikat kostet jedes Jahr Geld, dieses Projekt ist kostenlos. Vergleiche zuerst die Prüfsumme mit der Angabe im Release:

   ```powershell
   Get-FileHash .\Stargazing_1.0.1_x64-setup.exe
   ```

   Stimmt sie überein, klick auf „Weitere Informationen“ und dann auf „Trotzdem ausführen“.
3. Beim ersten Start richtest du Ordner und Teleskop ein. Auf Wunsch lädt die App Kataloge (380 MB), Himmelsdaten (35 MB) und Karten für die Standorte (je nach Gegend 17 MB bis 1,8 GB).

Die App liest Fotos nur und verändert sie nie. Verschieben und Löschen gibt es allein bei den Einzelaufnahmen und im Bereich „Speicher“, und immer erst auf deinen Klick. Eine eigene Sicherung ersetzt sie nicht.

### Teleskope

| Teleskop | Stand |
| --- | --- |
| Seestar S30 Pro | geprüft |
| Seestar S30, S30 Plus, S50, S50 Pro | Bildfeld hinterlegt, noch nicht am Gerät geprüft |
| DWARF II, 3, mini, Draco | Bildfeld hinterlegt, **noch nicht am echten Gerät geprüft**. Die App folgt Beschreibungen und Beispieldateien |

Rückmeldungen zu anderen Geräten sind unter [Issues](https://github.com/StarVisz/StargazingVisualizer/issues) willkommen. Häng dort bitte keine FITS-Dateien an, in ihnen steht dein Aufnahmeort.

## Datenschutz

Die App arbeitet lokal, braucht kein Konto und sendet weder Bilder noch Nutzungsdaten. Der Aufnahmeort aus den FITS-Dateien bleibt auf deinem Rechner. Ins Internet geht sie nur dafür:

| Wofür | Wann | Was hinausgeht |
| --- | --- | --- |
| Kataloge, Himmelsdaten, Karten | beim Einrichten oder auf Knopfdruck | nur der Abruf der Datei |
| Fotohimmel und Vorschaubilder der Ziele | beim Ansehen von Himmel und Planung | die gezeigte Himmelsgegend, an das CDS in Straßburg, beim Fotohimmel als Ersatz an die ESA |
| Wetter | nur nach dem Einschalten | dein Standort, auf 0,1° (rund 10 km) gerundet, an Open-Meteo |
| Wikipedia-Kurztext | nur auf Klick | der Name des Objekts |
| Neue Version | nur auf Klick | eine Anfrage an GitHub |

Wie bei jedem Abruf im Internet sieht der jeweilige Server dabei deine IP-Adresse. Die Karten der Standorte liest die App von der Platte, kein Kartenserver sieht, wohin du schaust. Auch die Ortssuche läuft ohne Internet.

## Technik

Der Kern ist in Rust geschrieben, die Oberfläche in Svelte 5, zusammen laufen sie in Tauri 2. Den Himmel zeichnet ein eigener WebGL2-Renderer, von hinten nach vorn:

1. **Milchstraße** aus den Deep Star Maps der NASA, ohne deren helle Sterne
2. **Sterne** bis 11,5 mag aus Gaia DR4 und Hipparcos, als Lichtpunkte bei jedem Zoom scharf
3. **Fotohimmel** DSS2, weich eingeblendet zwischen 40° und 20° Bildfeld
4. **Eigene Fotos** über ihre Himmelskoordinaten (TAN und TAN-SIP), mit Deckkraft und „Aufhellen“ je Foto

### Selbst bauen

Voraussetzungen: Windows 11 mit WebView2, Rust, Visual Studio Build Tools, Node 24, pnpm, PowerShell 7 und [uv](https://docs.astral.sh/uv/).

```powershell
pnpm install
node werkzeuge/kataloge-laden.mjs        # Objektkataloge, rund 380 MB
uv run werkzeuge/himmel-bauen.py         # Milchstraße und Sterne, dauert je nach ESA-Archiv 10 bis 30 Minuten
pwsh -File werkzeuge/karte-bauen.ps1     # Karte von Deutschland, 1,8 GB, nur für die Standorte
pnpm tauri dev
```

Himmelsdaten und Karten kann auch die App selbst laden, dann entfallen die beiden mittleren Schritte. Alles landet unter `%LOCALAPPDATA%\StargazingVisualizer\kataloge` und gehört nicht ins Repo. Die fertige App baut `pnpm tauri build --no-bundle`, danach liegt sie unter `target\release\stargazing-visualizer.exe`. Einen Installer zum Weitergeben baut `pwsh -File werkzeuge/installer-bauen.ps1`, ohne den eigenen Benutzernamen im Programm.

Regeln und Aufbau für Mitwirkende stehen in [AGENTS.md](AGENTS.md).

## Lizenz

Der Code steht unter der [MIT-Lizenz](LICENSE). **Himmelsbilder, Kataloge, deutsche Objektnamen, Karte und Wetterdaten haben eigene Bedingungen, mehrere sind nur nicht-kommerziell frei:** [ATTRIBUTIONS.md](ATTRIBUTIONS.md). Die Lizenztexte aller Programmbibliotheken liegen dem Installer bei und stehen in der App unter „Quellen und Lizenzen“.

- Karte: © [OpenStreetMap-Mitwirkende](https://www.openstreetmap.org/copyright), ODbL 1.0, Kacheln von [Protomaps](https://protomaps.com)
- Wetter: [Open-Meteo.com](https://open-meteo.com/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), aus Vorhersagen von DWD und ECMWF. Die klaren Stunden rechnet die App daraus selbst.

### Bilder auf dieser Seite

Die Bildschirmfotos stehen nicht unter der MIT-Lizenz.

- **Astrofotos:** © Danizzel, alle Rechte vorbehalten
- **Himmel und Vorschaubilder der Ziele:** Digitized Sky Survey 2, STScI/NASA, © UK SERC/PPARC, Anglo-Australian Observatory Board, Caltech und AURA, farbig vom CDS Straßburg, © CNRS/Unistra, bearbeitet, [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/). Unter derselben Lizenz stehen `himmel.jpg` und `planung.jpg` als Ganzes, ausgenommen die Astrofotos. Milchstraße: NASA/Goddard Space Flight Center Scientific Visualization Studio, Gaia DR2: ESA/Gaia/DPAC. Sterne: ESA/Gaia/DPAC, [CC BY-NC 3.0 IGO](https://creativecommons.org/licenses/by-nc/3.0/igo/)
- **Namen, Umrisse und Angaben zu Objekten:** [OpenNGC](https://github.com/mattiaverga/OpenNGC), © 2023 Mattia Verga, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/), bearbeitet. [CDS/VizieR](https://doi.org/10.26093/cds/vizier). Entfernungen: [CDS/SIMBAD](https://simbad.cds.unistra.fr/), [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/)
- **Wetter:** Open-Meteo.com, CC BY 4.0, mit La Palma als Beispielstandort

Seestar ist eine Marke von ZWO, DWARF von DWARFLAB. Dieses Projekt gehört zu keinem der Hersteller.

[Impressum](IMPRESSUM.md)
