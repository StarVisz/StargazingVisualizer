// Alle Datenquellen der App an einer Stelle: Kurzform für die Zeile in geteilten Bildern, voller Wortlaut mit Lizenz
// und Link für Bildbeschreibung und Einstellungen. Reine Rechnung, gezeichnet wird anderswo.

interface License {
  name: string;
  url: string | null;
}

export interface Source {
  /** Kurzform für Hinweise in der App */
  short: string;
  /**
   * Vollständige Angabe auf geteilten Bildern, wenn die Kurzform den Lizenzen nicht genügt. Adressen stehen im Klartext,
   * weil ein Bild keine Links hat. Gebrochen wird nur an Leerzeichen, geschützte halten zusammen.
   */
  imprint?: string;
  /** Werk und Urheber im vollen Wortlaut */
  name: string;
  license: License | null;
  url: string;
  /** Die App übersetzt und kürzt die Daten. CC BY-SA verlangt, das zu sagen. */
  changed?: boolean;
}

const CC_BY: License = { name: "CC BY 4.0", url: "https://creativecommons.org/licenses/by/4.0/deed.de" };
const CC_BY_SA: License = { name: "CC BY-SA 4.0", url: "https://creativecommons.org/licenses/by-sa/4.0/deed.de" };
const CC_BY_NC_SA: License = { name: "CC BY-NC-SA 4.0", url: "https://creativecommons.org/licenses/by-nc-sa/4.0/deed.de" };
const CC_BY_NC_IGO: License = { name: "CC BY-NC 3.0 IGO", url: "https://creativecommons.org/licenses/by-nc/3.0/igo/" };
const ODBL: License = { name: "ODbL 1.0", url: "https://opendatacommons.org/licenses/odbl/1-0/" };

// Die Reihenfolge gilt auch für die Zeile im Bild.
export const SOURCES = {
  osm: {
    short: "© OpenStreetMap-Mitwirkende (ODbL 1.0)",
    name: "OpenStreetMap, © OpenStreetMap-Mitwirkende (openstreetmap.org/copyright), aufbereitet als Protomaps Basemap",
    license: ODBL,
    url: "https://www.openstreetmap.org/copyright",
  },
  geonames: {
    short: "GeoNames (CC BY 4.0)",
    name: "Ortsnamen für die Standortsuche aus GeoNames, ausgewählt und gekürzt",
    license: CC_BY,
    url: "https://www.geonames.org/",
    changed: true,
  },
  openngc: {
    short: "OpenNGC (CC BY-SA 4.0)",
    // CC BY-SA 4.0, Abschnitt 3(a)(1): Urheber und Vermerk wie vom Autor angegeben, Quelle, Lizenz mit Adresse, Änderung.
    imprint:
      "OpenNGC, ©\u00a02023\u00a0Mattia\u00a0Verga (github.com/mattiaverga/OpenNGC), CC\u00a0BY-SA\u00a04.0 (creativecommons.org/licenses/by-sa/4.0), bearbeitet",
    name: "OpenNGC, © 2023 Mattia Verga",
    license: CC_BY_SA,
    url: "https://github.com/mattiaverga/OpenNGC",
    changed: true,
  },
  simbad: {
    short: "CDS/SIMBAD (ODbL 1.0)",
    // ODbL 1.0, Abschnitt 4.3: Sind Links nicht möglich, gehören die Adressen im Klartext dazu.
    imprint: "CDS/SIMBAD (simbad.cds.unistra.fr), ODbL\u00a01.0 (opendatacommons.org/licenses/odbl/1-0)",
    name: "CDS/SIMBAD, Straßburg (Wenger et al. 2000, A&AS 143, 9)",
    license: ODBL,
    url: "https://simbad.cds.unistra.fr/",
  },
  vizier: {
    short: "CDS/VizieR",
    imprint: "CDS/VizieR (doi.org/10.26093/cds/vizier)",
    name: "CDS/VizieR, Straßburg (DOI 10.26093/cds/vizier)",
    license: null,
    url: "https://doi.org/10.26093/cds/vizier",
  },
  iau: {
    short: "IAU-Sternnamen",
    name: "IAU Catalog of Star Names",
    license: null,
    url: "https://www.iau.org/",
  },
  nedlvs: {
    short: "NED-LVS, NASA/IPAC Extragalactic Database (Cook et al. 2023)",
    name: "NED-LVS, NASA/IPAC Extragalactic Database (Cook et al. 2023, ApJS 268, 14)",
    license: { name: "gemeinfrei", url: null },
    url: "https://doi.org/10.26132/NED8",
  },
  milkyway: {
    short: "NASA/GSFC Scientific Visualization Studio, Gaia DR2: ESA/Gaia/DPAC",
    name: "Deep Star Maps 2020 (Ernie Wright), NASA/Goddard Space Flight Center Scientific Visualization Studio, Gaia DR2: ESA/Gaia/DPAC",
    license: null,
    url: "https://science.nasa.gov/svs/deep-star-maps-2020/",
  },
  gaia: {
    short: "ESA/Gaia/DPAC (CC BY-NC 3.0 IGO)",
    name: "ESA/Gaia/DPAC, Gaia DR4",
    license: CC_BY_NC_IGO,
    url: "https://www.cosmos.esa.int/web/gaia",
  },
  hipparcos: {
    short: "ESA/Hipparcos",
    name: "Helle Sterne aus Hipparcos (ESA)",
    license: CC_BY_NC_IGO,
    url: "https://www.cosmos.esa.int/web/hipparcos",
  },
  dss2: {
    short: "DSS2, STScI und CDS Straßburg",
    name: "Digitized Sky Survey (DSS2), STScI/NASA, © UK SERC/PPARC, Anglo-Australian Observatory Board, Caltech und AURA, farbig als HiPS-Kacheln vom CDS Straßburg, © CNRS/Unistra",
    license: CC_BY_NC_SA,
    url: "https://archive.stsci.edu/dss/",
  },
  seiza: {
    short: "seiza",
    name: "seiza von theatrus",
    license: { name: "Apache-2.0", url: null },
    url: "https://github.com/theatrus/seiza",
  },
  boundaries: {
    short: "Roman 1987",
    name: "Roman 1987, CDS/VizieR VI/42",
    license: null,
    url: "https://cdsarc.cds.unistra.fr/viz-bin/cat/VI/42",
  },
  figures: {
    short: "Constellation Lines (CC BY 4.0)",
    name: "Constellation Lines von Marc van der Sluys, hemel.waarnemen.com, DOI 10.5281/zenodo.10397192",
    license: CC_BY,
    url: "https://doi.org/10.5281/zenodo.10397192",
  },
  openmeteo: {
    short: "Open-Meteo.com (CC BY 4.0)",
    name: "Wetterdaten von Open-Meteo.com",
    license: CC_BY,
    url: "https://open-meteo.com/",
  },
  wikipedia: {
    short: "Wikipedia (CC BY-SA 4.0)",
    name: "Kurztexte aus der deutschen Wikipedia",
    license: CC_BY_SA,
    url: "https://de.wikipedia.org/",
  },
  names: {
    short: "Wikipedia (CC BY-SA 4.0)",
    name: "Deutsche Objektnamen, zum Teil aus der „Liste von Eigennamen von Deep-Sky-Objekten“ der deutschen Wikipedia und aus Wikidata, ausgewählt und ergänzt",
    license: CC_BY_SA,
    url: "https://de.wikipedia.org/wiki/Liste_von_Eigennamen_von_Deep-Sky-Objekten",
  },
  fonts: {
    short: "Source Serif 4, Inter, JetBrains Mono",
    name: "Source Serif 4, Inter und JetBrains Mono",
    license: { name: "SIL Open Font License", url: null },
    url: "https://openfontlicense.org/",
  },
} satisfies Record<string, Source>;

export type SourceId = keyof typeof SOURCES;

/** Eine benutzte Quelle. Bei VizieR gehört der Katalog dazu, z. B. `vizier:VII/20`, denn er wird einzeln zitiert. */
export type Use = SourceId | `vizier:${string}`;

/** Veröffentlichungen hinter den VizieR-Katalogen, die im Objektkatalog stecken. */
const VIZIER_CATALOGS: Record<string, string> = {
  "VII/20": "Sharpless 1959 (VII/20)",
  "VII/9": "Lynds 1965 (VII/9)",
  "VII/7A": "Lynds 1962 (VII/7A)",
  "VII/220A": "Barnard 1927 (VII/220A)",
  "VII/21": "van den Bergh 1966 (VII/21)",
  "VII/231": "Cederblad 1946 (VII/231)",
  "VII/237": "Paturel et al. 2003, HyperLEDA (VII/237)",
  "VII/26D": "Nilson 1973, UGC (VII/26D)",
  "VII/284": "Green 2019 (VII/284)",
  "III/215": "van der Hucht 2001 (III/215)",
  "V/50": "Hoffleit & Warren 1991 (V/50)",
  // Das Sternverzeichnis mischt seine Kataloge, je Stern ist die Herkunft nicht mehr zu erkennen.
  sterne:
    "Tycho-2 (I/259), Bright Star Catalogue (V/50), GCVS (B/gcvs), Washington Double Star Catalog (B/wds), Eigennamen nach IAU",
};

/** Benannte Sterne im Bildfeld. */
export const STARS: Use = "vizier:sterne";
/** Entfernungen der Objekte: aus SIMBAD gebaut, deshalb unter ODbL. */
export const DISTANCES: Use = "simbad";

/** Nur für Einträge ohne Kennung mit Herkunft. Was hier fehlt, steht in OpenNGC samt Nachträgen. */
const BY_CODE: [RegExp, Use][] = [
  [/^Sh\s?2/i, "vizier:VII/20"],
  [/^LBN/i, "vizier:VII/9"],
  [/^LDN/i, "vizier:VII/7A"],
  [/^B\s?\d/, "vizier:VII/220A"],
  [/^vdB/i, "vizier:VII/21"],
  [/^Ced/i, "vizier:VII/231"],
  [/^PGC/i, "vizier:VII/237"],
  [/^UGC/i, "vizier:VII/26D"],
  [/^SNR/i, "vizier:VII/284"],
  [/^WR/, "vizier:III/215"],
  [/^H[DR]\s?\d/, "vizier:V/50"],
  [/^(PN|PK|Abell)/i, "simbad"],
];

/** Woher Name, Lage, Größe und Helligkeit eines Objekts stammen. Seine Kennung sagt es: `vizier:VII/20:Sh2-155`. */
export function sourceOfObject(object: { id: string; code: string }): Use {
  const [origin, catalog] = object.id.split(":");
  if (object.id.includes(":")) {
    if (origin === "vizier") return catalog ? `vizier:${catalog}` : "vizier";
    if (origin === "simbad") return "simbad";
    if (origin === "iau-csn") return "iau";
    if (origin === "openngc" || origin === "messier" || origin === "caldwell") return "openngc";
  }
  return BY_CODE.find(([pattern]) => pattern.test(object.code))?.[1] ?? "openngc";
}

/** Quellen beschrifteter Objekte und Sterne. */
export function usesOfItems(items: { source: { object: { id: string; code: string } } | { star: unknown } }[]): Use[] {
  return [...new Set(items.map((item) => ("object" in item.source ? sourceOfObject(item.source.object) : STARS)))];
}

const sourceId = (use: Use): SourceId => (use.startsWith("vizier:") ? "vizier" : (use as SourceId));

/** Jede Quelle einmal, in fester Reihenfolge. */
function sourcesOf(uses: Iterable<Use>): SourceId[] {
  const used = new Set([...uses].map(sourceId));
  return (Object.keys(SOURCES) as SourceId[]).filter((id) => used.has(id));
}

/** `Daten: OpenNGC (CC BY-SA 4.0), CDS/VizieR`, leer ohne Quellen. */
export function shortLine(uses: Iterable<Use>): string {
  const ids = sourcesOf(uses);
  return ids.length ? `Daten: ${ids.map((id) => SOURCES[id].short).join(", ")}` : "";
}

export interface CreditLines {
  /** Schriftgröße, zu der die Zeilen passen */
  size: number;
  lines: string[];
}

/** Vollständige Angabe für geteilte Bilder, leer ohne Quellen. */
export function imprintText(uses: Iterable<Use>): string {
  const texts = sourcesOf(uses).map((id) => (SOURCES[id] as Source).imprint ?? SOURCES[id].short);
  return texts.length ? `Daten: ${texts.join(" · ")}` : "";
}

/** Verteilt Wörter auf Zeilen, die höchstens `width` breit sind. Adressen haben keine Leerzeichen und bleiben ganz. */
function breakLines(words: string[], width: number, measure: (text: string) => number): string[] {
  const lines: string[] = [];
  let line = "";
  for (const word of words) {
    const next = line ? `${line} ${word}` : word;
    if (line && measure(next) > width) {
      lines.push(line);
      line = word;
    } else line = next;
  }
  return line ? [...lines, line] : lines;
}

/**
 * Vollständige Quellenangabe für eine Breite. Sie wird nie gekürzt: Die größte Schrift, mit der sie in `most` Zeilen
 * passt, sonst die kleinste mit so vielen Zeilen wie nötig. Spart eine kaum kleinere Schrift eine Zeile, gilt sie.
 * `measure` misst Text in einer Schriftgröße.
 */
export function creditLines(
  uses: Iterable<Use>,
  width: number,
  largest: number,
  measure: (text: string, size: number) => number,
  { most = 3, smallest = 9 }: { most?: number; smallest?: number } = {},
): CreditLines {
  const words = imprintText(uses).split(" ").filter(Boolean);
  if (!words.length) return { size: largest, lines: [] };
  const low = Math.min(smallest, largest);
  const at = (size: number) => {
    const own = (text: string) => measure(text, size);
    const lines = breakLines(words, width, own);
    return { size, lines, fits: lines.every((line) => own(line) <= width) };
  };
  for (let size = largest; size >= low; size--) {
    const found = at(size);
    if (!found.fits || found.lines.length > most) continue;
    const tighter = [size - 1, size - 2].filter((other) => other >= low).map(at);
    const best = tighter.find((other) => other.fits && other.lines.length < found.lines.length) ?? found;
    return { size: best.size, lines: best.lines };
  }
  return { size: low, lines: at(low).lines };
}

/** `OpenNGC, © 2023 Mattia Verga (CC BY-SA 4.0)` */
const nameWithLicense = (source: Source, note = "") =>
  source.license ? `${source.name} (${source.license.name}${note})` : source.name;

/** Voller Text mit Links für die Bildbeschreibung, eine Zeile je Quelle. Leer ohne Quellen. */
export function fullText(uses: Iterable<Use>): string {
  const all = [...uses];
  const rows = sourcesOf(all).map((id) => {
    const source: Source = SOURCES[id];
    const catalogs =
      id === "vizier"
        ? [...new Set(all.filter((use) => use.startsWith("vizier:")).map((use) => use.slice("vizier:".length)))]
            .toSorted()
            .map((catalog) => VIZIER_CATALOGS[catalog] ?? catalog)
        : [];
    const license = source.license?.url ? ` · Lizenz: ${source.license.url}` : "";
    return `${nameWithLicense(source, source.changed ? ", bearbeitet" : "")}${catalogs.length ? `: ${catalogs.join("; ")}` : ""} · ${source.url}${license}`;
  });
  return rows.length ? ["Datenquellen:", ...rows].join("\n") : "";
}

/** Abschnitt „Quellen“ der Einstellungen: Überschrift und je Quelle eine Zeile. */
export const SETTINGS_SOURCES: { label: string; lines: string[] }[] = (
  [
    ["Objektkatalog", ["seiza", "openngc", "vizier"]],
    ["Deutsche Namen", ["names"]],
    ["Entfernungen", ["simbad"]],
    ["Galaxien", ["nedlvs"]],
    ["Sternbildgrenzen", ["boundaries"]],
    ["Sternbildlinien", ["figures"]],
    ["Milchstraße", ["milkyway"]],
    ["Sterne", ["gaia", "hipparcos"]],
    ["Fotohimmel", ["dss2"]],
    ["Wetter", ["openmeteo"]],
    ["Karten", ["osm"]],
    ["Ortsnamen", ["geonames"]],
    ["Objekttexte", ["wikipedia"]],
    ["Schriften", ["fonts"]],
  ] as [string, SourceId[]][]
).map(([label, ids]) => ({ label, lines: ids.map((id) => nameWithLicense(SOURCES[id])) }));
