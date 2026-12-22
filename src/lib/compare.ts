// Versionsvergleich: Bild B so auf Bild A legen, dass dieselben Sterne übereinanderliegen. Grundlage sind die
// Himmelskoordinaten beider Bilder, deshalb klappt es auch bei anderem Zuschnitt, gedreht oder in anderer Größe.

import { imageToSky, resized, skyToImage, type Wcs } from "./sky/wcs";

/** Canvas-Transformation `[a, b, c, d, e, f]`: Bildpunkt (u, v) von B landet bei (a·u + c·v + e, b·u + d·v + f) in A. */
export type Affine = [number, number, number, number, number, number];

export interface Alignment {
  transform: Affine;
  /** Größte Abweichung der Stützpunkte in Pixeln von A, ein Maß für die Güte (Verzerrung, SIP). */
  residual: number;
  /** Anteil von A, den B abdeckt, 0 bis 1 (aus einem Raster geschätzt). */
  overlap: number;
}

/**
 * Passt eine affine Abbildung von B nach A an, über je ein 7 × 7-Raster in A und B. `null`, wenn sich die Bilder nicht
 * überlappen oder die Koordinaten fehlen.
 */
export function align(
  wcsA: Wcs,
  sizeA: [number, number],
  wcsB: Wcs,
  sizeB: [number, number],
): Alignment | null {
  const a = resized(wcsA, sizeA[0], sizeA[1]);
  const b = resized(wcsB, sizeB[0], sizeB[1]);
  const all: { x: number; y: number; u: number; v: number }[] = [];
  const shared: typeof all = [];
  const steps = 7;
  let inside = 0;
  for (let i = 0; i < steps; i++) {
    for (let j = 0; j < steps; j++) {
      const x = ((i + 0.5) / steps) * sizeA[0];
      const y = ((j + 0.5) / steps) * sizeA[1];
      const [ra, dec] = imageToSky(a, x, y);
      const point = skyToImage(b, ra, dec);
      if (!point) continue;
      const [u, v] = point;
      all.push({ x, y, u, v });
      if (u >= 0 && v >= 0 && u <= sizeB[0] && v <= sizeB[1]) {
        inside += 1;
        shared.push({ x, y, u, v });
      }
    }
  }
  // Dasselbe von B aus: Ein kleiner Ausschnitt fiele sonst zwischen die Stützpunkte eines großen Mosaiks.
  for (let i = 0; i < steps; i++) {
    for (let j = 0; j < steps; j++) {
      const u = ((i + 0.5) / steps) * sizeB[0];
      const v = ((j + 0.5) / steps) * sizeB[1];
      const point = skyToImage(a, ...imageToSky(b, u, v));
      if (point && point[0] >= 0 && point[1] >= 0 && point[0] <= sizeA[0] && point[1] <= sizeA[1]) {
        shared.push({ x: point[0], y: point[1], u, v });
      }
    }
  }
  if (!shared.length) return null;
  // Angepasst wird, wo beide Bilder Himmel haben. Weit draußen weichen Verzerrungen ab, die niemand sieht.
  const pairs = shared.length >= 9 ? shared : [...shared, ...all];
  if (pairs.length < 3) return null;

  // Kleinste Quadrate getrennt für x und y: x = a·u + c·v + e, y = b·u + d·v + f.
  const solveFor = (target: (pair: (typeof pairs)[number]) => number): [number, number, number] | null => {
    let [suu, suv, su, svv, sv, n, sut, svt, st] = [0, 0, 0, 0, 0, 0, 0, 0, 0];
    for (const pair of pairs) {
      const t = target(pair);
      suu += pair.u * pair.u;
      suv += pair.u * pair.v;
      su += pair.u;
      svv += pair.v * pair.v;
      sv += pair.v;
      n += 1;
      sut += pair.u * t;
      svt += pair.v * t;
      st += t;
    }
    return solve3([
      [suu, suv, su, sut],
      [suv, svv, sv, svt],
      [su, sv, n, st],
    ]);
  };
  const rowX = solveFor((pair) => pair.x);
  const rowY = solveFor((pair) => pair.y);
  if (!rowX || !rowY) return null;
  const transform: Affine = [rowX[0], rowY[0], rowX[1], rowY[1], rowX[2], rowY[2]];
  let residual = 0;
  for (const pair of pairs) {
    const x = transform[0] * pair.u + transform[2] * pair.v + transform[4];
    const y = transform[1] * pair.u + transform[3] * pair.v + transform[5];
    residual = Math.max(residual, Math.hypot(x - pair.x, y - pair.y));
  }
  return { transform, residual, overlap: inside / (steps * steps) };
}

/** Löst ein 3 × 3-System (erweiterte Matrix) mit Pivotsuche. */
function solve3(matrix: number[][]): [number, number, number] | null {
  const m = matrix.map((row) => [...row]);
  for (let col = 0; col < 3; col++) {
    let pivot = col;
    for (let row = col + 1; row < 3; row++) if (Math.abs(m[row]![col]!) > Math.abs(m[pivot]![col]!)) pivot = row;
    if (Math.abs(m[pivot]![col]!) < 1e-12) return null;
    [m[col], m[pivot]] = [m[pivot]!, m[col]!];
    for (let row = 0; row < 3; row++) {
      if (row === col) continue;
      const factor = m[row]![col]! / m[col]![col]!;
      const target = m[row]!;
      for (let k = col; k < 4; k++) target[k] = target[k]! - factor * m[col]![k]!;
    }
  }
  return [m[0]![3]! / m[0]![0]!, m[1]![3]! / m[1]![1]!, m[2]![3]! / m[2]![2]!];
}
