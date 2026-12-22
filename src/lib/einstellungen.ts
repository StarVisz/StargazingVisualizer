// Texte der Einstellungen. Reine Funktionen.

import { integer } from "./format";
import type { RemovalImpact } from "./types";

const count = (value: number, one: string, many: string) => (value === 1 ? `1 ${one}` : `${integer(value)} ${many}`);

/** Rückfrage vor dem Entfernen eines Ordners: was aus der App verschwindet und was sie sich merkt. */
export function removalText(impact: RemovalImpact): string {
  const files = "Deine Dateien bleiben auf der Platte, wie sie sind.";
  const contents = (images: string) =>
    [
      impact.images ? count(impact.images, "Bild", images) : null,
      impact.lights ? count(impact.lights, "Einzelaufnahme", "Einzelaufnahmen") : null,
    ]
      .filter(Boolean)
      .join(" und ");

  const kept = [
    impact.notes ? count(impact.notes, "Notiz", "Notizen") : null,
    impact.titles ? count(impact.titles, "eigener Name", "eigene Namen") : null,
    impact.pinnedImages ? count(impact.pinnedImages, "festgelegtes Hauptbild", "festgelegte Hauptbilder") : null,
    impact.statuses ? `Status von ${count(impact.statuses, "Projekt", "Projekten")}` : null,
  ].filter(Boolean);
  const memory = kept.length
    ? ` Die App merkt sich deine Angaben (${kept.join(", ")}). Fügst du den Ordner wieder hinzu, auch auf einem anderen Laufwerk, sind sie wieder da.`
    : "";

  if (impact.projects === 0) {
    const gone = contents("Bilder");
    const verb = impact.images + impact.lights === 1 ? "verschwindet" : "verschwinden";
    return `${gone ? `Aus der App ${verb} ${gone}, aber kein Projekt.` : "Kein Projekt verschwindet."} ${files}${memory}`;
  }
  const inside = contents("Bildern");
  const projects = count(impact.projects, "Projekt", "Projekte");
  const verb = impact.projects === 1 ? "verschwindet" : "verschwinden";
  return `${projects}${inside ? ` mit ${inside}` : ""} ${verb} aus der App. ${files}${memory}`;
}
