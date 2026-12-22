import { describe, expect, it } from "vitest";
import { separationDeg, type Sky } from "../sky/wcs";
import {
  S30_PRO,
  dragged,
  formatDec,
  formatRa,
  insidePlan,
  outline,
  panels,
  parsePosition,
  planSize,
  positionAngle,
  suggestPlan,
  type FieldOfView,
  type FramePlan,
} from "./rahmen";

const DEG = Math.PI / 180;

/** Kürzester Winkelabstand zweier Winkel in Grad (0..180), auch über 0°/360° hinweg. */
function angleDiffDeg(a: number, b: number): number {
  const diff = Math.abs(a - b) % 360;
  return diff > 180 ? 360 - diff : diff;
}

/** Erwarteter Winkelabstand zweier Punkte `(xi, eta)` (in Grad) der Tangentialebene auf der Einheitskugel. */
function tanSeparationDeg(xi1Deg: number, eta1Deg: number, xi2Deg: number, eta2Deg: number): number {
  const x1 = xi1Deg * DEG;
  const y1 = eta1Deg * DEG;
  const x2 = xi2Deg * DEG;
  const y2 = eta2Deg * DEG;
  const len1 = Math.hypot(1, x1, y1);
  const len2 = Math.hypot(1, x2, y2);
  const cos = (1 + x1 * x2 + y1 * y2) / (len1 * len2);
  return Math.acos(Math.min(1, Math.max(-1, cos))) / DEG;
}

function expectValidSky(sky: Sky): void {
  expect(Number.isFinite(sky[0])).toBe(true);
  expect(Number.isFinite(sky[1])).toBe(true);
  expect(sky[0]).toBeGreaterThanOrEqual(0);
  expect(sky[0]).toBeLessThan(360);
  expect(sky[1]).toBeGreaterThanOrEqual(-90);
  expect(sky[1]).toBeLessThanOrEqual(90);
}

describe("Rahmen und Mosaik", () => {
  it("legt ein einzelnes ungedrehtes Feld mit Osten links und Norden oben an", () => {
    const plan: FramePlan = { center: [120, 20], rotation: 0, columns: 1, rows: 1, overlap: 0.15 };
    const list = panels(plan, S30_PRO);
    expect(list).toHaveLength(1);
    const panel = list[0];
    expect(panel).toBeDefined();
    if (panel === undefined) return;

    expect(panel.column).toBe(0);
    expect(panel.row).toBe(0);
    expect(separationDeg(panel.center, plan.center)).toBeLessThan(1e-12);

    const [tl, tr, br, bl] = panel.corners;
    for (const corner of panel.corners) expectValidSky(corner);

    // Oben ist nördlicher als unten, links (Osten) hat größere RA als rechts (Westen).
    expect(tl[1]).toBeGreaterThan(plan.center[1]);
    expect(tr[1]).toBeGreaterThan(plan.center[1]);
    expect(bl[1]).toBeLessThan(plan.center[1]);
    expect(br[1]).toBeLessThan(plan.center[1]);
    expect(tl[0]).toBeGreaterThan(tr[0]);
    expect(bl[0]).toBeGreaterThan(br[0]);

    // Abstand der Ecken zur Mitte und zueinander stimmt mit der Tangentialebene überein.
    const hw = S30_PRO.width / 2;
    const hh = S30_PRO.height / 2;
    const expectedCenterDist = tanSeparationDeg(0, 0, hw, hh);
    for (const corner of panel.corners) {
      expect(Math.abs(separationDeg(plan.center, corner) - expectedCenterDist)).toBeLessThan(1e-9);
    }
    expect(Math.abs(separationDeg(tl, tr) - tanSeparationDeg(hw, hh, -hw, hh))).toBeLessThan(1e-9);
    expect(Math.abs(separationDeg(tr, br) - tanSeparationDeg(-hw, hh, -hw, -hh))).toBeLessThan(1e-9);
    expect(Math.abs(separationDeg(tl, br) - tanSeparationDeg(hw, hh, -hw, -hh))).toBeLessThan(1e-9);

    // Bei einem 1° × 2°-Feld weicht die Kugel kaum von der Tangentialebene ab (< 0,001°).
    const smallField: FieldOfView = { width: 1, height: 2 };
    const [stl, str, sbr, sbl] = outline(plan, smallField);
    expect(Math.abs(separationDeg(stl, str) - smallField.width)).toBeLessThan(0.001);
    expect(Math.abs(separationDeg(str, sbr) - smallField.height)).toBeLessThan(0.001);
    expect(Math.abs(separationDeg(sbr, sbl) - smallField.width)).toBeLessThan(0.001);
    expect(Math.abs(separationDeg(sbl, stl) - smallField.height)).toBeLessThan(0.001);

    // `outline` stimmt für ein Feld exakt mit den Panel-Ecken überein.
    const out = outline(plan, S30_PRO);
    for (let i = 0; i < 4; i++) {
      const a = out[i];
      const b = panel.corners[i];
      expect(a).toBeDefined();
      expect(b).toBeDefined();
      if (a === undefined || b === undefined) continue;
      expect(separationDeg(a, b)).toBeLessThan(1e-12);
    }
  });

  it("baut ein 2 × 3-Mosaik mit 20 % Überlappung in der richtigen Reihenfolge und Größe", () => {
    const plan: FramePlan = { center: [80, 10], rotation: 0, columns: 2, rows: 3, overlap: 0.2 };
    const [totalW, totalH] = planSize(plan, S30_PRO);
    expect(totalW).toBeCloseTo(S30_PRO.width * (1 + 1 * 0.8), 9);
    expect(totalH).toBeCloseTo(S30_PRO.height * (1 + 2 * 0.8), 9);

    const list = panels(plan, S30_PRO);
    expect(list).toHaveLength(6);
    expect(list.map((p) => [p.column, p.row])).toEqual([
      [0, 0],
      [1, 0],
      [0, 1],
      [1, 1],
      [0, 2],
      [1, 2],
    ]);

    const stepX = S30_PRO.width * 0.8;
    const stepY = S30_PRO.height * 0.8;

    // Waagerechter Abstand in der mittleren Zeile (eta = 0).
    const midLeft = list[2];
    const midRight = list[3];
    expect(midLeft).toBeDefined();
    expect(midRight).toBeDefined();
    if (midLeft === undefined || midRight === undefined) return;
    expect(Math.abs(separationDeg(midLeft.center, midRight.center) - tanSeparationDeg(stepX / 2, 0, -stepX / 2, 0))).toBeLessThan(1e-9);
    expect(Math.abs(separationDeg(midLeft.center, midRight.center) - stepX)).toBeLessThan(0.001);

    // Senkrechter Abstand benachbarter Zeilen in derselben Spalte.
    const topLeft = list[0];
    const bottomLeft = list[4];
    expect(topLeft).toBeDefined();
    expect(bottomLeft).toBeDefined();
    if (topLeft === undefined || bottomLeft === undefined) return;
    const expectedVert = tanSeparationDeg(stepX / 2, stepY, stepX / 2, 0);
    expect(Math.abs(separationDeg(topLeft.center, midLeft.center) - expectedVert)).toBeLessThan(1e-9);
    expect(Math.abs(separationDeg(midLeft.center, bottomLeft.center) - expectedVert)).toBeLessThan(1e-9);

    // Äußere Ecken der Eck-Panels fallen auf `outline`.
    const out = outline(plan, S30_PRO);
    const topRight = list[1];
    const bottomRight = list[5];
    expect(topRight).toBeDefined();
    expect(bottomRight).toBeDefined();
    if (topRight === undefined || bottomRight === undefined) return;
    expect(separationDeg(topLeft.corners[0], out[0])).toBeLessThan(1e-12);
    expect(separationDeg(topRight.corners[1], out[1])).toBeLessThan(1e-12);
    expect(separationDeg(bottomRight.corners[2], out[2])).toBeLessThan(1e-12);
    expect(separationDeg(bottomLeft.corners[3], out[3])).toBeLessThan(1e-12);
  });

  it("begrenzt unsinnige Werte auf den nächsten erlaubten Bereich", () => {
    const weird: FramePlan = {
      center: [10, 20],
      rotation: Number.NaN,
      columns: 0,
      rows: 15,
      overlap: 0.9,
    };
    const [w, h] = planSize(weird, S30_PRO);
    expect(w).toBeCloseTo(S30_PRO.width, 9);
    expect(h).toBeCloseTo(S30_PRO.height * (1 + 9 * 0.5), 9);
    expect(panels(weird, S30_PRO)).toHaveLength(10);

    const fractional: FramePlan = {
      center: [10, 20],
      rotation: 0,
      columns: 2.6,
      rows: Number.NaN,
      overlap: -0.3,
    };
    expect(panels(fractional, S30_PRO)).toHaveLength(3);
    const [fw, fh] = planSize(fractional, S30_PRO);
    expect(fw).toBeCloseTo(S30_PRO.width * 3, 9);
    expect(fh).toBeCloseTo(S30_PRO.height, 9);
  });

  it("dreht den Rahmen um 90° (Oberkante Osten) und 180° (Oberkante Süden)", () => {
    const center: Sky = [150, 0];
    const base: FramePlan = { center, rotation: 0, columns: 1, rows: 1, overlap: 0.15 };
    const rot90: FramePlan = { ...base, rotation: 90 };
    const rot180: FramePlan = { ...base, rotation: 180 };

    const c0 = outline(base, S30_PRO);
    const c90 = outline(rot90, S30_PRO);
    const c180 = outline(rot180, S30_PRO);

    // Bei 90° liegt die Oberkante (tl, tr) im Osten (größere RA als die Unterkante bl, br).
    expect(c90[0][0]).toBeGreaterThan(center[0]);
    expect(c90[1][0]).toBeGreaterThan(center[0]);
    expect(c90[2][0]).toBeLessThan(center[0]);
    expect(c90[3][0]).toBeLessThan(center[0]);
    // Rechte Kante (tr, br) liegt bei 90° im Norden, linke Kante (tl, bl) im Süden.
    expect(c90[1][1]).toBeGreaterThan(center[1]);
    expect(c90[0][1]).toBeLessThan(center[1]);
    // Ost-West-Spannweite ist jetzt `height`, Nord-Süd ist `width`.
    expect(Math.abs(separationDeg(c90[0], c90[3]) - tanSeparationDeg(S30_PRO.height / 2, -S30_PRO.width / 2, -S30_PRO.height / 2, -S30_PRO.width / 2))).toBeLessThan(1e-9);
    expect(Math.abs(separationDeg(c90[0], c90[1]) - tanSeparationDeg(S30_PRO.height / 2, -S30_PRO.width / 2, S30_PRO.height / 2, S30_PRO.width / 2))).toBeLessThan(1e-9);

    // Bei 180° tauschen die Ecken diagonal.
    expect(separationDeg(c180[0], c0[2])).toBeLessThan(1e-12);
    expect(separationDeg(c180[1], c0[3])).toBeLessThan(1e-12);
    expect(separationDeg(c180[2], c0[0])).toBeLessThan(1e-12);
    expect(separationDeg(c180[3], c0[1])).toBeLessThan(1e-12);
  });

  it("rechnet über RA 0° hinweg und nahe dem Nordpol richtig", () => {
    const acrossZero: FramePlan = { center: [0.1, 15], rotation: 0, columns: 1, rows: 1, overlap: 0.15 };
    const [tl, tr, br, bl] = outline(acrossZero, S30_PRO);
    for (const c of [tl, tr, br, bl]) expectValidSky(c);
    // Osten (links) liegt positiv bei ~1,2°, Westen (rechts) wickelt über 0° auf ~358,9°.
    expect(tl[0]).toBeGreaterThan(0.5);
    expect(tl[0]).toBeLessThan(5);
    expect(tr[0]).toBeGreaterThan(355);
    expect(insidePlan(acrossZero, S30_PRO, [0, 15])).toBe(true);
    expect(insidePlan(acrossZero, S30_PRO, [359.5, 15])).toBe(true);

    const nearPole: FramePlan = { center: [20, 89.5], rotation: 0, columns: 1, rows: 1, overlap: 0.15 };
    const poleCorners = outline(nearPole, S30_PRO);
    for (const c of poleCorners) expectValidSky(c);
    // Der Nordpol liegt 0,5° nördlich der Mitte, also klar im 3,925° hohen Feld.
    expect(insidePlan(nearPole, S30_PRO, [0, 90])).toBe(true);
    for (const c of poleCorners) {
      expect(insidePlan(nearPole, S30_PRO, c)).toBe(true);
    }
    // Die Oberkante überschreitet den Nordpol; ihre Mitte landet bei RA ≈ 200° (Gegenseite).
    const topCenter = panels({ center: [20, 89.5], rotation: 0, columns: 1, rows: 3, overlap: 0 }, { width: 1, height: 1 })[0];
    expect(topCenter).toBeDefined();
    if (topCenter !== undefined) {
      expect(angleDiffDeg(topCenter.center[0], 200)).toBeLessThan(1e-6);
      expect(topCenter.center[1]).toBeCloseTo(89.5, 2);
    }
  });

  it("prüft insidePlan an Ecken, Mitte, knapp außerhalb und auf der Gegenseite", () => {
    const plan: FramePlan = { center: [45, 30], rotation: 35, columns: 2, rows: 2, overlap: 0.2 };
    const corners = outline(plan, S30_PRO);

    expect(insidePlan(plan, S30_PRO, plan.center)).toBe(true);
    for (const corner of corners) {
      expect(insidePlan(plan, S30_PRO, corner)).toBe(true);
    }

    // Punkt genau auf der Rückseite der Himmelskugel.
    expect(insidePlan(plan, S30_PRO, [225, -30])).toBe(false);
    // Punkt 90° entfernt.
    expect(insidePlan(plan, S30_PRO, [135, 0])).toBe(false);

    // Knapp außerhalb an allen vier Seiten eines ungedrehten Felds.
    const straight: FramePlan = { center: [100, 0], rotation: 0, columns: 1, rows: 1, overlap: 0.15 };
    const hw = S30_PRO.width / 2;
    const hh = S30_PRO.height / 2;
    expect(insidePlan(straight, S30_PRO, [100 + hw + 0.01, 0])).toBe(false);
    expect(insidePlan(straight, S30_PRO, [100 - hw - 0.01, 0])).toBe(false);
    expect(insidePlan(straight, S30_PRO, [100, hh + 0.01])).toBe(false);
    expect(insidePlan(straight, S30_PRO, [100, -hh - 0.01])).toBe(false);
    expect(insidePlan(straight, S30_PRO, [100 + hw - 0.01, 0])).toBe(true);
    expect(insidePlan(straight, S30_PRO, [100, hh - 0.01])).toBe(true);
  });

  it("berechnet positionAngle für alle Himmelsrichtungen und am Pol", () => {
    const origin: Sky = [100, 0];
    expect(angleDiffDeg(positionAngle(origin, [100, 5]), 0)).toBeLessThan(1e-9);
    expect(angleDiffDeg(positionAngle(origin, [105, 0]), 90)).toBeLessThan(1e-9);
    expect(angleDiffDeg(positionAngle(origin, [100, -5]), 180)).toBeLessThan(1e-9);
    expect(angleDiffDeg(positionAngle(origin, [95, 0]), 270)).toBeLessThan(1e-9);

    // Über RA 0° hinweg.
    expect(angleDiffDeg(positionAngle([359, 0], [1, 0]), 90)).toBeLessThan(1e-9);
    expect(angleDiffDeg(positionAngle([1, 0], [359, 0]), 270)).toBeLessThan(1e-9);

    // Gleiche Punkte: exakt 0.
    expect(positionAngle(origin, origin)).toBe(0);

    // Am Pol endlich und in 0..360.
    const paPole = positionAngle([0, 90], [45, 80]);
    expect(Number.isFinite(paPole)).toBe(true);
    expect(paPole).toBeGreaterThanOrEqual(0);
    expect(paPole).toBeLessThan(360);
    expect(positionAngle([0, 90], [0, 90])).toBe(0);
  });

  it("verschiebt die Mitte mit dragged per kürzester Kugeldrehung", () => {
    const center: Sky = [50, 25];
    const from: Sky = [52, 26];
    const to: Sky = [60, 32];

    // `from` selbst landet exakt auf `to`.
    const movedFrom = dragged(from, from, to);
    expectValidSky(movedFrom);
    expect(separationDeg(movedFrom, to)).toBeLessThan(1e-11);

    // Der Abstand zwischen `center` und `from` bleibt nach dem Ziehen als Abstand zu `to` erhalten.
    const movedCenter = dragged(center, from, to);
    expectValidSky(movedCenter);
    expect(Math.abs(separationDeg(movedCenter, to) - separationDeg(center, from))).toBeLessThan(1e-11);

    // Ziehen über RA 0° hinweg.
    const wrapped = dragged([359.5, 0], [359, 0], [1, 0]);
    expectValidSky(wrapped);
    expect(angleDiffDeg(wrapped[0], 1.5)).toBeLessThan(1e-9);
    expect(Math.abs(wrapped[1])).toBeLessThan(1e-9);

    // Gleiche Punkte ändern nichts.
    expect(dragged(center, from, from)).toEqual(center);

    // Gegenpunkte liefern etwas Endliches und bringen `from` auf `to`.
    const antiCenter = dragged(center, [10, 20], [190, -20]);
    expectValidSky(antiCenter);
    const antiFrom = dragged([10, 20], [10, 20], [190, -20]);
    expectValidSky(antiFrom);
    expect(separationDeg(antiFrom, [190, -20])).toBeLessThan(1e-9);

    const poleAnti = dragged([40, 10], [0, 90], [0, -90]);
    expectValidSky(poleAnti);
  });

  it("schlägt passende Rahmen und Mosaike für typische Objekte vor", () => {
    const center: Sky = [10, 41];

    // M 13 (20′): einzelnes ungedrehtes Feld.
    const m13 = suggestPlan(center, [20, 20], null, S30_PRO);
    expect(m13).toEqual({ center, rotation: 0, columns: 1, rows: 1, overlap: 0.15 });

    // M 31 (178′ × 63′, Winkel 35°): gedreht passt sie in 1 × 1, ungedreht bräuchte sie 2 × 1.
    const m31 = suggestPlan([10.6847, 41.269], [178, 63], 35, S30_PRO);
    expect(m31.columns).toBe(1);
    expect(m31.rows).toBe(1);
    expect(m31.rotation).toBeCloseTo(35, 9);

    // Winkel >= 180 oder negativ werden auf 0..180 abgebildet.
    expect(suggestPlan([10.6847, 41.269], [178, 63], 215, S30_PRO).rotation).toBeCloseTo(35, 9);
    expect(suggestPlan([10.6847, 41.269], [178, 63], -145, S30_PRO).rotation).toBeCloseTo(35, 9);

    // Kleines Objekt mit Winkel: Drehen spart kein Feld, also bleibt rotation 0.
    const smallTilted = suggestPlan(center, [30, 15], 35, S30_PRO);
    expect(smallTilted.columns).toBe(1);
    expect(smallTilted.rows).toBe(1);
    expect(smallTilted.rotation).toBe(0);

    // Mosaik, das 90° gedreht bzgl. `angle` Felder spart (5,5° × 3,0° bei 45° → 3 × 1 mit 135°).
    const longTilted = suggestPlan(center, [275, 150], 45, S30_PRO);
    expect(longTilted.columns).toBe(3);
    expect(longTilted.rows).toBe(1);
    expect(longTilted.rotation).toBeCloseTo(135, 9);

    // NGC 7000 (120′ × 100′ → 2,4° × 2,0°): passt in ein Feld.
    const ngc7000 = suggestPlan([314.7, 44.3], [120, 100], null, S30_PRO);
    expect(ngc7000.columns).toBe(1);
    expect(ngc7000.rows).toBe(1);
    expect(ngc7000.rotation).toBe(0);

    // Cirrusnebel (180′ × 160′ → 3,6° × 3,2°): 2 × 1 Felder.
    const veil = suggestPlan([312, 30.7], [180, 160], null, S30_PRO);
    expect(veil.columns * veil.rows).toBe(2);
    expect(veil.columns).toBe(2);
    expect(veil.rows).toBe(1);
    expect(veil.rotation).toBe(0);

    // Sehr großes Objekt (20°): fällt auf das Maximum 4 × 4 zurück.
    const huge = suggestPlan(center, [1200, 1200], null, S30_PRO);
    expect(huge.columns).toBe(4);
    expect(huge.rows).toBe(4);
    expect(huge.rotation).toBe(0);

    // Ohne Größe: ein einzelnes Feld, ungedreht.
    const unknown = suggestPlan(center, null, 35, S30_PRO);
    expect(unknown).toEqual({ center, rotation: 0, columns: 1, rows: 1, overlap: 0.15 });
  });
});

describe("Formatieren und Parsen von Himmelskoordinaten", () => {
  it("formatiert RA auf volle Sekunden ohne 60s und ohne führende Null bei Stunden", () => {
    expect(formatRa(314.6958)).toBe("20h 58m 47s");
    expect(formatRa(0)).toBe("0h 00m 00s");
    expect(formatRa(359.99999)).toBe("0h 00m 00s");
    expect(formatRa(-15)).toBe("23h 00m 00s");
    expect(formatRa(15 * (1 + 59 / 60 + 59.9 / 3600))).toBe("2h 00m 00s");
  });

  it("formatiert Dec mit echtem Minuszeichen und gerundet auf Bogensekunden", () => {
    expect(formatDec(44.33)).toBe("+44° 19′ 48″");
    expect(formatDec(-5.3911)).toBe("−5° 23′ 28″");
    expect(formatDec(-0.001)).toBe("−0° 00′ 04″");
    expect(formatDec(0)).toBe("+0° 00′ 00″");
    expect(formatDec(59.9999999)).toBe("+60° 00′ 00″");
    expect(formatDec(-90)).toBe("−90° 00′ 00″");
  });

  it("liest alle dokumentierten Positionsformate einschließlich typografischer Zeichen", () => {
    const cases: readonly [string, Sky, number][] = [
      ["20h 58m 47s +44° 19' 48\"", [314.6958333333, 44.33], 1e-4],
      ["20h 58m 47s +44° 19′ 48″", [314.6958333333, 44.33], 1e-4],
      ["20h 58m 47s 44° 19' 48\"", [314.6958333333, 44.33], 1e-4],
      ["20h 58m 47s −5° 23′ 28″", [314.6958333333, -5.3911111111], 1e-4],
      ["20h 58m 47s -0° 00' 04\"", [314.6958333333, -4 / 3600], 1e-6],
      ["20h 58m 47s −0° 00′ 04″", [314.6958333333, -4 / 3600], 1e-6],
      ["20:58:47 +44:19:48", [314.6958333333, 44.33], 1e-4],
      ["20:58:47 -05:23:28", [314.6958333333, -5.3911111111], 1e-4],
      ["20:58:47 44:19:48", [314.6958333333, 44.33], 1e-4],
      ["20 58 47 +44 19 48", [314.6958333333, 44.33], 1e-4],
      ["20 58 47 44 19 48", [314.6958333333, 44.33], 1e-4],
      ["20 58 47 −5 23 28", [314.6958333333, -5.3911111111], 1e-4],
      ["314.6958 44.33", [314.6958, 44.33], 1e-9],
      ["314.6958, 44.33", [314.6958, 44.33], 1e-9],
      ["314,6958 44,33", [314.6958, 44.33], 1e-9],
      ["314,6958; 44,33", [314.6958, 44.33], 1e-9],
      ["314,6958; −5,3911", [314.6958, -5.3911], 1e-9],
      ["0 0", [0, 0], 1e-9],
    ];

    for (const [input, expected, tol] of cases) {
      const parsed = parsePosition(input);
      expect(parsed, input).not.toBeNull();
      if (parsed === null) continue;
      expect(angleDiffDeg(parsed[0], expected[0]), input).toBeLessThan(tol);
      expect(Math.abs(parsed[1] - expected[1]), input).toBeLessThan(tol);
    }
  });

  it("lehnt unsinnige oder ungültige Positionen ab", () => {
    const invalid = [
      "",
      "   ",
      "M 31",
      "NGC 7000",
      "25h 00m 00s +10° 00' 00\"",
      "24h 00m 00s +10° 00' 00\"",
      "20h 61m 00s +10° 00' 00\"",
      "20h 00m 60s +10° 00' 00\"",
      "20h 00m 00s +91° 00' 00\"",
      "20h 00m 00s -91° 00' 00\"",
      "20h 00m 00s +90° 01' 00\"",
      "20:61:00 +10:00:00",
      "25:00:00 +10:00:00",
      "20 61 00 +10 00 00",
      "20 00 00 +91 00 00",
      "314.6958 91",
      "314.6958 -91",
      "360 0",
      "-10 20",
      "314,44",
      "314,6958, 44,33",
      "10 20 30",
    ];
    for (const input of invalid) {
      expect(parsePosition(input), input).toBeNull();
    }
  });

  it("rundet bei formatRa/formatDec hin und zurück über ein Raster auf höchstens 8″ genau", () => {
    const ras = [0, 0.05, 10.6847, 83.8221, 148.8882, 180, 270.1234, 314.6958, 359.9999];
    const decs = [-90, -89.5, -40.0918, -5.3911, -0.001, 0, 0.001, 41.269, 69.0653, 89.5, 90];

    for (const ra of ras) {
      for (const dec of decs) {
        const text = `${formatRa(ra)} ${formatDec(dec)}`;
        const parsed = parsePosition(text);
        expect(parsed, text).not.toBeNull();
        if (parsed === null) continue;
        expectValidSky(parsed);
        const errArcsec = separationDeg([ra, dec], parsed) * 3600;
        expect(errArcsec, text).toBeLessThanOrEqual(8);
      }
    }
  });
});
