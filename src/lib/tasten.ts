// Alle Tastenkürzel der App. Aus dieser Liste kommen die Übersicht hinter der Taste ? und die Zuordnung im Code. Eine
// Taste, die hier fehlt, wirkt nicht, und eine, die hier steht, braucht überall ihre Aktion: Darauf achtet TypeScript.

interface Shortcut {
  /** Wie `KeyboardEvent.key`, Buchstaben klein, mit `Strg+` davor, wenn sie dazugehört */
  press: readonly string[];
  text: string;
  /** So steht es in der Übersicht, wenn die einzelnen Tasten zu lang wären */
  show?: readonly string[];
}

const group = <Id extends string>(label: string, keys: Record<Id, Shortcut>) => ({ label, keys });

export const SHORTCUTS = {
  ueberall: group("Überall", {
    bereich: {
      press: ["Strg+1", "Strg+2", "Strg+3", "Strg+4", "Strg+5", "Strg+6"],
      show: ["Strg", "1 bis 6"],
      text: "Bibliothek, Himmel, Planung, Statistik, Speicher, Einstellungen",
    },
    suche: { press: ["/"], text: "Suchen: im Himmel nach Objekten, sonst in der Bibliothek" },
    uebersicht: { press: ["?"], text: "Diese Übersicht" },
    zurueck: { press: ["Escape"], text: "Zurück oder schließen" },
  }),
  bild: group("Im Bild", {
    strecken: { press: ["a"], text: "Autostretch an und aus" },
    kanaele: { press: ["l"], text: "Kanäle gemeinsam oder einzeln strecken" },
    beschriftung: { press: ["b"], text: "Namen und Umrisse an und aus" },
    einpassen: { press: ["0"], text: "Ganzes Bild" },
    original: { press: ["1"], text: "Ein Bildpixel je Bildschirmpixel" },
    naeher: { press: ["+"], text: "Näher" },
    weiter: { press: ["-"], text: "Weiter weg" },
    vollbild: { press: ["f"], text: "Vollbild an und aus" },
  }),
  himmel: group("Im Himmel", {
    naeher: { press: ["+"], text: "Näher" },
    weiter: { press: ["-"], text: "Weiter weg" },
  }),
  planung: group("In der Planung", {
    zurueck: { press: ["ArrowUp"], text: "Voriges Ziel" },
    vor: { press: ["ArrowDown"], text: "Nächstes Ziel" },
  }),
  durchsicht: group("In der Durchsicht", {
    zurueck: { press: ["ArrowLeft"], text: "Vorige Aufnahme" },
    vor: { press: ["ArrowRight"], text: "Nächste Aufnahme" },
    aussortieren: { press: ["a"], text: "Aussortieren" },
    behalten: { press: ["b"], text: "Behalten" },
    vergleich: { press: [" "], text: "Mit einer typischen Aufnahme vergleichen" },
  }),
  nacht: group("In der Nacht-Statistik", {
    frueher: { press: ["ArrowLeft"], text: "Frühere Nacht" },
    spaeter: { press: ["ArrowRight"], text: "Spätere Nacht" },
  }),
  ausschnitt: group("Beim Zuschneiden", {
    links: { press: ["ArrowLeft"], text: "Ausschnitt nach links" },
    rechts: { press: ["ArrowRight"], text: "Ausschnitt nach rechts" },
    hoch: { press: ["ArrowUp"], text: "Ausschnitt nach oben" },
    runter: { press: ["ArrowDown"], text: "Ausschnitt nach unten" },
  }),
  rundgang: group("Im Rundgang", {
    zurueck: { press: ["ArrowLeft"], text: "Voriger Schritt" },
    vor: { press: ["ArrowRight"], text: "Nächster Schritt" },
  }),
};

export type ShortcutGroup = keyof typeof SHORTCUTS;
export type ActionOf<G extends ShortcutGroup> = Extract<keyof (typeof SHORTCUTS)[G]["keys"], string>;

type Pressed = Pick<KeyboardEvent, "key" | "ctrlKey" | "altKey" | "metaKey">;

function nameOf(event: Pressed): string | null {
  // AltGr meldet sich als Strg und Alt zugleich und gehört zum Zeichen, nicht zu einem Kürzel.
  if (event.altKey || event.metaKey) return null;
  const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
  return event.ctrlKey ? `Strg+${key}` : key;
}

/** Welche Aktion der Gruppe die gedrückte Taste auslöst. */
export function actionOf<G extends ShortcutGroup>(group: G, event: Pressed): ActionOf<G> | null {
  const name = nameOf(event);
  if (name === null) return null;
  const entries = Object.entries(SHORTCUTS[group].keys) as [ActionOf<G>, Shortcut][];
  return entries.find(([, { press }]) => press.includes(name))?.[0] ?? null;
}

/** Wird gerade getippt? Dann gehört die Taste dem Feld. Schieberegler und Kästchen zählen nicht. */
export function typing(event: KeyboardEvent): boolean {
  const field = 'textarea, select, [contenteditable], input:not([type="radio"]):not([type="checkbox"]):not([type="range"])';
  return event.target instanceof HTMLElement && event.target.closest(field) !== null;
}

const CAPS: Record<string, string> = {
  Escape: "Esc", " ": "Leertaste", ArrowLeft: "←", ArrowRight: "→", ArrowUp: "↑", ArrowDown: "↓", "-": "−",
};

/** Beschriftung der Tasten in der Übersicht. */
export function caps({ press, show }: Shortcut): readonly string[] {
  return show ?? press.map((key) => CAPS[key] ?? (key.length === 1 ? key.toUpperCase() : key));
}
