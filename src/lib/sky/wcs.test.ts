import { describe, expect, it } from "vitest";
import testwerte from "./wcs-testwerte.json";
import {
  center,
  contains,
  fieldDeg,
  footprint,
  imageToSky,
  mirrored,
  northAngleDeg,
  pixelToSky,
  resized,
  scaleArcsec,
  separationDeg,
  skyToImage,
  skyToPixel,
  type Point,
  type SipTerm,
  type Sky,
  type Wcs,
} from "./wcs";

type PointToSkyProbe = [x: number, y: number, ra: number, dec: number];
type SkyToPointProbe = [ra: number, dec: number, point: Point | null];
type ContainsProbe = [ra: number, dec: number, expected: boolean];

interface Testfall {
  name: string;
  wcs: Wcs;
  image_to_sky: PointToSkyProbe[];
  sky_to_image: SkyToPointProbe[];
  pixel_to_sky: PointToSkyProbe[];
  sky_to_pixel: SkyToPointProbe[];
  center: Sky;
  scale_arcsec: number;
  field_deg: [number, number];
  north_angle_deg: number;
  mirrored: boolean;
  footprint_3: Sky[];
  contains: ContainsProbe[];
}

interface TestwerteDatei {
  faelle: Testfall[];
}

const daten = testwerte as unknown as TestwerteDatei;

const PIXEL_TOL = 1e-6;
const DEG_TOL = 1e-9;

function angleDiffDeg(a: number, b: number): number {
  const diff = Math.abs(a - b) % 360;
  return diff > 180 ? 360 - diff : diff;
}

function expectSkyClose(actual: Sky, expected: Sky, tolDeg = DEG_TOL): void {
  expect(actual[0]).toBeGreaterThanOrEqual(0);
  expect(actual[0]).toBeLessThan(360);
  expect(angleDiffDeg(actual[0], expected[0])).toBeLessThan(tolDeg);
  expect(Math.abs(actual[1] - expected[1])).toBeLessThan(tolDeg);
}

function expectPointClose(actual: Point | null, expected: Point | null, tolPx = PIXEL_TOL): void {
  if (expected === null) {
    expect(actual).toBeNull();
    return;
  }
  expect(actual).not.toBeNull();
  if (actual === null) return;
  expect(Math.abs(actual[0] - expected[0])).toBeLessThan(tolPx);
  expect(Math.abs(actual[1] - expected[1])).toBeLessThan(tolPx);
}

function expectSipTermsClose(actual: readonly SipTerm[], expected: readonly SipTerm[]): void {
  expect(actual.length).toBe(expected.length);
  for (let i = 0; i < expected.length; i++) {
    const a = actual[i];
    const e = expected[i];
    expect(a).toBeDefined();
    expect(e).toBeDefined();
    if (a === undefined || e === undefined) continue;
    expect(a[0]).toBe(e[0]);
    expect(a[1]).toBe(e[1]);
    expect(Math.abs(a[2] - e[2])).toBeLessThanOrEqual(1e-12 * Math.max(1, Math.abs(e[2])));
  }
}

/** Eigenständiges Test-WCS mit SIP (unabhängig von wcs-testwerte.json). */
function sampleSipWcs(): Wcs {
  return {
    width: 2160,
    height: 3840,
    crval: [79.1318535649741, 34.3421623014597],
    crpix: [1080.5, 1920.5],
    cd: [
      [-0.0010218145158314312, -1.6831586996218317e-5],
      [-1.6872143977958598e-5, 0.0010219733485641118],
    ],
    sip: {
      a: [
        [0, 2, 2.23791634562263e-9],
        [0, 3, -8.84122346392651e-13],
        [1, 1, -1.77881210679155e-8],
        [1, 2, -2.1509889315009e-10],
        [2, 0, -3.05513794639359e-10],
        [2, 1, -5.2462698493962e-12],
        [3, 0, -2.6773712334297e-10],
      ],
      b: [
        [0, 2, 1.71840557575117e-8],
        [0, 3, -2.43768004645794e-10],
        [1, 1, 1.05144596934814e-8],
        [1, 2, 9.48760288909045e-12],
        [2, 0, 7.30547310654356e-9],
        [2, 1, -2.03986304676415e-10],
        [3, 0, -2.01222046036168e-11],
      ],
    },
    top_down: false,
  };
}

describe("Abgleich mit Rust-Prüfwerten", () => {
  it("enthält alle erwarteten Prüffälle", () => {
    expect(daten.faelle.length).toBeGreaterThanOrEqual(11);
  });

  for (const fall of daten.faelle) {
    describe(fall.name, () => {
      it("stimmt bei imageToSky und skyToImage überein", () => {
        for (const probe of fall.image_to_sky) {
          expectSkyClose(imageToSky(fall.wcs, probe[0], probe[1]), [probe[2], probe[3]]);
        }
        let nullCount = 0;
        for (const probe of fall.sky_to_image) {
          if (probe[2] === null) nullCount++;
          expectPointClose(skyToImage(fall.wcs, probe[0], probe[1]), probe[2]);
        }
        expect(nullCount).toBeGreaterThanOrEqual(1);
      });

      it("stimmt bei pixelToSky und skyToPixel überein", () => {
        for (const probe of fall.pixel_to_sky) {
          expectSkyClose(pixelToSky(fall.wcs, probe[0], probe[1]), [probe[2], probe[3]]);
        }
        let nullCount = 0;
        for (const probe of fall.sky_to_pixel) {
          if (probe[2] === null) nullCount++;
          expectPointClose(skyToPixel(fall.wcs, probe[0], probe[1]), probe[2]);
        }
        expect(nullCount).toBeGreaterThanOrEqual(1);
      });

      it("stimmt bei Bildfeld-Kennwerten, footprint und contains überein", () => {
        expectSkyClose(center(fall.wcs), fall.center);
        expect(Math.abs(scaleArcsec(fall.wcs) - fall.scale_arcsec)).toBeLessThan(DEG_TOL);

        const field = fieldDeg(fall.wcs);
        expect(Math.abs(field[0] - fall.field_deg[0])).toBeLessThan(DEG_TOL);
        expect(Math.abs(field[1] - fall.field_deg[1])).toBeLessThan(DEG_TOL);

        expect(angleDiffDeg(northAngleDeg(fall.wcs), fall.north_angle_deg)).toBeLessThan(DEG_TOL);
        expect(mirrored(fall.wcs)).toBe(fall.mirrored);

        const actualFootprint = footprint(fall.wcs, 3);
        expect(actualFootprint.length).toBe(fall.footprint_3.length);
        for (let i = 0; i < fall.footprint_3.length; i++) {
          const a = actualFootprint[i];
          const e = fall.footprint_3[i];
          expect(a).toBeDefined();
          expect(e).toBeDefined();
          if (a === undefined || e === undefined) continue;
          expectSkyClose(a, e);
        }

        expect(fall.contains.length).toBe(3);
        for (const probe of fall.contains) {
          expect(contains(fall.wcs, probe[0], probe[1])).toBe(probe[2]);
        }
      });
    });
  }

  it("liefert für resized dieselbe Wcs-Struktur wie Rust", () => {
    const sipFall = daten.faelle.find((f) => f.name === "sip");
    const halfFall = daten.faelle.find((f) => f.name === "skaliert_halb");
    expect(sipFall).toBeDefined();
    expect(halfFall).toBeDefined();
    if (sipFall === undefined || halfFall === undefined) return;

    const actual = resized(sipFall.wcs, 1080, 1920);
    const expected = halfFall.wcs;

    expect(actual.width).toBe(expected.width);
    expect(actual.height).toBe(expected.height);
    expect(actual.top_down).toBe(expected.top_down);
    expectSkyClose(actual.crval, expected.crval, 1e-12);
    expectPointClose(actual.crpix, expected.crpix, 1e-9);
    expect(Math.abs(actual.cd[0][0] - expected.cd[0][0])).toBeLessThan(1e-12);
    expect(Math.abs(actual.cd[0][1] - expected.cd[0][1])).toBeLessThan(1e-12);
    expect(Math.abs(actual.cd[1][0] - expected.cd[1][0])).toBeLessThan(1e-12);
    expect(Math.abs(actual.cd[1][1] - expected.cd[1][1])).toBeLessThan(1e-12);

    expect(actual.sip).not.toBeNull();
    expect(expected.sip).not.toBeNull();
    if (actual.sip === null || expected.sip === null) return;
    expectSipTermsClose(actual.sip.a, expected.sip.a);
    expectSipTermsClose(actual.sip.b, expected.sip.b);
  });
});

describe("Eigenständige Prüfungen", () => {
  it("kehrt in allen Ecken exakt um (bottom-up und top-down)", () => {
    for (const topDown of [false, true]) {
      const wcs: Wcs = { ...sampleSipWcs(), top_down: topDown };
      const pixelCorners: Point[] = [
        [0.5, 0.5],
        [wcs.width + 0.5, 0.5],
        [wcs.width + 0.5, wcs.height + 0.5],
        [0.5, wcs.height + 0.5],
        [1000, 2500],
      ];
      for (const corner of pixelCorners) {
        const [ra, dec] = pixelToSky(wcs, corner[0], corner[1]);
        expectPointClose(skyToPixel(wcs, ra, dec), corner);
      }

      const imageCorners: Point[] = [
        [0, 0],
        [wcs.width, 0],
        [wcs.width, wcs.height],
        [0, wcs.height],
      ];
      for (const corner of imageCorners) {
        const [ra, dec] = imageToSky(wcs, corner[0], corner[1]);
        expectPointClose(skyToImage(wcs, ra, dec), corner);
      }
    }
  });

  it("hält RA stets im halboffenen Bereich 0..360", () => {
    const nearZero: Wcs = {
      ...sampleSipWcs(),
      crval: [0, 10],
      crpix: [100, 100],
      cd: [
        [-0.001, 0],
        [0, 0.001],
      ],
      sip: null,
    };
    const [raTinyNeg] = pixelToSky(nearZero, 100 + 1e-13, 100);
    expect(raTinyNeg).toBeGreaterThanOrEqual(0);
    expect(raTinyNeg).toBeLessThan(360);

    const acrossZero: Wcs = { ...sampleSipWcs(), crval: [359.95, 10], sip: null };
    for (const [x, y] of [
      [1, 1],
      [2160, 3840],
      [300, 3000],
      [1080.5, 1920.5],
    ] as const) {
      const [ra] = pixelToSky(acrossZero, x, y);
      expect(ra).toBeGreaterThanOrEqual(0);
      expect(ra).toBeLessThan(360);
    }
  });

  it("berechnet separationDeg für bekannte Winkelabstände", () => {
    expect(Math.abs(separationDeg([0, 0], [90, 0]) - 90)).toBeLessThan(DEG_TOL);
    expect(Math.abs(separationDeg([359.5, 0], [0.5, 0]) - 1)).toBeLessThan(DEG_TOL);
    expect(Math.abs(separationDeg([0.5, 0], [359.5, 0]) - 1)).toBeLessThan(DEG_TOL);
    expect(separationDeg([42, -30], [42, -30])).toBe(0);
    expect(Math.abs(separationDeg([0, 90], [180, -90]) - 180)).toBeLessThan(DEG_TOL);
    expect(Math.abs(separationDeg([0, 60], [180, 60]) - 60)).toBeLessThan(DEG_TOL);
  });

  it("stürzt bei NaN- und entarteten Eingaben nicht ab", () => {
    const wcs = sampleSipWcs();

    const nanSky = pixelToSky(wcs, Number.NaN, 100);
    expect(Number.isNaN(nanSky[0])).toBe(true);
    expect(Number.isNaN(nanSky[1])).toBe(true);

    const nanImgSky = imageToSky(wcs, 100, Number.NaN);
    expect(Number.isNaN(nanImgSky[0])).toBe(true);
    expect(Number.isNaN(nanImgSky[1])).toBe(true);

    expect(skyToPixel(wcs, Number.NaN, 34)).toBeNull();
    expect(skyToPixel(wcs, 79, Number.NaN)).toBeNull();
    expect(skyToImage(wcs, Number.NaN, Number.NaN)).toBeNull();
    expect(contains(wcs, Number.NaN, 34)).toBe(false);

    expect(Number.isNaN(separationDeg([Number.NaN, 0], [10, 20]))).toBe(true);
    expect(Number.isNaN(separationDeg([0, 0], [10, Number.NaN]))).toBe(true);

    expect(footprint(wcs, Number.NaN).length).toBe(4);
    expect(footprint(wcs, 0).length).toBe(4);

    const flat: Wcs = {
      ...wcs,
      cd: [
        [0, 0],
        [0, 0.001],
      ],
      sip: null,
    };
    expect(skyToPixel(flat, 79, 34)).toBeNull();
    expect(skyToImage(flat, 79, 34)).toBeNull();
    expect(contains(flat, 79, 34)).toBe(false);
    expect(northAngleDeg(flat)).toBe(0);

    const zeroSized = resized(wcs, 0, 0);
    expect(Number.isFinite(zeroSized.cd[0][0])).toBe(true);
    expect(Number.isFinite(zeroSized.cd[1][1])).toBe(true);
    expect(Number.isFinite(zeroSized.crpix[0])).toBe(true);
    expect(Number.isFinite(zeroSized.crpix[1])).toBe(true);
  });

  it("hält bei starker Verzeichnung Konvergenz und linearen Rückfall ein", () => {
    const base: Wcs = {
      ...sampleSipWcs(),
      width: 2000,
      height: 2000,
      crval: [10, 0],
      cd: [
        [-0.001, 0],
        [0, 0.001],
      ],
    };

    const pincushion: Wcs = {
      ...base,
      crpix: [0.5, 1000.5],
      sip: { a: [[3, 0, 1e-7]], b: [] },
    };
    const [pRa, pDec] = pixelToSky(pincushion, 2000.5, 1000.5);
    expectPointClose(skyToPixel(pincushion, pRa, pDec), [2000.5, 1000.5]);

    const barrel: Wcs = {
      ...base,
      crpix: [1000.5, 1000.5],
      sip: { a: [[3, 0, -2e-8]], b: [] },
    };
    const linear: Wcs = { ...barrel, sip: null };
    const [bRa, bDec] = pixelToSky(linear, 3750.5, 1000.5);
    expectPointClose(skyToPixel(barrel, bRa, bDec), [3750.5, 1000.5]);
  });

  it("erhält Himmelspositionen bei nicht-quadratischem resized", () => {
    const wcs = sampleSipWcs();
    const scaled = resized(wcs, 1080, 960);
    for (const [x, y] of [
      [0, 0],
      [540, 480],
      [1080, 960],
    ] as const) {
      const dist = separationDeg(imageToSky(scaled, x, y), imageToSky(wcs, x * 2, y * 4));
      expect(dist * 3600).toBeLessThan(0.001);
    }
  });
});
