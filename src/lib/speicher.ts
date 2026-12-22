// Belegung und Angebote im Bereich „Speicher“. Reine Funktionen.

import type { ArchiveOffer, CleanupKind, CleanupOffer, FolderKind, LocationRow, RootStatus, StorageOverview } from "./types";

type StorageProject = StorageOverview["projects"][number];

/** Laufwerk eines Pfades, z. B. `E:` */
export const driveOf = (path: string): string => path.slice(0, 2).toUpperCase();

/** Belegter Platz eines Projekts auf einem Laufwerk, `null`: auf allen. */
export const bytesOn = (project: StorageProject, drive: string | null): number =>
  project.locations
    .filter((location) => drive === null || driveOf(location.path) === drive)
    .reduce((sum, location) => sum + location.sizeBytes, 0);

/** Wofür der Platz in einem Projektordner draufgeht. */
export const PARTS: readonly { label: string; color: string; kinds: readonly FolderKind[] }[] = [
  { label: "Einzelaufnahmen", color: "#d2ae6d", kinds: ["lights"] },
  { label: "Aussortiert", color: "#e08a73", kinds: ["rejected"] },
  { label: "Original-Stacks und process", color: "#8fa6c4", kinds: ["process"] },
  { label: "Bilder", color: "#d8d0c0", kinds: ["root", "other"] },
  { label: "Ältere Fassungen", color: "#6f7f78", kinds: ["old"] },
  { label: "Skriptausgaben, Kalibrierung", color: "#7d6a86", kinds: ["output", "calibration"] },
];

export interface Part {
  label: string;
  color: string;
  bytes: number;
  lights: boolean;
}

/** Anteile eines Ordners, ohne leere. */
export function partsOf(location: LocationRow): Part[] {
  return PARTS.map(({ label, color, kinds }) => ({
    label,
    color,
    bytes: location.folders
      .filter((folder) => kinds.includes(folder.kind))
      .reduce((sum, folder) => sum + folder.sizeBytes, 0),
    lights: kinds.includes("lights"),
  })).filter((part) => part.bytes > 0);
}

/** Platz, den Archivieren an der Quelle frei macht, samt Aussortierten daneben. */
export const offerBytes = (offer: ArchiveOffer): number => offer.bytes + (offer.rejected?.bytes ?? 0);

/** Aussortierte Aufnahmen in einer Auswahl von Angeboten, `null`, wenn es keine gibt. */
export function rejectedIn(offers: readonly ArchiveOffer[]): { files: number; bytes: number } | null {
  let files = 0;
  let bytes = 0;
  for (const offer of offers) {
    const part = offer.onlyRejected ? offer : offer.rejected;
    files += part?.files ?? 0;
    bytes += part?.bytes ?? 0;
  }
  return files > 0 ? { files, bytes } : null;
}

/** Laufwerk eines Aufräum-Angebots aus seinem Schlüssel (`siril:d:\…`). */
export const cleanupDrive = (offer: CleanupOffer): string => `${(offer.key.split(":")[1] ?? "").toUpperCase()}:`;

export const CLEANUP_LABELS: Record<CleanupKind, string> = {
  sirilIntermediates: "Siril-Zwischendateien",
  duplicateStack: "Doppelte Original-Stacks",
  duplicateLights: "Doppelte Einzelaufnahmen",
};

const COUNTED: Record<CleanupKind, [string, string]> = {
  sirilIntermediates: ["Ordner mit Siril-Zwischendateien", "Ordner mit Siril-Zwischendateien"],
  duplicateStack: ["doppelter Original-Stack", "doppelte Original-Stacks"],
  duplicateLights: ["doppelter Ordner mit Einzelaufnahmen", "doppelte Ordner mit Einzelaufnahmen"],
};

/** `12 doppelte Original-Stacks`, bei gemischten Angeboten `14 Posten zum Aufräumen` */
export function cleanupTitle(offers: readonly CleanupOffer[]): string {
  const kinds = new Set(offers.map((offer) => offer.kind));
  const only = kinds.size === 1 ? offers[0]?.kind : undefined;
  if (!only) return `${offers.length} Posten zum Aufräumen`;
  return `${offers.length} ${COUNTED[only][offers.length === 1 ? 0 : 1]}`;
}

/** Rolle eines Laufwerks laut Einstellungen, z. B. `Bibliothek` oder `Bibliothek und Archiv`. */
export function driveRole(drive: string, roots: readonly RootStatus[]): string {
  const roles = new Set(roots.filter((root) => driveOf(root.path) === drive).map((root) => root.role));
  return [roles.has("library") ? "Bibliothek" : null, roles.has("archive") ? "Archiv" : null].filter(Boolean).join(" und ");
}
