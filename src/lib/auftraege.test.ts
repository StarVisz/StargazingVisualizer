import { describe, expect, it } from "vitest";
import { canDiscard, canUndo, cancelText, planHeading, queueMessage, share, startLabel } from "./auftraege";
import type { JobEnd, JobProgress, JobSummary, PlanPart } from "./types";

const end = (change: Partial<JobEnd> = {}): JobEnd => ({
  id: 1,
  kind: "move",
  projectId: 1,
  title: "Nebel: Einzelaufnahmen archivieren",
  state: "done",
  message: "Fertig: 12 Dateien verschoben.",
  error: null,
  warning: null,
  left: 0,
  ...change,
});

const job = (change: Partial<JobSummary>): JobSummary => ({
  id: 1,
  kind: "move",
  projectId: 1,
  title: "Nebel: Einzelaufnahmen archivieren",
  sourceVolume: "",
  sourceDir: "",
  targetVolume: null,
  targetDir: null,
  writeManifest: true,
  state: "paused",
  message: null,
  createdMs: 0,
  updatedMs: 0,
  finishedMs: null,
  files: 10,
  bytes: 100,
  doneFiles: 0,
  doneBytes: 0,
  openFiles: 0,
  deletionStarted: false,
  undoOf: null,
  undoneBy: null,
  ...change,
});

describe("queueMessage", () => {
  it("zeigt bei einem Auftrag seine eigene Meldung", () => {
    expect(queueMessage({ results: [end()], waiting: 0 })).toEqual({
      text: "Fertig: 12 Dateien verschoben.",
      fine: true,
      left: false,
    });
    const warned = queueMessage({ results: [end({ warning: "Nicht verknüpft." })], waiting: 0 });
    expect(warned).toEqual({ text: "Fertig: 12 Dateien verschoben. Nicht verknüpft.", fine: false, left: false });
  });

  it("fasst eine fertige Reihe zusammen", () => {
    expect(queueMessage({ results: [end(), end(), end()], waiting: 0 })).toEqual({
      text: "3 Aufträge fertig.",
      fine: true,
      left: false,
    });
  });

  it("sagt nach dem Abbrechen, was schon passiert und was davor fertig ist", () => {
    const message = "Abgebrochen. 3 Dateien liegen schon im Papierkorb.";
    const { text, fine } = queueMessage({ results: [end(), end({ state: "cancelled", message })], waiting: 0 });
    expect(text).toBe("Abgebrochen. 3 Dateien liegen schon im Papierkorb. 1 Auftrag davor fertig.");
    expect(fine).toBe(true);
  });

  it("meldet keinen Abbruch, wenn nur ein alter zu Ende ging oder Wartendes verworfen wurde", () => {
    const cancelled = end({ state: "cancelled", message: "Verworfen, bevor etwas passiert ist." });
    expect(queueMessage({ results: [cancelled, end()], waiting: 0 }).text).toBe("1 Auftrag fertig, 1 abgebrochen.");
    expect(queueMessage({ results: [cancelled, cancelled], waiting: 0 }).text).toBe("2 Aufträge verworfen.");
  });

  it("nennt den Grund, wenn einer anhält, und wie viele noch warten", () => {
    const stopped = end({ state: "paused", message: "Die Platte voll." });
    expect(queueMessage({ results: [end(), end(), stopped], waiting: 4 })).toEqual({
      text: "2 Aufträge fertig, 1 braucht dich (Bereich Speicher). Die Platte voll. 4 weitere warten noch.",
      fine: false,
      left: false,
    });
    expect(queueMessage({ results: [stopped], waiting: 1 }).text).toBe("Die Platte voll. 1 weiterer wartet noch.");
  });

  it("verschweigt nie, was ausgelassen wurde", () => {
    const geist = end({ kind: "import", title: "Geist: 5 Aufnahmen vom Seestar", left: 2 });
    const rosette = end({ kind: "import", title: "Rosettennebel: 9 Aufnahmen vom Seestar", left: 1 });
    expect(queueMessage({ results: [geist, end(), rosette], waiting: 0 })).toEqual({
      text: "3 Aufträge fertig. 3 Dateien wurden ausgelassen: Geist (2), Rosettennebel (1).",
      fine: false,
      left: true,
    });
    expect(queueMessage({ results: [end(), rosette], waiting: 0 }).text).toBe(
      "2 Aufträge fertig. 1 Datei wurde ausgelassen: Rosettennebel (1).",
    );
    const many = ["A", "B", "C", "D", "E"].map((name) => end({ title: `${name}: holen`, left: 1 }));
    expect(queueMessage({ results: many, waiting: 0 }).text).toContain("A (1), B (1), C (1) und 2 weitere.");

    // Ein einzelner Auftrag nennt es in seiner eigenen Meldung, aber auch die darf nicht als erledigt gelten.
    const single = queueMessage({ results: [end({ left: 1, message: "Fertig. 1 Datei wurde nicht kopiert." })], waiting: 0 });
    expect(single).toEqual({ text: "Fertig. 1 Datei wurde nicht kopiert.", fine: false, left: true });
    // Bricht er ab oder hält er an, sagt seine Meldung nichts dazu.
    const aborted = end({ kind: "import", title: "Geist: holen", state: "cancelled", message: "Abgebrochen.", left: 2 });
    expect(queueMessage({ results: [aborted], waiting: 0 })).toEqual({
      text: "Abgebrochen. 2 Dateien wurden ausgelassen: Geist (2).",
      fine: false,
      left: true,
    });
    const stopped = end({ state: "paused", message: "Platte voll." });
    expect(queueMessage({ results: [geist, stopped], waiting: 0 }).text).toBe(
      "1 Auftrag fertig, 1 braucht dich (Bereich Speicher). Platte voll. 2 Dateien wurden ausgelassen: Geist (2).",
    );
  });

  it("schweigt, wenn gar kein Auftrag drankam, und zählt sonst die wartenden", () => {
    expect(queueMessage({ results: [], waiting: 0 })).toEqual({ text: "", fine: true, left: false });
    expect(queueMessage({ results: [], waiting: 2 })).toEqual({ text: "2 Aufträge warten noch.", fine: false, left: false });
  });

  it("meldet Konflikte und Fehler einer Reihe", () => {
    const end2 = queueMessage({ results: [end({ state: "conflict", message: "Andere Datei." }), end({ state: null, error: "Kaputt" })], waiting: 0 });
    expect(end2.text).toBe("0 Aufträge fertig, 2 brauchen dich (Bereich Speicher). Andere Datei.");
    expect(end2.fine).toBe(false);
  });
});

describe("Auftrag verwerfen und rückgängig machen", () => {
  it("verwirft Archivieren nur vor dem Löschen", () => {
    expect(canDiscard(job({}))).toBe(true);
    expect(canDiscard(job({ doneFiles: 3, deletionStarted: true }))).toBe(false);
    // Absturz vor der ersten gelöschten Datei: Fertig ist noch keine, begonnen hat es trotzdem.
    expect(canDiscard(job({ deletionStarted: true }))).toBe(false);
    expect(canDiscard(job({ kind: "recycle", deletionStarted: true }))).toBe(false);
    expect(canDiscard(job({ state: "deleting" }))).toBe(false);
    expect(canDiscard(job({ state: "cancelling" }))).toBe(false);
  });

  it("verwirft Aussortieren und Import jederzeit, dort geht nichts verloren", () => {
    expect(canDiscard(job({ kind: "sort", doneFiles: 3 }))).toBe(true);
    expect(canDiscard(job({ kind: "import", doneFiles: 3 }))).toBe(true);
  });

  it("macht nur fertiges Aussortieren rückgängig, und nur einmal", () => {
    expect(canUndo(job({ kind: "sort", state: "done", doneFiles: 3 }))).toBe(true);
    expect(canUndo(job({ kind: "sort", state: "done", doneFiles: 3, undoneBy: 9 }))).toBe(false);
    expect(canUndo(job({ kind: "sort", state: "paused", doneFiles: 3 }))).toBe(false);
    expect(canUndo(job({ kind: "move", state: "done", doneFiles: 3 }))).toBe(false);
  });
});

describe("Plan mit mehreren Aufträgen", () => {
  const part = (change: Partial<PlanPart>): PlanPart => ({
    kind: "move",
    projectId: 1,
    title: "Nebel: Einzelaufnahmen archivieren",
    source: "",
    target: null,
    files: 1,
    totalBytes: 1,
    copyBytes: 1,
    freeBytes: null,
    existing: 0,
    problems: [],
    notes: [],
    seconds: 1,
    ...change,
  });
  const bin = part({ kind: "recycle", projectId: 2, title: "Galaxie: Aussortierte in den Papierkorb" });

  it("richtet Knopf und Überschrift nach dem Archivieren, egal was zuerst kommt", () => {
    expect(startLabel([bin, part({})])).toBe("Archivieren starten");
    expect(planHeading([bin, part({})])).toBe("2 Projekte archivieren");
    expect(planHeading([part({}), { ...bin, projectId: 1 }])).toBe("Nebel: Einzelaufnahmen archivieren");
  });

  it("nennt Papierkorb und Seestar, wenn es darum geht", () => {
    expect(startLabel([bin])).toBe("In den Papierkorb legen");
    expect(planHeading([bin, { ...bin, projectId: 3 }])).toBe("2 Aufträge");
    const restore = part({ kind: "copy" });
    expect(startLabel([restore, part({ kind: "import" })])).toBe("Holen");
    expect(planHeading([part({ kind: "import", projectId: null, title: "Neu" }), restore])).toBe("2 Objekte vom Teleskop holen");
  });
});

const progress = (change: Partial<JobProgress>): JobProgress => ({
  job: 1,
  state: "copying",
  filesDone: 0,
  filesTotal: 0,
  bytesDone: 0,
  bytesTotal: 0,
  current: null,
  kind: "move",
  title: "Nebel: Einzelaufnahmen archivieren",
  position: 1,
  queued: 1,
  ...change,
});

describe("cancelText", () => {
  it("sagt je Auftragsart, was bleibt, und was mit dem Rest der Reihe passiert", () => {
    expect(cancelText(progress({}))).toBe("Die bisherigen Kopien werden wieder entfernt, die Quelle bleibt vollständig.");
    expect(cancelText(progress({ state: "deleting" }))).toContain("liegt geprüft am Ziel");
    expect(cancelText(progress({ kind: "import", position: 2, queued: 3 }))).toBe(
      "Was schon geholt und geprüft ist, bleibt. Eine halbe Kopie wird entfernt. Der übrige Auftrag beginnt nicht.",
    );
    expect(cancelText(progress({ kind: "sort", queued: 4 }))).toContain("Die übrigen 3 Aufträge beginnen nicht.");
  });
});

describe("share", () => {
  it("rechnet mit Bytes, beim Umbenennen mit Dateien", () => {
    expect(share(null)).toBe(0);
    expect(share(progress({ bytesDone: 50, bytesTotal: 200 }))).toBe(0.25);
    expect(share(progress({ filesDone: 3, filesTotal: 4 }))).toBe(0.75);
    expect(share(progress({ bytesDone: 300, bytesTotal: 200 }))).toBe(1);
  });
});
