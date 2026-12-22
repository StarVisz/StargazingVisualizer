// Inhalt der Rundgänge: was hervorgehoben wird und was daneben steht. Ohne Zustand, damit sich alle Texte an einer Stelle
// ändern lassen. Angezeigt wird er von src/components/Rundgang.svelte.

import type { Area } from "../app.svelte";

export type TourId = "haupt" | "bibliothek" | "projekt" | "himmel" | "planung" | "statistik" | "speicher" | "einstellungen";

export interface Step {
  /**
   * CSS-Auswahl der Stelle, die umrandet wird. Bei mehreren Angaben gilt die erste, die gerade zu sehen ist. Fehlt sie,
   * steht das Fenster in der Mitte. Findet sich keine, entfällt der Schritt: Eine leere Bibliothek hat keine Projektkarte.
   */
  target?: string[];
  title: string;
  text: string[];
  /** Bereich, der dafür geöffnet wird */
  area?: Area;
  /** Reiter der Planung oder des Speichers, der dafür geöffnet wird */
  tab?: "naechte" | "weiter" | "merkliste" | "uebersicht" | "archiv" | "verlauf";
}

export interface Tour {
  id: TourId;
  /** Steht über jedem Schritt */
  label: string;
  /** Frage beim ersten Öffnen des Bereichs */
  offer: string;
  steps: Step[];
}

const nav = (label: string) => [`header nav button[data-bereich="${label}"]`];

export const TOURS: Record<TourId, Tour> = {
  haupt: {
    id: "haupt",
    label: "Rundgang",
    offer: "",
    steps: [
      {
        target: nav("bibliothek"),
        area: "bibliothek",
        title: "Deine Bibliothek",
        text: [
          "Jeder Ordner mit Aufnahmen wird zu einem Projekt. Die App sucht das beste Bild heraus, erkennt das Objekt und zählt deine Belichtungszeit.",
          "Deine Fotos verändert sie dabei nie.",
        ],
      },
      {
        target: nav("himmel"),
        area: "himmel",
        title: "Der Himmel",
        text: ["Hier liegen deine Fotos an ihrer echten Stelle am Sternenhimmel. Ziehen dreht den Himmel, das Mausrad zoomt hinein."],
      },
      {
        target: nav("planung"),
        area: "planung",
        title: "Die Planung",
        text: ["Wann wird es klar, und was lohnt sich dann? Die Planung zeigt die nächsten sieben Nächte und die passenden Ziele für dein Teleskop."],
      },
      {
        target: nav("statistik"),
        area: "statistik",
        title: "Die Statistik",
        text: ["Wie viele Stunden Licht du gesammelt hast, in welchen Nächten und mit welchem Filter."],
      },
      {
        target: nav("speicher"),
        area: "speicher",
        title: "Der Speicher",
        text: [
          "Einzelaufnahmen brauchen viel Platz. Hier verschiebst du sie sicher auf eine andere Platte und holst sie wieder zurück.",
          "Gelöscht wird eine Quelle erst, wenn die Kopie geprüft ist. Von allein passiert hier nichts.",
        ],
      },
      {
        target: nav("einstellungen"),
        area: "einstellungen",
        title: "Das gibst du selbst an",
        text: ["Teleskop, Ordner, Standorte und Wetter. Den Rest findet die App in deinen Aufnahmen."],
      },
      {
        target: ['[data-tour="hilfe"]'],
        title: "Hilfe, wann immer du sie brauchst",
        text: [
          "Hinter dem Fragezeichen startest du diesen Rundgang noch einmal oder lässt dir den Bereich erklären, in dem du gerade bist.",
          "Öffnest du einen Bereich zum ersten Mal, bietet er dir seine eigene kurze Führung an.",
        ],
      },
    ],
  },
  bibliothek: {
    id: "bibliothek",
    label: "Bibliothek",
    offer: "Kurz zeigen, was die Bibliothek kann?",
    steps: [
      {
        target: [".wand .karte"],
        title: "Ein Projekt",
        text: ["Bild, Name und gesammelte Belichtungszeit. Ein Klick öffnet das Projekt mit allen Bildern, Nächten und Notizen."],
      },
      {
        target: [".wand .leer"],
        title: "Noch ist hier nichts",
        text: ["Sobald du einen Ordner mit Projekten angibst, füllt sich diese Fläche. Jeder Unterordner wird zu einem Projekt."],
      },
      {
        target: [".rahmen .kopf input[type=search]"],
        title: "Suchen",
        text: ["Nach Name, Katalognummer oder Sternbild, zum Beispiel „Orion“ oder „M 31“. Daneben filterst und sortierst du."],
      },
      {
        target: ['[data-tour="holen"]'],
        title: "Aufnahmen vom Teleskop holen",
        text: [
          "Verbinde dein Seestar oder DWARF per USB. Die App findet die neuen Einzelaufnahmen und schlägt für jede den passenden Ordner vor.",
          "Am Teleskop selbst ändert und löscht sie nichts.",
        ],
      },
      {
        target: ['[data-tour="poster"]'],
        title: "Jahresposter",
        text: ["Alle Objekte eines Jahres auf einem Bild, fertig für Druck oder Instagram."],
      },
    ],
  },
  projekt: {
    id: "projekt",
    label: "Projekt",
    offer: "Kurz zeigen, was du mit einem Projekt machen kannst?",
    steps: [
      {
        target: ["article .buehne .bild"],
        title: "Dein Bild",
        text: ["Mausrad zoomt bis auf den einzelnen Pixel. Die Taste B blendet die Namen der Nebel, Galaxien und Sterne ein, je näher du bist, desto mehr."],
      },
      {
        target: ["article .buehne .leiste"],
        title: "Teilen und vergleichen",
        text: ["Exportieren für Handy, Instagram oder Druck, eine Infotafel gestalten oder zwei Fassungen übereinanderlegen."],
      },
      {
        target: ["article .projektstand"],
        title: "Offen oder abgeschlossen",
        text: ["Offene Projekte erscheinen in der Planung unter „Weiter belichten“. Abgeschlossene schlägt der Speicher zum Archivieren vor."],
      },
      {
        target: ["article aside h2"],
        title: "Belichtung und Qualität",
        text: ["Weiter unten stehen Belichtungszeit je Filter und die Qualität deiner Einzelaufnahmen. Auffällige siehst du durch und entscheidest selbst."],
      },
    ],
  },
  himmel: {
    id: "himmel",
    label: "Himmel",
    offer: "Kurz zeigen, wie der Himmel funktioniert?",
    steps: [
      {
        target: [".himmel .suche"],
        title: "Etwas finden",
        text: ["Gib ein Foto, ein Objekt, einen Stern oder ein Sternbild ein. Der Himmel fliegt dorthin."],
      },
      {
        target: [".himmel .schalter"],
        title: "Was zu sehen ist",
        text: [
          "Rahmen um deine Fotos, Sternbilder und Objektnamen lassen sich ein- und ausschalten.",
          "„Horizont“ zeigt den Himmel so, wie er gerade über deinem Standort steht, mit einem Regler durch die Nacht.",
        ],
      },
      {
        target: ['[data-tour="ausschnitt"]'],
        title: "Bildausschnitt planen",
        text: ["Legt den Rahmen deines Teleskops über den Himmel, auch als Mosaik. Die Koordinaten zum Abtippen stehen daneben."],
      },
      {
        title: "Deine Fotos",
        text: [
          "Ein Klick auf ein Foto öffnet seine Karte. Dort stellst du ein, wie stark es den Himmel überdeckt.",
          "Ist „Objekte“ eingeschaltet, zeigt ein Klick auf einen Namen Angaben dazu und auf Wunsch den Wikipedia-Text.",
        ],
      },
    ],
  },
  planung: {
    id: "planung",
    label: "Planung",
    offer: "Kurz zeigen, wie die Planung funktioniert?",
    steps: [
      {
        target: ['[data-tour="woche"]'],
        tab: "naechte",
        title: "Wann wird es klar?",
        text: [
          "Hier siehst du die nächsten sieben Nächte. Gold heißt: wahrscheinlich wolkenlos. Je kräftiger das Gold, desto sicherer ist die Vorhersage, gestrichelt ist sie noch unsicher.",
          "Klick auf eine Nacht, dann stehen darunter die Ziele, die in den klaren Stunden hoch genug stehen.",
        ],
      },
      {
        target: [".naechte .ziel", '[data-tour="ziele"]'],
        tab: "naechte",
        title: "Was lohnt sich?",
        text: [
          "Jede Zeile ist ein Ziel an derselben Uhrzeit-Leiste. Die Fläche zeigt, wann und wie hoch es steht. Schraffiert heißt: In diese Richtung hast du noch nie fotografiert.",
          "Ein Klick öffnet die Einzelheiten.",
        ],
      },
      {
        target: ['[data-tour="filter"]'],
        tab: "naechte",
        title: "Auswählen",
        text: ["Nur neue Ziele, nur deine eigenen, nur ein Filter oder eine andere Reihenfolge."],
      },
      {
        target: ['[data-tour="womit"]'],
        tab: "naechte",
        title: "Standort und Teleskop",
        text: ["Beides bestimmt, was sich lohnt. „Einrichten“ führt zu Standorten, Teleskop und Wetter in den Einstellungen."],
      },
      {
        target: ['[data-tour="reiter-weiter"]'],
        tab: "weiter",
        title: "Weiter belichten",
        text: ["Deine offenen Projekte mit der Zeit, die noch fehlt. Ein Klick auf die Zielzeit ändert sie."],
      },
    ],
  },
  statistik: {
    id: "statistik",
    label: "Statistik",
    offer: "Kurz zeigen, was die Statistik verrät?",
    steps: [
      { target: [".monate"], title: "Monat für Monat", text: ["Wie viele Stunden du in jedem Monat gesammelt hast. Fahr mit der Maus über eine Säule für die Zahlen."] },
      { target: [".kalender"], title: "Deine Nächte", text: ["Jede Nacht mit Aufnahmen ist ein Feld, je heller, desto länger war sie. Ein Klick zeigt den Verlauf dieser Nacht."] },
    ],
  },
  speicher: {
    id: "speicher",
    label: "Speicher",
    offer: "Kurz zeigen, wie du sicher Platz schaffst?",
    steps: [
      { target: [".uebersicht .laufwerke"], tab: "uebersicht", title: "Wie voll sind deine Platten?", text: ["Der goldene Teil sind deine Astrofotos. Daneben steht, wie viel sich freiräumen lässt."] },
      { target: [".uebersicht .schritte"], tab: "uebersicht", title: "Nächste Schritte", text: ["Vorschläge der App, zum Beispiel fertige Projekte archivieren. Gestartet wird immer von dir, vorher siehst du genau, was passiert."] },
      { target: [".uebersicht .karte"], tab: "uebersicht", title: "Wer braucht den Platz?", text: ["Jedes Projekt als Fläche, so groß wie sein Platzbedarf. Ein Klick zeigt, was darin steckt."] },
      { target: [".seite > .reiter"], tab: "uebersicht", title: "Archiv, Aufräumen, Verlauf", text: ["Unter „Verlauf“ steht jeder Auftrag. Aussortierte Aufnahmen holst du dort auch wieder zurück."] },
    ],
  },
  einstellungen: {
    id: "einstellungen",
    label: "Einstellungen",
    offer: "Kurz zeigen, was du hier angeben solltest?",
    steps: [
      { target: ['[data-tour="teleskop"]'], title: "Dein Teleskop", text: ["Wähl alle aus, die du hast. Das aktive bestimmt Bildfeld und Rahmen in der Planung."] },
      { target: ['[data-tour="ordner"]'], title: "Deine Ordner", text: ["Unter „Projektordner“ liegt für jedes Objekt ein Unterordner. Ein Archiv ist nur nötig, wenn du Aufnahmen auf eine zweite Platte auslagerst."] },
      { target: ['[data-tour="standorte"]'], title: "Deine Standorte", text: ["Sie kommen aus deinen Aufnahmen oder du setzt sie selbst. Sag der App unten, in welche Richtungen der Blick frei ist, dann passen die Vorschläge."] },
      { target: ['[data-tour="wetter"]'], title: "Wetter", text: ["Ohne diesen Schalter zeigt die Planung keine klaren Stunden. Hinaus geht nur dein auf 10 km gerundeter Standort."] },
    ],
  },
};

/** Rundgang, der zu dem gehört, was gerade offen ist */
export const tourFor = (area: Area, projectOpen: boolean): TourId => (projectOpen ? "projekt" : area);

export interface Rect {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Abstand des Rahmens um die Stelle */
const RING = 8;
const GAP = 22;
const EDGE = 14;

/** Umrandung einer Stelle, nie über den Fensterrand hinaus. Sonst sähe man bei breiten Flächen nur zwei Striche. */
export function ringAround(target: Rect, view: { width: number; height: number }): Rect {
  const left = Math.max(EDGE - 6, target.left - RING);
  const top = Math.max(EDGE - 6, target.top - RING);
  const right = Math.min(view.width - EDGE + 6, target.left + target.width + RING);
  const bottom = Math.min(view.height - EDGE + 6, target.top + target.height + RING);
  return { left, top, width: Math.max(0, right - left), height: Math.max(0, bottom - top) };
}

export type Side = "unten" | "oben" | "rechts" | "links" | "innen";

/**
 * Wo das Fenster neben der Umrandung steht: möglichst darunter, sonst darüber, rechts, links. Füllt die Stelle fast alles
 * aus, liegt es unten rechts darin.
 */
export function placeBubble(
  ring: Rect,
  bubble: { width: number; height: number },
  view: { width: number; height: number },
): { left: number; top: number; side: Side } {
  const clamp = (value: number, size: number, limit: number) => Math.max(EDGE, Math.min(value, limit - size - EDGE));
  const right = ring.left + ring.width;
  const bottom = ring.top + ring.height;
  const left = clamp(ring.left + Math.min(24, ring.width / 2 - 30), bubble.width, view.width);
  const top = clamp(ring.top, bubble.height, view.height);
  if (bottom + GAP + bubble.height + EDGE <= view.height) return { left, top: bottom + GAP, side: "unten" };
  if (ring.top - GAP - bubble.height >= EDGE) return { left, top: ring.top - GAP - bubble.height, side: "oben" };
  if (right + GAP + bubble.width + EDGE <= view.width) return { left: right + GAP, top, side: "rechts" };
  if (ring.left - GAP - bubble.width >= EDGE) return { left: ring.left - GAP - bubble.width, top, side: "links" };
  return {
    left: clamp(right - bubble.width - 24, bubble.width, view.width),
    top: clamp(bottom - bubble.height - 24, bubble.height, view.height),
    side: "innen",
  };
}
