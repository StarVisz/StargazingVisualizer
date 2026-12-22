const zahl = (value: number, digits: number) =>
  value.toLocaleString("de-DE", { minimumFractionDigits: digits, maximumFractionDigits: digits });

/** `7 h 2 min`, `45 min`, `30 s` */
export function duration(seconds: number): string {
  const minutes = Math.round(seconds / 60);
  if (seconds < 60) return `${Math.round(seconds)} s`;
  if (minutes < 60) return `${minutes} min`;
  const rest = minutes % 60;
  return rest ? `${Math.floor(minutes / 60)} h ${rest} min` : `${minutes / 60} h`;
}

/** `100,7` */
export const hours = (seconds: number) => zahl(seconds / 3600, 1);

export const integer = (value: number) => Math.round(value).toLocaleString("de-DE");

/** `1 Aufnahme`, `1.204 Aufnahmen` */
export const frameCount = (count: number) => (count === 1 ? "1 Aufnahme" : `${integer(count)} Aufnahmen`);

/** `1 Datei`, `1.204 Dateien` */
export const fileCount = (count: number) => (count === 1 ? "1 Datei" : `${integer(count)} Dateien`);

/** `18,6 GB`, `412 MB` (1 GB = 1024³ Bytes wie im Explorer) */
export function bytes(value: number): string {
  const units = ["Bytes", "KB", "MB", "GB", "TB"];
  let size = value;
  let unit = 0;
  while (size >= 1000 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  return `${zahl(size, unit >= 3 && size < 100 ? 1 : 0)} ${units[unit]}`;
}

/** Fortschritt beim Laden, immer in derselben Einheit, damit die Zahl nicht springt */
export const megabytes = (value: number) => `${integer(value / 1e6)} MB`;

/** `≈ 7,5 Tsd. Lj`, `≈ 2,4 Mio. Lj`, `440 Lj` */
export function distance(lightYears: number): string {
  const rounded = Number(lightYears.toPrecision(2));
  if (rounded >= 1e9) return `≈ ${zahl(rounded / 1e9, rounded < 1e10 ? 1 : 0)} Mrd. Lj`;
  if (rounded >= 1e6) return `≈ ${zahl(rounded / 1e6, rounded < 1e7 ? 1 : 0)} Mio. Lj`;
  if (rounded >= 1e4) return `≈ ${zahl(rounded / 1e3, 0)} Tsd. Lj`;
  if (rounded >= 1e3) return `≈ ${zahl(rounded / 1e3, 1)} Tsd. Lj`;
  return `≈ ${zahl(rounded, 0)} Lj`;
}

export const magnitude = (value: number) => `${zahl(value, 1)} mag`;

/** Winkelgröße aus Bogenminuten: `3,0° × 1,2°`, `18′ × 12′`, `45″` */
export function angularSize([major, minor]: [number, number]): string {
  const one = (value: number, unit: "grad" | "minuten" | "sekunden") =>
    unit === "grad"
      ? `${zahl(value / 60, 1)}°`
      : unit === "minuten"
        ? `${zahl(value, value < 10 ? 1 : 0)}′`
        : `${zahl(value * 60, 0)}″`;
  const unit = major >= 90 ? "grad" : major >= 1 ? "minuten" : "sekunden";
  return Math.abs(major - minor) < 0.02 * major ? one(major, unit) : `${one(major, unit)} × ${one(minor, unit)}`;
}

const asDate = (night: string) => new Date(`${night}T12:00:00`);

/** `5. Dezember 2026` */
export const longDate = (night: string) =>
  asDate(night).toLocaleDateString("de-DE", { day: "numeric", month: "long", year: "numeric" });

/** `5. Dez. 2026` */
export const shortDate = (night: string) =>
  asDate(night).toLocaleDateString("de-DE", { day: "numeric", month: "short", year: "numeric" });

/** `5./6. Dez. 2026`: Eine Nacht reicht über Mitternacht. */
export function nightLabel(night: string): string {
  const start = asDate(night);
  const end = new Date(start);
  end.setDate(end.getDate() + 1);
  const sameMonth = start.getMonth() === end.getMonth();
  const first = sameMonth
    ? `${start.getDate()}.`
    : start.toLocaleDateString("de-DE", { day: "numeric", month: "short" });
  return `${first}/${end.toLocaleDateString("de-DE", { day: "numeric", month: "short", year: "numeric" })}`;
}

/** `2026-12` wird zu `Dez.` bzw. `Dez. 2026` */
export const monthLabel = (period: string, withYear = false) =>
  new Date(`${period}-15T12:00:00`).toLocaleDateString("de-DE", {
    month: "short",
    ...(withYear ? { year: "numeric" } : {}),
  });

/** Filter aus dem Dateikopf in Klartext. */
export function filterLabel(filter: string): string {
  switch (filter.toUpperCase()) {
    case "LP":
      return "Dualband (Hα + OIII)";
    case "IRCUT":
      return "Breitband";
    case "ASTRO":
      return "Astro-Filter";
    case "":
      return "ohne Filterangabe";
    default:
      return filter;
  }
}

export const filterShort = (filter: string) =>
  ({ LP: "Dualband", IRCUT: "Breitband", ASTRO: "Astro", "DUO-BAND": "Dualband", "DUAL-BAND": "Dualband" })[filter.toUpperCase()] ?? (filter || "ohne Angabe");
