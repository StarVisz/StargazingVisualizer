// Auswahl der Objekte für Kreise, Seitenleiste und Übersicht aus der vorbereiteten Beschriftung eines Bildes.

import { distance, magnitude } from "../format";
import type { Category } from "../labels/engine";
import type { Prepared } from "../labels/prepare";
import type { Rect } from "../himmelsraster";
import { fieldText } from "./inhalt";
import { type Stage, toPanel } from "./layout";
import type { LegendRow } from "./tafel";

const byImportance = (a: Prepared, b: Prepared) => b.base - a.base || a.id.localeCompare(b.id);

const sizeText = (arcmin: [number, number] | null) =>
  arcmin ? fieldText(arcmin[0] / 60, arcmin[1] / 60).replace(/^(.+) × \1$/, "$1") : "–";

/** Kandidaten für Kreise: Katalogobjekte mit sichtbarer Ausdehnung, wichtigste zuerst. */
export function circleCandidates(items: Prepared[], limit = 8): Prepared[] {
  return items
    .filter((item) => "object" in item.source && item.size !== null && item.size > 20)
    .toSorted(byImportance)
    .slice(0, limit);
}

/** Kurzname für einen Kreis, wie auf der Vorlage: `IC1805`. */
export const circleLabel = (item: Prepared) => ("object" in item.source ? item.source.object.code.replace(/\s+/g, "") : item.name);

/** Liegt die Mitte des Objekts sichtbar auf der Bühne (mit Abstand zum Rand)? */
function onStage(item: Prepared, stage: Stage, margin: number): boolean {
  const [x, y] = toPanel(stage, item.x, item.y);
  const rect: Rect = stage.rect;
  return x > rect.x + margin && y > rect.y + margin && x < rect.x + rect.width - margin && y < rect.y + rect.height - margin;
}

/** Weitere Katalogobjekte im Bild für die Seitenleiste, ohne das Hauptobjekt. */
export function otherObjects(items: Prepared[], stage: Stage, mainId: string | null, limit = 5) {
  return items
    .filter((item) => "object" in item.source && item.id !== mainId && onStage(item, stage, 0))
    .toSorted(byImportance)
    .slice(0, limit)
    .map((item) => {
      const object = "object" in item.source ? item.source.object : null;
      return { code: object?.code ?? item.name, name: object?.name ?? "", kind: object?.kindLabel ?? "" };
    });
}

/** Objekte der Übersicht: sichtbar, nicht ausgeblendet, wichtigste zuerst, höchstens `limit`. */
export function overviewItems(items: Prepared[], stage: Stage, hidden: Category[], limit: number): Prepared[] {
  return items
    .filter((item) => !hidden.includes(item.category) && onStage(item, stage, 8))
    .toSorted(byImportance)
    .slice(0, limit);
}

export function legendRows(items: Prepared[]): LegendRow[] {
  return items.map((item) => {
    if ("object" in item.source) {
      const object = item.source.object;
      const codes = [object.code, ...object.aliases.filter((alias) => alias !== object.code)];
      return {
        name: object.name ?? object.code,
        code: (object.name ? codes : codes.slice(1)).slice(0, 2).join(" · "),
        kind: object.kindLabel,
        magnitude: object.magnitude != null ? magnitude(object.magnitude).replace(" mag", "") : "–",
        size: sizeText(object.sizeArcmin),
        distance: object.distanceLy ? distance(object.distanceLy).replace("≈ ", "").replace(" Lj", "") : "–",
      };
    }
    const star = item.source.star;
    return {
      name: star.name,
      code: star.designations.slice(0, 2).join(" · "),
      kind: "Stern",
      magnitude: star.magnitude != null ? magnitude(star.magnitude).replace(" mag", "") : "–",
      size: "–",
      distance: "–",
    };
  });
}
