// Hinweise unten rechts. Reine Funktionen.

export interface Notice {
  id: number;
  text: string;
  kind: "fehler" | "info";
  /** Mit Knopf bleibt der Hinweis stehen, bis der Nutzer ihn schließt. */
  action?: { label: string; run: () => void };
}

const MAX = 4;

/**
 * Hängt einen Hinweis an, der neueste steht zuletzt. Er verdrängt keinen anderen, nur derselbe Satz ersetzt den alten:
 * „2 Dateien wurden ausgelassen“ darf nicht in „12 Aufnahmen gemessen“ untergehen, wer dann das Seestar leert, verlöre
 * sie. Wird es zu voll, geht zuerst die älteste Information.
 */
export function withNotice(shown: readonly Notice[], next: Notice): Notice[] {
  const others = shown.filter((notice) => notice.text !== next.text);
  if (others.length >= MAX) {
    const info = others.findIndex((notice) => notice.kind === "info");
    others.splice(Math.max(0, info), 1);
  }
  return [...others, next];
}
