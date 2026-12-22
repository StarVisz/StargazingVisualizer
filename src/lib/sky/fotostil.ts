// Wie ein Foto am Himmel aussieht: Deckkraft, Aufhellen, Ausblenden. Reine Anzeige, deshalb im Speicher der Oberfläche
// und nicht im Index.

import type { PhotoStyle } from "./renderer";

export interface PhotoLook extends PhotoStyle {
  hidden: boolean;
}

export const PLAIN: PhotoLook = { opacity: 1, lighten: false, hidden: false };
export const MIN_OPACITY = 0.1;
/** So blass erscheinen ausgeblendete Fotos, solange sie zum Zurückholen gezeigt werden */
const GHOST = 0.45;

const isPlain = (look: PhotoLook) => look.opacity === 1 && !look.lighten && !look.hidden;

/** Liest gemerkte Einstellungen je Projekt. Kaputtes zählt als nicht gemerkt. */
export function readLooks(text: string | null): Map<number, PhotoLook> {
  const looks = new Map<number, PhotoLook>();
  let stored: unknown;
  try {
    stored = JSON.parse(text ?? "{}");
  } catch {
    return looks;
  }
  if (typeof stored !== "object" || stored === null) return looks;
  for (const [key, value] of Object.entries(stored)) {
    const project = Number(key);
    if (!Number.isInteger(project) || typeof value !== "object" || value === null) continue;
    const { opacity, lighten, hidden } = value as Record<string, unknown>;
    const look: PhotoLook = {
      opacity: typeof opacity === "number" && Number.isFinite(opacity) ? Math.min(1, Math.max(MIN_OPACITY, opacity)) : 1,
      lighten: lighten === true,
      hidden: hidden === true,
    };
    if (!isPlain(look)) looks.set(project, look);
  }
  return looks;
}

export const writeLooks = (looks: ReadonlyMap<number, PhotoLook>): string => JSON.stringify(Object.fromEntries(looks));

/** Neue Zuordnung mit geänderten Angaben für ein Projekt. Was wieder normal ist, wird nicht gemerkt. */
export function changeLook(looks: ReadonlyMap<number, PhotoLook>, project: number, change: Partial<PhotoLook>): Map<number, PhotoLook> {
  const next = new Map(looks);
  const look = { ...(looks.get(project) ?? PLAIN), ...change };
  if (isPlain(look)) next.delete(project);
  else next.set(project, look);
  return next;
}

/** Was der Renderer zeichnen soll. Unsichtbar ist Deckkraft 0. */
export function styleOf(look: PhotoLook | undefined, showHidden: boolean): PhotoStyle {
  const { opacity, lighten, hidden } = look ?? PLAIN;
  return { opacity: hidden ? (showHidden ? GHOST : 0) : opacity, lighten };
}
