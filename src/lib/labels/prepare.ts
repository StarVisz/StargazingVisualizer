// Bringt das Ergebnis der Feldabfrage (Himmelskoordinaten) einmal je Bild in Bildpunkte. Danach muss beim Zoomen
// nur noch verschoben und skaliert werden.

import { resized, scaleArcsec, skyToImage, type Wcs } from "../sky/wcs";
import { categoryOf, type LabelItem } from "./engine";

export interface FieldObject {
  id: string;
  code: string;
  name: string | null;
  kind: string;
  kindLabel: string;
  constellation: string;
  ra: number;
  dec: number;
  magnitude: number | null;
  sizeArcmin: [number, number] | null;
  distanceLy: number | null;
  aliases: string[];
  baseScore: number;
  positionAngle: number | null;
  outlines: [number, number][][];
}

export interface FieldStar {
  name: string;
  designations: string[];
  /** Ausgeschriebene Bezeichnungen wie „Gamma Cygni“, so heißen Artikel der deutschen Wikipedia */
  latinNames: string[];
  constellation: string;
  ra: number;
  dec: number;
  magnitude: number | null;
  baseScore: number;
}

export interface Field {
  objects: FieldObject[];
  stars: FieldStar[];
}

/** Ein Eintrag der Beschriftung samt den Daten für das Objektfenster. */
export type Prepared = LabelItem & { source: { object: FieldObject } | { star: FieldStar } };

/** Was an einem Eintrag nur aus dem Katalog kommt, ohne Lage und Größe im Bild. */
export type LabelText = Pick<Prepared, "id" | "category" | "name" | "detail" | "base" | "star" | "source">;

const ELLIPSE_POINTS = 64;

const magnitudeText = (value: number) => `${value.toFixed(1).replace(".", ",").replace("-", "−")} mag`;

export function objectText(object: FieldObject): LabelText {
  return {
    id: object.id || object.code,
    category: categoryOf(object.kind),
    name: object.name ?? object.code,
    detail: object.name ? object.code : object.kindLabel,
    base: object.baseScore,
    star: false,
    source: { object },
  };
}

export function starText(star: FieldStar): LabelText {
  return {
    // Zwei Sterne können gleich heißen, etwa die beiden Teile von η Cas.
    id: `stern:${star.name}:${star.ra.toFixed(5)}`,
    category: "sterne",
    name: star.name,
    detail: star.magnitude !== null ? magnitudeText(star.magnitude) : (star.designations[0] ?? "Stern"),
    base: star.baseScore,
    star: true,
    source: { star },
  };
}

/**
 * `width`/`height`: Maße des angezeigten Bildes. Weichen sie von der Lösung ab (verkleinertes JPG), wird die Lösung
 * passend skaliert.
 */
export function prepareField(field: Field, solution: Wcs, width: number, height: number): Prepared[] {
  const wcs = solution.width === width && solution.height === height ? solution : resized(solution, width, height);
  const degPerPixel = scaleArcsec(wcs) / 3600;
  const items: Prepared[] = [];

  for (const object of field.objects) {
    const position = skyToImage(wcs, object.ra, object.dec);
    if (!position) continue;
    const shapes: [number, number][][] = [];
    for (const ring of object.outlines) {
      const points = projectRing(wcs, ring);
      if (points.length > 2) shapes.push(points);
    }
    const size = object.sizeArcmin ? object.sizeArcmin[0] / 60 / degPerPixel : null;
    const contour = shapes.length > 0;
    // Eine längliche Ellipse ohne bekannten Lagewinkel wäre geraten, dann lieber gar keine.
    const round = object.sizeArcmin !== null && object.sizeArcmin[1] >= 0.8 * object.sizeArcmin[0];
    if (!contour && object.sizeArcmin && (object.positionAngle !== null || round)) {
      const ellipse = projectRing(wcs, ellipseOnSky(object));
      if (ellipse.length > 2) shapes.push(ellipse);
    }
    items.push({
      ...objectText(object),
      x: position[0],
      y: position[1],
      size,
      shapes,
      contour,
    });
  }

  for (const star of field.stars) {
    const position = skyToImage(wcs, star.ra, star.dec);
    if (!position) continue;
    items.push({
      ...starText(star),
      x: position[0],
      y: position[1],
      size: null,
      shapes: [],
      contour: false,
    });
  }
  return items;
}

function projectRing(wcs: Wcs, ring: [number, number][]): [number, number][] {
  const points: [number, number][] = [];
  for (const [ra, dec] of ring) {
    const point = skyToImage(wcs, ra, dec);
    if (point) points.push(point);
  }
  return points;
}

/**
 * Ellipse aus großer und kleiner Achse und Lagewinkel (Norden über Osten). Ohne bekannten Lagewinkel ein Kreis mit
 * der großen Achse, denn eine geratene Drehung wäre falsch.
 */
export function ellipseOnSky(object: Pick<FieldObject, "ra" | "dec" | "sizeArcmin" | "positionAngle">): [number, number][] {
  const [major, minor] = object.sizeArcmin ?? [0, 0];
  const a = major / 2 / 60;
  const b = (object.positionAngle === null ? major : minor) / 2 / 60;
  const angle = ((object.positionAngle ?? 0) * Math.PI) / 180;
  const cosDec = Math.max(Math.cos((object.dec * Math.PI) / 180), 1e-6);
  const points: [number, number][] = [];
  for (let i = 0; i <= ELLIPSE_POINTS; i++) {
    const t = (i / ELLIPSE_POINTS) * 2 * Math.PI;
    const u = a * Math.cos(t);
    const v = b * Math.sin(t);
    const north = u * Math.cos(angle) - v * Math.sin(angle);
    const east = u * Math.sin(angle) + v * Math.cos(angle);
    points.push([object.ra + east / cosDec, object.dec + north]);
  }
  return points;
}
