import { describe, expect, it } from "vitest";
import { bytesOn, cleanupDrive, cleanupTitle, driveOf, driveRole, offerBytes, partsOf, rejectedIn } from "./speicher";
import type { ArchiveOffer, CleanupOffer, FolderKind, LocationRow, RootStatus } from "./types";

const location = (path: string, folders: [FolderKind, number][]): LocationRow => ({
  id: 1,
  path,
  role: "library",
  linkSource: "library",
  available: true,
  online: true,
  sizeBytes: folders.reduce((sum, [, size]) => sum + size, 0),
  folders: folders.map(([kind, sizeBytes]) => ({ relPath: kind, kind, sizeBytes, fileCount: 1 })),
});

const offer = (change: Partial<ArchiveOffer>): ArchiveOffer => ({
  projectId: 1,
  lightSetId: 1,
  source: "E:\\Astro\\Nebel\\lights",
  target: "D:\\Archiv\\Nebel\\lights",
  files: 10,
  bytes: 1000,
  existingAtTarget: 0,
  rejected: null,
  onlyRejected: false,
  ...change,
});

const cleanup = (key: string, kind: CleanupOffer["kind"]): CleanupOffer => ({
  key,
  kind,
  projectId: 1,
  title: "",
  detail: "",
  files: 1,
  bytes: 1,
});

describe("Belegung", () => {
  it("zählt je Laufwerk", () => {
    const project = {
      id: 1,
      name: "Nebel",
      lights: "both" as const,
      sizeBytes: 330,
      locations: [location("E:\\Astro\\Nebel", [["lights", 300]]), location("d:\\Archiv\\Nebel", [["lights", 30]])],
    };
    expect(bytesOn(project, "E:")).toBe(300);
    expect(bytesOn(project, "D:")).toBe(30);
    expect(bytesOn(project, null)).toBe(330);
    expect(driveOf("d:\\Archiv")).toBe("D:");
  });

  it("fasst Ordnerarten zusammen und lässt leere weg", () => {
    const folders: [FolderKind, number][] = [["root", 5], ["lights", 300], ["other", 7], ["rejected", 9], ["old", 0]];
    expect(partsOf(location("E:\\Astro\\Nebel", folders)).map(({ label, bytes, lights }) => [label, bytes, lights])).toEqual([
      ["Einzelaufnahmen", 300, true],
      ["Aussortiert", 9, false],
      ["Bilder", 12, false],
    ]);
  });

  it("nennt die Rolle eines Laufwerks", () => {
    const root = (path: string, role: RootStatus["role"]): RootStatus => ({ id: 1, path, role, online: true, volumeGuid: null });
    const roots = [root("E:\\Astro", "library"), root("D:\\Archiv", "archive"), root("D:\\Alt", "library")];
    expect(driveRole("E:", roots)).toBe("Bibliothek");
    expect(driveRole("D:", roots)).toBe("Bibliothek und Archiv");
    expect(driveRole("C:", roots)).toBe("");
  });
});

describe("Angebote", () => {
  const rejected = { lightSetId: 2, source: "", target: "", files: 4, bytes: 70 };

  it("rechnet Aussortierte mit", () => {
    expect(offerBytes(offer({ rejected }))).toBe(1070);
    const chosen = [offer({ rejected }), offer({}), offer({ onlyRejected: true, files: 3, bytes: 50 })];
    expect(rejectedIn(chosen)).toEqual({ files: 7, bytes: 120 });
    expect(rejectedIn([offer({})])).toBeNull();
  });

  it("benennt Aufräum-Posten", () => {
    const stack = cleanup("stack:e:\\x", "duplicateStack");
    expect(cleanupTitle([stack])).toBe("1 doppelter Original-Stack");
    expect(cleanupTitle([stack, stack])).toBe("2 doppelte Original-Stacks");
    expect(cleanupTitle([stack, cleanup("siril:d:\\x", "sirilIntermediates")])).toBe("2 Posten zum Aufräumen");
    expect(cleanupDrive(cleanup("siril:d:\\x", "sirilIntermediates"))).toBe("D:");
  });
});
