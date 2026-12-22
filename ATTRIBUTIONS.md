# Quellen und Lizenzen

Der Code steht unter der [MIT-Lizenz](LICENSE). Sie gilt **nicht** für die Daten und Bilder, die die App lädt oder anzeigt. Mehrere davon sind nur für **nicht-kommerzielle** Nutzung frei. Wer die App verkaufen oder mit Werbung verbreiten will, braucht dafür andere Daten oder eine Erlaubnis.

In der App stehen dieselben Angaben unter „Einstellungen → Quellen“ und direkt an den Bildern. Gepflegt werden sie in `src/lib/quellen.ts`.

## Himmel

Nichts davon liegt im Repo. Milchstraße und Sternkatalog baut `werkzeuge/himmel-bauen.py` aus den Originalen.

| Was | Quelle | Bedingungen |
|---|---|---|
| Milchstraße | NASA/Goddard Space Flight Center Scientific Visualization Studio, [Deep Star Maps 2020](https://science.nasa.gov/svs/deep-star-maps-2020/) (Ernie Wright). Gaia DR2: ESA/Gaia/DPAC | [NASA Media Usage Guidelines](https://www.nasa.gov/nasa-brand-center/images-and-media/): frei nutzbar, NASA nennen, keine Werbung mit der NASA. Die NASA unterstützt dieses Projekt nicht. Umgerechnet in Bildschirmhelligkeit |
| Sterne bis 11,5 mag | ESA/Gaia/DPAC, [Gaia DR4](https://www.cosmos.esa.int/web/gaia/data-release-4) | [CC BY-NC 3.0 IGO](https://www.cosmos.esa.int/web/gaia-users/license), nicht kommerziell. Auswahl, auf das Jahr 2026 umgerechnet |
| Helle Sterne, die in Gaia fehlen | ESA, Hipparcos (van Leeuwen 2007) | [CC BY-NC 3.0 IGO](https://www.cosmos.esa.int/web/esdc/terms-and-conditions), nicht kommerziell. Credit: ESA |
| Fotohimmel (DSS2) | Digitized Sky Survey, STScI/NASA, farbig als HiPS vom CDS Straßburg | [CC BY-NC-SA 4.0](https://archive.stsci.edu/publishing/data-use), nicht kommerziell. Die App lädt nur, was gerade zu sehen ist |

This work has made use of data from the European Space Agency (ESA) mission Gaia (https://www.cosmos.esa.int/gaia), processed by the Gaia Data Processing and Analysis Consortium (DPAC, https://www.cosmos.esa.int/web/gaia/dpac/consortium). Funding for the DPAC has been provided by national institutions, in particular the institutions participating in the Gaia Multilateral Agreement.

The Digitized Sky Surveys were produced at the Space Telescope Science Institute under U.S. Government grant NAG W-2166. The images of these surveys are based on photographic data obtained using the Oschin Schmidt Telescope on Palomar Mountain and the UK Schmidt Telescope.

DSS: © 1976–1993 UK SERC/PPARC, © 1993–2004 Anglo-Australian Observatory Board, © 1993–2003 California Institute of Technology, © AURA ([Wortlaut](https://archive.stsci.edu/publishing/data-use)). Die farbigen Kacheln „DSS colored“ stammen vom CDS, © CNRS/Unistra, [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/).

## Objekte

Die Kataloge lädt die App beim ersten Start von [seiza](https://github.com/theatrus/seiza).

| Was | Quelle | Bedingungen |
|---|---|---|
| NGC, IC, Messier, Umrisse und Größen | [OpenNGC](https://github.com/mattiaverga/OpenNGC), © 2023 Mattia Verga, übersetzt und gekürzt | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/deed.de) |
| Sharpless, LBN, LDN, Barnard, vdB, PGC und weitere | CDS/VizieR, Straßburg, [DOI 10.26093/cds/vizier](https://doi.org/10.26093/cds/vizier) | [Bedingungen des CDS](https://cds.unistra.fr/legals/): Quelle nennen |
| Sternverzeichnis | Tycho-2 (CDS I/259), Bright Star Catalogue (V/50), GCVS (B/gcvs), Washington Double Star Catalog (B/wds), Eigennamen nach IAU, über CDS/VizieR | wie oben |
| Entfernungen | CDS/SIMBAD (Wenger et al. 2000) | [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/) |
| Galaxien mit Rotverschiebung | NED-LVS, NASA/IPAC Extragalactic Database (Cook et al. 2023), [DOI 10.26132/NED8](https://doi.org/10.26132/NED8) | gemeinfrei, Zitat erbeten |

## Karten der Standorte

Nichts davon liegt im Repo. `werkzeuge/karte-bauen.ps1` schneidet die Kartenpakete aus einem Tagesstand von Protomaps, welche es gibt, steht in `src-tauri/karten.json`.

| Was | Quelle | Bedingungen |
|---|---|---|
| Kartendaten | [© OpenStreetMap-Mitwirkende](https://www.openstreetmap.org/copyright), Kacheln aufbereitet als [Protomaps Basemap](https://docs.protomaps.com/basemaps/downloads) | [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/): Quelle an der Karte nennen |
| In den Dateien enthalten | [Natural Earth](https://www.naturalearthdata.com/). Ebene `landcover`, von der App nicht gezeigt: © ESA WorldCover project 2020 / Contains modified Copernicus Sentinel data (2020) processed by ESA WorldCover consortium, vereinfacht durch die Daylight Map Distribution | gemeinfrei und [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| Darstellung | [MapLibre GL JS](https://github.com/maplibre/maplibre-gl-js) | BSD-3-Clause |

## Im Repo enthaltene Daten

| Datei | Herkunft | Bedingungen |
|---|---|---|
| `crates/astro-sky/data/sternbildgrenzen.txt` | Roman 1987 (CDS VI/42), übernommen aus [Astropy](https://www.astropy.org/) | BSD-3-Clause, Wortlaut unten |
| `crates/astro-sky/data/objekte_de.csv` | deutsche Namen, zum Teil aus der Wikipedia-Liste [„Liste von Eigennamen von Deep-Sky-Objekten“](https://de.wikipedia.org/wiki/Liste_von_Eigennamen_von_Deep-Sky-Objekten) (Autoren in der Versionsgeschichte) und aus Wikidata, ausgewählt und ergänzt | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/deed.de), **nicht MIT** |
| `crates/astro-places/data/orte.txt.gz` | Ortsnamen und Koordinaten aus [GeoNames](https://www.geonames.org/), bearbeitet: ausgewählt, gekürzt und auf 0,001° gerundet mit `werkzeuge/orte-bauen.py` | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/deed.de), **nicht MIT** |
| `crates/astro-sky/data/sternbilder.csv`, `ziele.csv` | eigene Zusammenstellung gebräuchlicher Namen und Ziele | MIT |
| `docs/bilder/` | Bildschirmfotos der App | im [README](README.md#bilder-auf-dieser-seite), **nicht MIT** |

Die Sternbildlinien stecken im Paket `seiza`: Constellation Lines von Marc van der Sluys, [DOI 10.5281/zenodo.10397192](https://doi.org/10.5281/zenodo.10397192), CC BY 4.0.

## Dienste

| Dienst | Wann | Bedingungen |
|---|---|---|
| [Open-Meteo](https://open-meteo.com/) (Modelle des DWD und des ECMWF, daraus gerechnete Wahrscheinlichkeiten) | nur nach dem Einschalten, mit auf 0,1° gerundetem Ort | Daten CC BY 4.0, kostenlos nur für nicht-kommerzielle Nutzung |
| [Wikipedia](https://de.wikipedia.org/) | nur auf Klick | Auszüge unter [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/deed.de), Autoren in der Versionsgeschichte des verlinkten Artikels. Wikipedia ist eine Marke der Wikimedia Foundation, die App gehört nicht zu ihr |
| hips2fits, CDS Straßburg | Vorschaubilder der Planung | wie DSS2 |

## Schriften und Bibliotheken

Source Serif 4, Inter und JetBrains Mono stehen unter der SIL Open Font License 1.1. Die benutzten Rust- und npm-Pakete nennen ihre Lizenzen selbst (`cargo metadata`, `pnpm licenses list`), vor allem MIT, Apache-2.0, BSD und MPL-2.0.

## HEALPix

`faceToSky` und `skyToFace` in `src/lib/sky/healpix.ts` und `healpix_cell` in `werkzeuge/himmel-bauen.py` sind nach [healpix_bare 1.0](https://healpix.sourceforge.io/) geschrieben, BSD-3-Clause. Verfahren: Górski u. a. 2005, ApJ 622, 759.

> Copyright (C) 1997-2019 Krzysztof M. Gorski, Eric Hivon, Martin Reinecke,
>                         Benjamin D. Wandelt, Anthony J. Banday,
>                         Matthias Bartelmann,
>                         Reza Ansari & Kenneth M. Ganga
>
> Redistribution and use in source and binary forms, with or without modification,
> are permitted provided that the following conditions are met:
>
> * Redistributions of source code must retain the above copyright notice, this
>   list of conditions and the following disclaimer.
>
> * Redistributions in binary form must reproduce the above copyright notice, this
>   list of conditions and the following disclaimer in the documentation and/or
>   other materials provided with the distribution.
>
> * Neither the name of the copyright holder nor the names of its contributors may
>   be used to endorse or promote products derived from this software without
>   specific prior written permission.
>
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
> ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
> WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
> DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR
> ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
> (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
> LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
> ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
> (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
> SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## Astropy

> Copyright (c) 2011-2026, Astropy Developers. All rights reserved.
>
> Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:
>
> - Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
> - Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.
> - Neither the name of the Astropy Team nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.
>
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
