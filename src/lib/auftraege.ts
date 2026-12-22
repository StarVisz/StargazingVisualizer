// Aufträge in Worten: Zustände, laufende Schritte, Ergebnis einer ganzen Reihe. Reine Funktionen.

import { fileCount, integer } from "./format";
import type { JobEnd, JobKind, JobProgress, JobState, JobSummary, PlanPart, QueueEnd } from "./types";

export const KIND_LABELS: Record<JobKind, string> = {
  move: "Archivieren",
  copy: "Zurückholen",
  recycle: "Aufräumen",
  sort: "Aussortieren",
  import: "Vom Teleskop",
};

export const STATE_LABELS: Record<JobState, string> = {
  planned: "Noch nicht begonnen",
  comparing: "Unterbrochen",
  copying: "Unterbrochen",
  deleting: "Unterbrochen",
  moving: "Unterbrochen",
  done: "Fertig",
  paused: "Angehalten",
  conflict: "Wartet auf dich",
  cancelling: "Abbrechen nicht fertig",
  cancelled: "Abgebrochen",
};

/** Was ein laufender Auftrag gerade tut. */
export const PHASE_LABELS: Record<JobState, string> = {
  planned: "Startet",
  comparing: "Vergleicht gleichnamige Dateien",
  copying: "Kopiert und liest zur Prüfung zurück",
  deleting: "Löscht geprüfte Quellen",
  moving: "Verschiebt",
  done: "Fertig",
  paused: "Angehalten",
  conflict: "Wartet auf dich",
  cancelling: "Bricht ab und räumt auf",
  cancelled: "Abgebrochen",
};

/** Fertiger Anteil des laufenden Auftrags, 0 bis 1. */
export function share(progress: JobProgress | null): number {
  if (!progress) return 0;
  if (progress.bytesTotal > 0) return Math.min(1, progress.bytesDone / progress.bytesTotal);
  return progress.filesTotal > 0 ? Math.min(1, progress.filesDone / progress.filesTotal) : 0;
}

/**
 * Verwerfen geht nur, solange nichts gelöscht ist und die Löschphase nicht begonnen hat. Aussortieren und Import löschen
 * nie etwas: Dort legt Verwerfen alles zurück bzw. behält das Geprüfte.
 */
export function canDiscard(job: JobSummary): boolean {
  if (job.state === "cancelling") return false;
  if (job.kind === "move" || job.kind === "recycle") return !job.deletionStarted && job.state !== "deleting";
  return true;
}

/** Rückgängig machen lässt sich ein fertiges Aussortieren, das noch niemand rückgängig gemacht hat. */
export const canUndo = (job: JobSummary): boolean =>
  job.kind === "sort" && job.state === "done" && job.doneFiles > 0 && job.undoneBy === null;

/** Was „Abbrechen“ beim laufenden Auftrag bedeutet. */
export function cancelText(progress: JobProgress): string {
  const now =
    progress.kind === "recycle"
      ? "Das Aufräumen hört sofort auf. Was schon im Papierkorb liegt, bleibt dort und lässt sich wiederherstellen, der Rest bleibt, wo er ist."
      : progress.kind === "import"
        ? "Was schon geholt und geprüft ist, bleibt. Eine halbe Kopie wird entfernt."
        : progress.kind === "sort"
          ? "Alle Aufnahmen kommen zurück an ihren alten Platz."
          : progress.state === "deleting"
            ? "Das Löschen hört sofort auf. Was schon gelöscht ist, liegt geprüft am Ziel, der Rest liegt danach an Quelle und Ziel."
            : "Die bisherigen Kopien werden wieder entfernt, die Quelle bleibt vollständig.";
  const left = progress.queued - progress.position;
  if (left <= 0) return now;
  return `${now} ${left === 1 ? "Der übrige Auftrag beginnt" : `Die übrigen ${integer(left)} Aufträge beginnen`} nicht.`;
}

const START_LABELS: Record<JobKind, string> = {
  move: "Archivieren starten",
  copy: "Zurückholen starten",
  recycle: "In den Papierkorb legen",
  sort: "Verschieben",
  import: "Holen",
};

/**
 * Worum es in einem Plan geht. Gemischt sind nur zwei: Archivieren, bei dem Aussortierte in den Papierkorb gehen, und
 * Holen, bei dem ältere Aufnahmen aus dem Archiv dazukommen. Die Reihenfolge der Teile sagt darüber nichts.
 */
function mainPart(parts: readonly PlanPart[]): PlanPart {
  return parts.find((part) => part.kind === "import") ?? parts.find((part) => part.kind === "move") ?? parts[0]!;
}

export const startLabel = (parts: readonly PlanPart[]): string => START_LABELS[mainPart(parts).kind];

/** Überschrift eines Plans: bei einem Projekt der Titel des Auftrags, sonst die Zahl. */
export function planHeading(parts: readonly PlanPart[]): string {
  const main = mainPart(parts);
  const projects = new Set(parts.map((part) => part.projectId ?? part.title)).size;
  if (projects === 1) return main.title;
  if (main.kind === "move") return `${integer(projects)} Projekte archivieren`;
  if (main.kind === "import") return `${integer(projects)} Objekte vom Teleskop holen`;
  return jobs(parts.length);
}

const jobs = (count: number) => (count === 1 ? "1 Auftrag" : `${integer(count)} Aufträge`);

/** `2 Dateien wurden ausgelassen: Geist (2).`, leer, wenn alles mitkam. */
function leftText(results: readonly JobEnd[]): string {
  const jobs = results.filter((job) => job.left > 0);
  if (!jobs.length) return "";
  const total = jobs.reduce((sum, job) => sum + job.left, 0);
  const names = jobs.slice(0, 3).map((job) => `${job.title.split(": ")[0] || "Auftrag"} (${integer(job.left)})`);
  const more = jobs.length - names.length;
  const rest = more === 0 ? "" : more === 1 ? " und 1 weiterer" : ` und ${integer(more)} weitere`;
  return `${fileCount(total)} ${total === 1 ? "wurde" : "wurden"} ausgelassen: ${names.join(", ")}${rest}.`;
}

/**
 * Meldung am Ende einer Reihe. `fine`: nichts, worum sich der Nutzer kümmern muss. `left`: Es blieben Dateien zurück, die
 * Liste im Verlauf nennt sie. Wer danach das Seestar leert, verlöre sie sonst.
 */
export function queueMessage(end: QueueEnd): { text: string; fine: boolean; left: boolean } {
  const { results, waiting } = end;
  const skipped = leftText(results);
  const left = skipped !== "";
  const result = (text: string, fine: boolean) => ({ text: text.trim(), fine: fine && !left, left });
  const withSkipped = (text: string, fine: boolean) => result(`${text} ${skipped}`, fine);
  const problems = results.filter((job) => job.error || job.warning || (job.state !== "done" && job.state !== "cancelled"));
  const rest = waiting > 0 ? ` ${waiting === 1 ? "1 weiterer wartet" : `${integer(waiting)} weitere warten`} noch.` : "";
  const single = results[0];
  if (results.length === 1 && single) {
    const text = [single.error ?? single.message, single.warning].filter(Boolean).join(" ");
    // Nur die Meldung eines fertigen Auftrags zählt Ausgelassenes schon auf.
    const told = single.state === "done" && !single.error && Boolean(single.message);
    return (told ? result : withSkipped)(text + rest, problems.length === 0 && waiting === 0);
  }
  if (!results.length) return result(waiting ? `${jobs(waiting)} ${waiting === 1 ? "wartet" : "warten"} noch.` : "", waiting === 0);
  const done = results.filter((job) => job.state === "done").length;
  if (problems.length === 0) {
    const cancelled = results.length - done;
    if (cancelled === 0) return withSkipped(`${jobs(done)} fertig.`, true);
    if (done === 0) return withSkipped(`${jobs(cancelled)} verworfen.`, true);
    // Bricht der Nutzer ab, endet die Reihe mit diesem Auftrag. Seine Meldung sagt, was davon schon passiert ist.
    const last = results.at(-1)!;
    return last.state === "cancelled"
      ? withSkipped(`${last.message ?? "Abgebrochen."} ${jobs(done)} davor fertig.`, true)
      : withSkipped(`${jobs(done)} fertig, ${integer(cancelled)} abgebrochen.`, true);
  }
  const first = problems[0]!;
  const reason = first.error ?? first.warning ?? first.message ?? "";
  const open = problems.length === 1 ? "1 braucht dich" : `${integer(problems.length)} brauchen dich`;
  return withSkipped(`${jobs(done)} fertig, ${open} (Bereich Speicher). ${reason}${rest}`, false);
}
