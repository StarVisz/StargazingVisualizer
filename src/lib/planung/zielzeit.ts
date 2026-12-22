// Zielzeiten als Text und zurück. Gilt für die Zielzeit eines Projekts und für die drei Vorgaben in den Einstellungen.

/** Zahl der Stunden ohne überflüssige Nachkommastellen: `8`, `1,5`, `1,25` */
export const goalHours = (seconds: number): string =>
  (seconds / 3600).toLocaleString("de-DE", { maximumFractionDigits: 2, useGrouping: false });

export const GOAL_HINT = "Die Zielzeit ist eine Zahl in Stunden, von 10 Minuten (0,17) bis 100, zum Beispiel 6 oder 1,5.";

/** Sekunden, `null` für ein leeres Feld, `undefined` für alles, was keine erlaubte Zielzeit ist. */
export function parseGoal(text: string): number | null | undefined {
  const plain = text.trim().replace(",", ".");
  if (plain === "") return null;
  const hours = Number(plain);
  return hours >= 1 / 6 && hours <= 100 ? Math.round(hours * 3600) : undefined;
}
