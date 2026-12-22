// Auswahl beim Holen vom Seestar: was nach einem erneuten Lesen weiter gilt und was geholt wird. Reine Funktionen.

import { frameCount } from "./format";
import type { ImportChoice, ImportGroup, ImportTarget } from "./types";

/** Was für eine Gruppe gewählt ist. */
export interface Choice {
  picked: boolean;
  target: ImportTarget;
  /** Das Ziel hat der Nutzer gewählt, nicht die App vorgeschlagen. */
  chosen: boolean;
  /** Früher gelöschte mitholen */
  gone: boolean;
  /** Ältere aus dem Archiv dazuholen */
  restore: boolean;
  /** Beim letzten Lesen gab es neue Aufnahmen. */
  fresh: boolean;
}

export const sameTarget = (a: ImportTarget, b: ImportTarget): boolean =>
  a.kind === "project"
    ? b.kind === "project" && a.projectId === b.projectId
    : b.kind === "newFolder" && a.folder.toLowerCase() === b.folder.toLowerCase();

export const targetRequest = (target: ImportTarget): ImportChoice["target"] =>
  target.kind === "project" ? { projectId: target.projectId } : { folder: target.folder };

/**
 * Auswahl nach dem Lesen. Was der Nutzer gewählt hat, bleibt, denn die App liest auch von selbst neu. `checked` ist sein
 * Ziel, frisch geprüft, `null`, wenn es nicht mehr geht. Dann gilt wieder der Vorschlag.
 */
export function nextChoice(group: ImportGroup, before?: Choice, checked?: ImportTarget | null): Choice {
  const fresh = group.newCount > 0;
  const own = before?.chosen ? (checked ?? null) : null;
  const target = own ?? group.target;
  // Geholtes ist nicht mehr „gelöscht“. Bliebe das Häkchen, wäre eine leere Gruppe gewählt, die niemand mehr sieht.
  const gone = group.goneCount > 0 && (before?.gone ?? false);
  return {
    picked: fresh ? !before?.fresh || before.picked : gone && before!.picked,
    target,
    chosen: own !== null,
    gone,
    restore:
      before !== undefined &&
      before.restore &&
      target.kind === "project" &&
      target.archivedCount > 0 &&
      sameTarget(before.target, target),
    fresh,
  };
}

/** Ob aus dieser Gruppe etwas geholt wird. */
export const isSelected = (group: ImportGroup, choice: Choice | undefined): boolean =>
  choice !== undefined && choice.picked && (group.newCount > 0 || (choice.gone && group.goneCount > 0));

/** Umfang der gewählten Gruppen. */
export function importTotals(
  selected: readonly ImportGroup[],
  choices: Readonly<Record<string, Choice>>,
): { frames: number; bytes: number; restoreBytes: number } {
  let frames = 0;
  let bytes = 0;
  // Zwei Gruppen können dasselbe Projekt füllen, sein Archiv kommt nur einmal dazu.
  const archives = new Map<number, number>();
  for (const group of selected) {
    const choice = choices[group.key];
    frames += group.newCount + (choice?.gone ? group.goneCount : 0);
    bytes += group.newBytes + (choice?.gone ? group.goneBytes : 0);
    if (choice?.restore && choice.target.kind === "project") {
      archives.set(choice.target.projectId, choice.target.archivedBytes);
    }
  }
  return { frames, bytes, restoreBytes: [...archives.values()].reduce((sum, value) => sum + value, 0) };
}

/** Eine andere gewählte Gruppe, die in denselben Ordner käme, sich aber nicht mit dieser zusammen stacken lässt. */
export function clash(
  group: ImportGroup,
  selected: readonly ImportGroup[],
  choices: Readonly<Record<string, Choice>>,
): ImportGroup | null {
  const own = choices[group.key];
  if (!own || !selected.includes(group)) return null;
  return (
    selected.find((other) => {
      const choice = choices[other.key];
      return (
        other !== group &&
        choice !== undefined &&
        sameTarget(choice.target, own.target) &&
        (other.code !== group.code ||
          other.mosaic !== group.mosaic ||
          other.filter.toUpperCase() !== group.filter.toUpperCase())
      );
    }) ?? null
  );
}

/** Überschrift der Gruppen ohne neue Aufnahmen. Wo alles gelöscht ist, liegt nichts in der Bibliothek. */
export function knownTitle(groups: readonly ImportGroup[]): string {
  const folders = (count: number) => (count === 1 ? "1 Ordner" : `${count} Ordner`);
  const present = groups.filter((group) => group.knownCount > 0);
  const gone = groups.filter((group) => group.knownCount === 0);
  const parts: string[] = [];
  if (present.length) {
    const frames = present.reduce((sum, group) => sum + group.knownCount, 0);
    parts.push(`Schon in der Bibliothek: ${folders(present.length)} mit ${frameCount(frames)}`);
  }
  if (gone.length) {
    const frames = gone.reduce((sum, group) => sum + group.goneCount, 0);
    parts.push(`Früher gelöscht: ${folders(gone.length)} mit ${frameCount(frames)}`);
  }
  return parts.join(" · ");
}
