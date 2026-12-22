// Blick auf die Himmelskugel: Umrechnung zwischen Himmel und Bildschirm, ohne WebGL und ohne DOM.
//
// Orthografische Projektion (SIN), von innen gesehen: Norden oben, Osten links. Ganz hinausgezoomt steht die halbe
// Himmelskugel als Scheibe im Bild. Das Bildfeld zählt waagrecht in Grad. Über 180° gibt es nichts mehr zu sehen,
// größere Werte schieben die Scheibe nur weiter weg.

import type { Point, Sky } from "./wcs";

export type Vector = [x: number, y: number, z: number];

const DEG = Math.PI / 180;
/** So viel Abstand (in Kugelradien) kostet jedes Grad über 180 */
const BEYOND = 0.02;
export const MIN_FOV = 0.05;

export function vectorOf(ra: number, dec: number): Vector {
  const cos = Math.cos(dec * DEG);
  return [cos * Math.cos(ra * DEG), cos * Math.sin(ra * DEG), Math.sin(dec * DEG)];
}

export function skyOf([x, y, z]: Vector): Sky {
  const ra = Math.atan2(y, x) / DEG;
  return [ra < 0 ? ra + 360 : ra, Math.atan2(z, Math.hypot(x, y)) / DEG];
}

export const dot = (a: Vector, b: Vector) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

export const cross = (a: Vector, b: Vector): Vector => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];

export function unit([x, y, z]: Vector): Vector {
  const length = Math.hypot(x, y, z);
  return [x / length, y / length, z / length];
}

/** Winkel in Grad, auch für sehr kleine Abstände genau */
export function angleDeg(a: Vector, b: Vector): number {
  return Math.atan2(Math.hypot(...cross(a, b)), dot(a, b)) / DEG;
}

/** Halbe Bildbreite in Kugelradien */
export function halfWidthOf(fov: number): number {
  return fov <= 180 ? Math.sin((fov / 2) * DEG) : 1 + (fov - 180) * BEYOND;
}

export function fovOf(halfWidth: number): number {
  return halfWidth <= 1 ? (Math.asin(halfWidth) / DEG) * 2 : 180 + (halfWidth - 1) / BEYOND;
}

export class Camera {
  width = 1;
  height = 1;
  ra: number;
  dec: number;
  /** Positionswinkel (von Nord über Ost), der am Bildschirm oben steht */
  up = 0;
  halfWidth: number;
  forward: Vector = [1, 0, 0];
  right: Vector = [0, 1, 0];
  top: Vector = [0, 0, 1];

  constructor(ra: number, dec: number, fov: number) {
    this.ra = ra;
    this.dec = dec;
    this.halfWidth = halfWidthOf(Math.max(MIN_FOV, fov));
    this.#orient();
  }

  get fov(): number {
    return fovOf(this.halfWidth);
  }

  /** Pixel je Kugelradius */
  get scale(): number {
    return this.width / 2 / this.halfWidth;
  }

  /** Winkel von der Mitte bis in die Bildecke in Grad, höchstens 90 */
  get reach(): number {
    const corner = Math.hypot(this.width, this.height) / 2 / this.scale;
    return corner >= 1 ? 90 : Math.asin(corner) / DEG;
  }

  resize(width: number, height: number): void {
    this.width = Math.max(1, width);
    this.height = Math.max(1, height);
    this.zoomTo(this.halfWidth);
  }

  /** Höchstens so weit hinaus, dass um die ganze Kugel etwas Rand bleibt */
  zoomTo(halfWidth: number): void {
    const widest = 1.12 * Math.max(1, this.width / this.height);
    this.halfWidth = Math.min(widest, Math.max(halfWidthOf(MIN_FOV), halfWidth));
  }

  moveTo(ra: number, dec: number): void {
    this.ra = ((ra % 360) + 360) % 360;
    this.dec = Math.min(90, Math.max(-90, dec));
    this.#orient();
  }

  setUp(positionAngle: number): void {
    this.up = positionAngle;
    this.#orient();
  }

  #orient(): void {
    const [ra, dec, up] = [this.ra * DEG, this.dec * DEG, this.up * DEG];
    this.forward = vectorOf(this.ra, this.dec);
    const east: Vector = [-Math.sin(ra), Math.cos(ra), 0];
    const north: Vector = [-Math.sin(dec) * Math.cos(ra), -Math.sin(dec) * Math.sin(ra), Math.cos(dec)];
    const [cos, sin] = [Math.cos(up), Math.sin(up)];
    this.top = [north[0] * cos + east[0] * sin, north[1] * cos + east[1] * sin, north[2] * cos + east[2] * sin];
    this.right = [north[0] * sin - east[0] * cos, north[1] * sin - east[1] * cos, north[2] * sin - east[2] * cos];
  }

  /** Lage in Pixeln, `null` auf der abgewandten Seite */
  project(place: Vector): Point | null {
    if (dot(place, this.forward) <= 0) return null;
    const { scale } = this;
    return [this.width / 2 + dot(place, this.right) * scale, this.height / 2 - dot(place, this.top) * scale];
  }

  /** Richtung unter einem Pixel, `null` neben der Kugel. Mit `clamp` zählt dort der nächste Punkt am Rand. */
  direction(x: number, y: number, clamp = false): Vector | null {
    const { scale, forward, right, top } = this;
    let a = (x - this.width / 2) / scale;
    let b = (this.height / 2 - y) / scale;
    const radius = Math.hypot(a, b);
    if (radius > 0.995 && clamp) {
      a *= 0.995 / radius;
      b *= 0.995 / radius;
    } else if (radius > 1) {
      return null;
    }
    const c = Math.sqrt(Math.max(0, 1 - a * a - b * b));
    return [
      c * forward[0] + a * right[0] + b * top[0],
      c * forward[1] + a * right[1] + b * top[1],
      c * forward[2] + a * right[2] + b * top[2],
    ];
  }

  /**
   * Dreht den Blick so, dass `place` unter dem Pixel liegt. Norden (bzw. `up`) bleibt dabei oben, deshalb braucht es
   * ein paar Schritte. Direkt am Pol gibt es keine genaue Lösung, dort bleibt ein kleiner Rest.
   */
  hold(place: Vector, x: number, y: number): void {
    for (let step = 0; step < 6; step++) {
      const under = this.direction(x, y, true);
      if (!under) return;
      const axis = cross(under, place);
      const sine = Math.hypot(...axis);
      if (sine < 1e-10) return;
      const angle = Math.atan2(sine, dot(under, place));
      const k: Vector = [axis[0] / sine, axis[1] / sine, axis[2] / sine];
      const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
      const f = this.forward;
      const kf = cross(k, f);
      const along = dot(k, f) * (1 - cos);
      this.moveTo(...skyOf([f[0] * cos + kf[0] * sin + k[0] * along, f[1] * cos + kf[1] * sin + k[1] * along, f[2] * cos + kf[2] * sin + k[2] * along]));
    }
  }
}
