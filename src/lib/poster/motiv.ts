// Was eine Kachel des Posters von selbst zeigt: Mitte und Größe des Motivs im Foto und wie weit die App heranholen darf.

import type { FieldObject } from "../labels/prepare";
import { scaleArcsec, skyToImage, type Wcs } from "../sky/wcs";
import type { SkyObject } from "../types";

export interface Motif {
  /** Mitte und größter Durchmesser in Pixeln des Fotos */
  spot: { x: number; y: number; size: number };
  maxZoom: number;
}

/**
 * Die Größen im Katalog sind verschieden verlässlich. Galaxien und Kugelhaufen stimmen. Bei Nebeln ist oft nur der hellste
 * Teil gemeint, bei Haufen mit Nebel nur der Haufen: IC 1396 steht mit 14′ im Katalog, der Nebel misst rund 3°.
 */
const MAX_ZOOM: Record<string, number> = { galaxy: 4, "globular-cluster": 4, "planetary-nebula": 4, "cluster-nebula": 1.2 };
const OTHER_ZOOM = 2;

/** Ähnlich helle Galaxien in der Nähe gehören zum selben Motiv, z. B. M 81 und M 82 oder das Leo-Triplett. */
const GROUP_MAGNITUDES = 1.6;
const GROUP_DISTANCE_ARCMIN = 45;

type Member = Pick<SkyObject, "id" | "kind" | "ra" | "dec" | "magnitude" | "sizeArcmin">;

/** `wcs` gilt für die Größe des Fotos, `neighbours` sind die Objekte im Bildfeld (nur bei Galaxien nötig). */
export function motifOf(object: Member, wcs: Wcs, neighbours: readonly Pick<FieldObject, keyof Member>[]): Motif | null {
  const own = skyToImage(wcs, object.ra, object.dec);
  if (!own) return null;
  const perPixel = scaleArcsec(wcs) / 60;
  const radius = (member: Member) => (member.sizeArcmin ? member.sizeArcmin[0] / 2 / perPixel : 0);
  const boxes = [{ x: own[0], y: own[1], r: radius(object) }];
  if (object.kind === "galaxy" && object.magnitude !== null) {
    for (const other of neighbours) {
      if (other.kind !== "galaxy" || other.id === object.id || other.magnitude === null) continue;
      if (other.magnitude > object.magnitude + GROUP_MAGNITUDES) continue;
      const point = skyToImage(wcs, other.ra, other.dec);
      if (!point || point[0] < 0 || point[1] < 0 || point[0] > wcs.width || point[1] > wcs.height) continue;
      if (Math.hypot(point[0] - own[0], point[1] - own[1]) * perPixel > GROUP_DISTANCE_ARCMIN) continue;
      boxes.push({ x: point[0], y: point[1], r: radius(other) });
    }
  }
  const left = Math.min(...boxes.map(({ x, r }) => x - r));
  const right = Math.max(...boxes.map(({ x, r }) => x + r));
  const top = Math.min(...boxes.map(({ y, r }) => y - r));
  const bottom = Math.max(...boxes.map(({ y, r }) => y + r));
  return {
    spot: { x: (left + right) / 2, y: (top + bottom) / 2, size: Math.max(right - left, bottom - top) },
    maxZoom: MAX_ZOOM[object.kind] ?? OTHER_ZOOM,
  };
}
