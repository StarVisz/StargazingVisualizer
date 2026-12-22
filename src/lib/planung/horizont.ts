// Horizont am Himmel für den Zeitregler. Rust liefert je Nacht einen Rahmen aus Richtungen (`HorizonFrame`), nie den
// Standort. Für andere Uhrzeiten dreht ihn diese Datei um die Erdachse, ohne Rust zu fragen: Der Regler läuft so mit
// jedem Bild mit.

import type { Sky } from "../sky/wcs";

export type Vec3 = [x: number, y: number, z: number];

/** Wie `astro_plan::HorizonFrame`: Einheitsvektoren in J2000, x nach RA 0° Dec 0°, z zum Nordpol. */
export interface HorizonFrame {
  unixMs: number;
  east: Vec3;
  north: Vec3;
  up: Vec3;
  /** Himmelspol des Datums */
  axis: Vec3;
}

export interface Horizontal {
  /** Von Nord über Ost, 0 bis unter 360 */
  azimuth: number;
  altitude: number;
}

/** Drehung des Himmels je Millisekunde in Grad, wie in Rust. */
export const SIDEREAL_DEG_PER_MS = 360.98564736629 / 86_400_000;

const DEG = Math.PI / 180;

function wrapDegrees(angle: number): number {
  const rem = angle % 360;
  const wrapped = rem < 0 ? rem + 360 : rem;
  return wrapped >= 360 || wrapped === 0 ? 0 : wrapped;
}

function rotateAroundAxis(
  v: Vec3,
  ax: number,
  ay: number,
  az: number,
  cos: number,
  sin: number,
  oneMinusCos: number,
): Vec3 {
  const vx = v[0];
  const vy = v[1];
  const vz = v[2];
  const cx = ay * vz - az * vy;
  const cy = az * vx - ax * vz;
  const cz = ax * vy - ay * vx;
  const k = (ax * vx + ay * vy + az * vz) * oneMinusCos;
  return [vx * cos + cx * sin + ax * k, vy * cos + cy * sin + ay * k, vz * cos + cz * sin + az * k];
}

/** Der Rahmen zu einem anderen Zeitpunkt: alle Richtungen um `axis` gedreht (rechtshändig, später = weiter östlich). */
export function frameAt(frame: HorizonFrame, unixMs: number): HorizonFrame {
  const dt = unixMs - frame.unixMs;
  const axis: Vec3 = [frame.axis[0], frame.axis[1], frame.axis[2]];
  if (!Number.isFinite(dt) || dt === 0) {
    return {
      unixMs,
      east: [frame.east[0], frame.east[1], frame.east[2]],
      north: [frame.north[0], frame.north[1], frame.north[2]],
      up: [frame.up[0], frame.up[1], frame.up[2]],
      axis,
    };
  }
  const axLen = Math.hypot(axis[0], axis[1], axis[2]);
  if (!Number.isFinite(axLen) || axLen === 0) {
    return {
      unixMs,
      east: [frame.east[0], frame.east[1], frame.east[2]],
      north: [frame.north[0], frame.north[1], frame.north[2]],
      up: [frame.up[0], frame.up[1], frame.up[2]],
      axis,
    };
  }
  const ax = axis[0] / axLen;
  const ay = axis[1] / axLen;
  const az = axis[2] / axLen;
  const angle = SIDEREAL_DEG_PER_MS * dt * DEG;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const oneMinusCos = 1 - cos;
  return {
    unixMs,
    east: rotateAroundAxis(frame.east, ax, ay, az, cos, sin, oneMinusCos),
    north: rotateAroundAxis(frame.north, ax, ay, az, cos, sin, oneMinusCos),
    up: rotateAroundAxis(frame.up, ax, ay, az, cos, sin, oneMinusCos),
    axis,
  };
}

/** Stelle am Himmel (J2000) zu Azimut und Höhe. */
export function toSky(frame: HorizonFrame, azimuth: number, altitude: number): Sky {
  const azRad = azimuth * DEG;
  const altRad = altitude * DEG;
  const cosH = Math.cos(altRad);
  const wn = cosH * Math.cos(azRad);
  const we = cosH * Math.sin(azRad);
  const wu = Math.sin(altRad);
  const x = frame.north[0] * wn + frame.east[0] * we + frame.up[0] * wu;
  const y = frame.north[1] * wn + frame.east[1] * we + frame.up[1] * wu;
  const z = frame.north[2] * wn + frame.east[2] * we + frame.up[2] * wu;
  const ra = wrapDegrees(Math.atan2(y, x) / DEG);
  const dec = Math.atan2(z, Math.hypot(x, y)) / DEG;
  return [ra, dec];
}

/** Azimut und Höhe einer Stelle am Himmel (J2000). */
export function toHorizontal(frame: HorizonFrame, position: Sky): Horizontal {
  const raRad = position[0] * DEG;
  const decRad = position[1] * DEG;
  const cosDec = Math.cos(decRad);
  const vx = cosDec * Math.cos(raRad);
  const vy = cosDec * Math.sin(raRad);
  const vz = Math.sin(decRad);
  const n = vx * frame.north[0] + vy * frame.north[1] + vz * frame.north[2];
  const e = vx * frame.east[0] + vy * frame.east[1] + vz * frame.east[2];
  const u = vx * frame.up[0] + vy * frame.up[1] + vz * frame.up[2];
  return {
    azimuth: wrapDegrees(Math.atan2(e, n) / DEG),
    altitude: Math.atan2(u, Math.hypot(n, e)) / DEG,
  };
}
