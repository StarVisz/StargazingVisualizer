import { describe, expect, it } from "vitest";
import { removalText } from "./einstellungen";
import type { RemovalImpact } from "./types";

const impact = (change: Partial<RemovalImpact> = {}): RemovalImpact => ({
  projects: 0,
  titles: 0,
  notes: 0,
  pinnedImages: 0,
  statuses: 0,
  images: 0,
  lights: 0,
  ...change,
});

describe("removalText", () => {
  it("nennt, was verschwindet, was bleibt und was die App sich merkt", () => {
    expect(removalText(impact({ projects: 41, images: 437, lights: 17_934, statuses: 41, notes: 2 }))).toBe(
      "41 Projekte mit 437 Bildern und 17.934 Einzelaufnahmen verschwinden aus der App. " +
        "Deine Dateien bleiben auf der Platte, wie sie sind. " +
        "Die App merkt sich deine Angaben (2 Notizen, Status von 41 Projekten). " +
        "Fügst du den Ordner wieder hinzu, auch auf einem anderen Laufwerk, sind sie wieder da.",
    );
  });

  it("verspricht kein Merken, wenn es nichts zu merken gibt", () => {
    expect(removalText(impact({ projects: 1, images: 1, lights: 1 }))).toBe(
      "1 Projekt mit 1 Bild und 1 Einzelaufnahme verschwindet aus der App. Deine Dateien bleiben auf der Platte, wie sie sind.",
    );
  });

  it("beruhigt beim Archiv, wenn alle Projekte bleiben", () => {
    expect(removalText(impact({ lights: 5320 }))).toBe(
      "Aus der App verschwinden 5.320 Einzelaufnahmen, aber kein Projekt. Deine Dateien bleiben auf der Platte, wie sie sind.",
    );
    expect(removalText(impact({ images: 1 }))).toContain("Aus der App verschwindet 1 Bild, aber kein Projekt.");
    expect(removalText(impact())).toBe("Kein Projekt verschwindet. Deine Dateien bleiben auf der Platte, wie sie sind.");
  });

  it("merkt sich festgelegte Hauptbilder auch aus Projekten, die bleiben", () => {
    expect(removalText(impact({ images: 12, pinnedImages: 1 }))).toBe(
      "Aus der App verschwinden 12 Bilder, aber kein Projekt. Deine Dateien bleiben auf der Platte, wie sie sind. " +
        "Die App merkt sich deine Angaben (1 festgelegtes Hauptbild). " +
        "Fügst du den Ordner wieder hinzu, auch auf einem anderen Laufwerk, sind sie wieder da.",
    );
  });
});
