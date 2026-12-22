import { describe, expect, it } from "vitest";
import { privateBlocks, readDensity, withDensity } from "./bilddatei";

const PNG_SIG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const IHDR_DATA = new Uint8Array([0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
const IDAT_DATA = new Uint8Array([0x78, 0x9c, 0x63, 0x60, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01]);

function ascii(text: string): Uint8Array {
  const out = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) out[i] = text.charCodeAt(i);
  return out;
}

function concat(...parts: Uint8Array[]): Uint8Array {
  let total = 0;
  for (const part of parts) total += part.length;
  const out = new Uint8Array(total);
  let pos = 0;
  for (const part of parts) {
    out.set(part, pos);
    pos += part.length;
  }
  return out;
}

/** Bitweise CRC-32 ohne Tabelle, als unabhängiger Prüfbau für künstliche Test-PNGs. */
function testCrc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) {
      crc = (crc & 1) !== 0 ? 0xedb88320 ^ (crc >>> 1) : crc >>> 1;
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, data: Uint8Array): Uint8Array {
  const body = concat(ascii(type), data);
  const out = new Uint8Array(12 + data.length);
  const view = new DataView(out.buffer);
  view.setUint32(0, data.length, false);
  out.set(body, 4);
  view.setUint32(8 + data.length, testCrc32(body), false);
  return out;
}

function makePng(extra: Uint8Array[] = []): Uint8Array {
  return concat(
    PNG_SIG,
    pngChunk("IHDR", IHDR_DATA),
    ...extra,
    pngChunk("IDAT", IDAT_DATA),
    pngChunk("IEND", new Uint8Array()),
  );
}

interface ParsedChunk {
  type: string;
  data: Uint8Array;
  crc: number;
  raw: Uint8Array;
}

function readPngChunks(bytes: Uint8Array): ParsedChunk[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const list: ParsedChunk[] = [];
  let pos = 8;
  while (pos < bytes.length) {
    const length = view.getUint32(pos, false);
    const type = String.fromCharCode(
      bytes[pos + 4]!,
      bytes[pos + 5]!,
      bytes[pos + 6]!,
      bytes[pos + 7]!,
    );
    const data = bytes.slice(pos + 8, pos + 8 + length);
    const crc = view.getUint32(pos + 8 + length, false);
    const raw = bytes.slice(pos, pos + 12 + length);
    list.push({ type, data, crc, raw });
    pos += 12 + length;
  }
  return list;
}

function jpgSegment(marker: number, payload: Uint8Array, fillBytes = 1): Uint8Array {
  const out = new Uint8Array(fillBytes + 3 + payload.length);
  out.fill(0xff, 0, fillBytes);
  out[fillBytes] = marker;
  const view = new DataView(out.buffer);
  view.setUint16(fillBytes + 1, payload.length + 2, false);
  out.set(payload, fillBytes + 3);
  return out;
}

function jfifPayload(unit: number, x: number, y: number): Uint8Array {
  const data = new Uint8Array(14);
  data.set(ascii("JFIF\0"), 0);
  data[5] = 1;
  data[6] = 1;
  data[7] = unit;
  const view = new DataView(data.buffer);
  view.setUint16(8, x, false);
  view.setUint16(10, y, false);
  return data;
}

function makeJpg(headers: Uint8Array[], scanData: Uint8Array = new Uint8Array([0x12, 0x34, 0x56])): Uint8Array {
  return concat(
    new Uint8Array([0xff, 0xd8]),
    ...headers,
    jpgSegment(0xda, new Uint8Array([0x01, 0x01, 0x00, 0x00, 0x3f, 0x00])),
    scanData,
    new Uint8Array([0xff, 0xd9]),
  );
}

interface ParsedJpgSeg {
  marker: number;
  payload: Uint8Array;
}

function readJpgHeaders(bytes: Uint8Array): { segments: ParsedJpgSeg[]; tail: Uint8Array } {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const segments: ParsedJpgSeg[] = [];
  let pos = 2;
  while (pos < bytes.length) {
    const start = pos;
    while (bytes[pos] === 0xff) pos += 1;
    const marker = bytes[pos]!;
    pos += 1;
    if (marker === 0xda || marker === 0xd9) {
      return { segments, tail: bytes.slice(start) };
    }
    const len = view.getUint16(pos, false);
    segments.push({ marker, payload: bytes.slice(pos + 2, pos + len) });
    pos += len;
  }
  return { segments, tail: new Uint8Array() };
}

function isJfifSegment(seg: ParsedJpgSeg): boolean {
  return (
    seg.marker === 0xe0 &&
    seg.payload.length >= 14 &&
    seg.payload[0] === 0x4a &&
    seg.payload[1] === 0x46 &&
    seg.payload[2] === 0x49 &&
    seg.payload[3] === 0x46 &&
    seg.payload[4] === 0x00
  );
}

describe("Bilddatei: PNG Druckauflösung", () => {
  it("trägt 72, 300 und 600 dpi ein, liest sie zurück und erhält alle übrigen Blöcke", () => {
    const srgb = pngChunk("sRGB", new Uint8Array([0]));
    const iccp = pngChunk("iCCP", concat(ascii("ICC\0"), new Uint8Array([0, 1, 2, 3])));
    const original = makePng([srgb, iccp]);
    const snapshot = original.slice();

    expect(readDensity(original)).toBeNull();

    for (const dpi of [72, 300, 600]) {
      const updated = withDensity(original, dpi);
      expect(readDensity(updated)).toBe(dpi);

      const chunks = readPngChunks(updated);
      expect(chunks.map((c) => c.type)).toEqual(["IHDR", "pHYs", "sRGB", "iCCP", "IDAT", "IEND"]);
      expect(chunks[2]!.raw).toEqual(srgb);
      expect(chunks[3]!.raw).toEqual(iccp);
      expect(chunks[4]!.data).toEqual(IDAT_DATA);
      expect(chunks[5]!.crc).toBe(0xae426082);
    }

    expect(original).toEqual(snapshot);
  });

  it("ersetzt vorhandenen pHYs-Block beim zweimaligen Eintragen statt ihn zu verdoppeln", () => {
    const first = withDensity(makePng(), 72);
    const second = withDensity(first, 300);

    const chunks = readPngChunks(second);
    const physChunks = chunks.filter((c) => c.type === "pHYs");
    expect(physChunks).toHaveLength(1);
    expect(chunks[1]!.type).toBe("pHYs");
    expect(readDensity(second)).toBe(300);
  });

  it("schreibt für 300 dpi die von Hand nachgerechnete CRC 0x78A53F76", () => {
    // 300 dpi = round(300 / 0.0254) = 11811 px/m = 0x00002E23, Einheit 1 (Meter).
    // Die 13 Bytes für die PNG-CRC (Polynom 0xEDB88320, Start und End-XOR 0xFFFFFFFF):
    //   70 48 59 73 ("pHYs")  00 00 2E 23  00 00 2E 23  01
    // Von Hand über die Basiswerte T[2^k] (T[0x80]=0xEDB88320 .. T[0x01]=0x77073096):
    //   nach "pHYs" (Byte 3):  c = 0x69789A9C
    //   nach X      (Byte 7):  c = 0x7DFA3166
    //   nach Y+1    (Byte 12): c = 0x875AC089
    //   End-XOR 0xFFFFFFFF:    0x875AC089 ^ 0xFFFFFFFF = 0x78A53F76.
    const png300 = withDensity(makePng(), 300);
    const phys = readPngChunks(png300).find((c) => c.type === "pHYs")!;
    expect(phys.data).toEqual(
      new Uint8Array([0x00, 0x00, 0x2e, 0x23, 0x00, 0x00, 0x2e, 0x23, 0x01]),
    );
    expect(phys.crc).toBe(0x78a53f76);
  });

  it("liefert null bei pHYs mit unbekannter Einheit 0", () => {
    const physUnknown = pngChunk(
      "pHYs",
      new Uint8Array([0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00]),
    );
    expect(readDensity(makePng([physUnknown]))).toBeNull();
  });
});

describe("Bilddatei: JPG Druckauflösung", () => {
  it("fügt JFIF ohne bestehendes JFIF ein, erhält APP2 und Bilddaten und liest 72, 300, 600", () => {
    const app2Payload = concat(ascii("ICC_PROFILE\0"), new Uint8Array([1, 1, 9, 8, 7]));
    const original = makeJpg([jpgSegment(0xe2, app2Payload)]);
    const { tail: originalTail } = readJpgHeaders(original);

    expect(readDensity(original)).toBeNull();

    for (const dpi of [72, 300, 600]) {
      const updated = withDensity(original, dpi);
      expect(readDensity(updated)).toBe(dpi);

      const { segments, tail } = readJpgHeaders(updated);
      expect(segments.filter(isJfifSegment)).toHaveLength(1);
      expect(segments[0]!.marker).toBe(0xe0);
      expect(segments[0]!.payload[5]).toBe(1);
      expect(segments[0]!.payload[6]).toBe(1);
      expect(segments[0]!.payload[7]).toBe(1);
      expect(segments[1]!.marker).toBe(0xe2);
      expect(segments[1]!.payload).toEqual(app2Payload);
      expect(tail).toEqual(originalTail);
    }
  });

  it("ändert vorhandenes JFIF und erzeugt beim zweimaligen Eintragen genau ein JFIF", () => {
    const app2Payload = ascii("ICC_PROFILE\0test");
    const withExisting = makeJpg([
      jpgSegment(0xe0, jfifPayload(1, 96, 96), 3),
      jpgSegment(0xe2, app2Payload),
    ]);
    const snapshot = withExisting.slice();
    expect(readDensity(withExisting)).toBe(96);

    const first = withDensity(withExisting, 72);
    const second = withDensity(first, 600);
    expect(withExisting).toEqual(snapshot);
    expect(readDensity(second)).toBe(600);

    const { segments } = readJpgHeaders(second);
    expect(segments.filter(isJfifSegment)).toHaveLength(1);
    expect(segments.find((s) => s.marker === 0xe2)?.payload).toEqual(app2Payload);

    // Auch ohne ursprüngliches JFIF bleibt es nach zweimaligem Eintragen bei genau einem JFIF.
    const noJfif = makeJpg([jpgSegment(0xe2, app2Payload)]);
    const twice = withDensity(withDensity(noJfif, 72), 300);
    expect(readJpgHeaders(twice).segments.filter(isJfifSegment)).toHaveLength(1);
    expect(readDensity(twice)).toBe(300);
  });
});

describe("Bilddatei: Fehlerfälle", () => {
  it("wirft bei leeren Bytes, GIF-Kopf und abgeschnittenen oder kaputten Dateien", () => {
    const gif = ascii("GIF89a\x01\x00\x01\x00\x00\x00\x00;");
    const validPng = makePng();
    const validJpg = makeJpg([jpgSegment(0xe0, jfifPayload(1, 72, 72))]);

    const broken: Uint8Array[] = [
      new Uint8Array(),
      gif,
      PNG_SIG,
      validPng.subarray(0, 15),
      validPng.subarray(0, validPng.length - 5),
      // PNG-Chunk mit Länge über das Dateiende hinaus
      concat(PNG_SIG, new Uint8Array([0xff, 0xff, 0xff, 0xff, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 0])),
      new Uint8Array([0xff, 0xd8]),
      new Uint8Array([0xff, 0xd8, 0xff]),
      new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0x00]),
      // Länge 0 darf keine Endlosschleife auslösen
      new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0x00, 0x00, 0xff, 0xd9]),
      new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0x00, 0x01, 0xff, 0xd9]),
      // Länge über das Dateiende hinaus
      new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0x00, 0x40, 0x4a, 0x46]),
      // Abgeschnittener SOS-Kopf
      new Uint8Array([0xff, 0xd8, 0xff, 0xda, 0x00]),
      validJpg.subarray(0, 20),
    ];

    for (const bad of broken) {
      expect(() => withDensity(bad, 300)).toThrow();
      expect(() => readDensity(bad)).toThrow();
      expect(() => privateBlocks(bad)).toThrow();
    }
  });

  it("wirft bei unsinnigen dpi-Werten", () => {
    const png = makePng();
    const jpg = makeJpg([]);
    for (const dpi of [0, -1, 0.5, 65536, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      expect(() => withDensity(png, dpi)).toThrow();
      expect(() => withDensity(jpg, dpi)).toThrow();
    }
  });
});

describe("Bilddatei: privateBlocks", () => {
  it("erkennt jede private PNG-Art, ignoriert Farbprofile und meldet jede Art einmal in Reihenfolge", () => {
    const clean = makePng([
      pngChunk("sRGB", new Uint8Array([0])),
      pngChunk("iCCP", new Uint8Array([65, 0, 0, 1])),
      pngChunk("cICP", new Uint8Array([1, 13, 0, 1])),
    ]);
    expect(privateBlocks(withDensity(clean, 300))).toEqual([]);

    for (const type of ["eXIf", "tEXt", "zTXt", "iTXt", "tIME"]) {
      const png = makePng([pngChunk(type, new Uint8Array([1, 2, 3]))]);
      expect(privateBlocks(png)).toEqual([type]);
    }

    const mixed = makePng([
      pngChunk("tEXt", ascii("Software\0Test")),
      pngChunk("iCCP", new Uint8Array([65, 0, 0, 1])),
      pngChunk("eXIf", new Uint8Array([0x4d, 0x4d, 0x00, 0x2a])),
      pngChunk("tEXt", ascii("Author\0X")),
      pngChunk("tIME", new Uint8Array([7, 234, 12, 20, 18, 0, 0])),
    ]);
    expect(privateBlocks(mixed)).toEqual(["tEXt", "eXIf", "tIME"]);
  });

  it("erkennt jede private JPG-Art, ignoriert APP2 und ignoriert EXIF hinter SOS", () => {
    const clean = makeJpg([
      jpgSegment(0xe0, jfifPayload(1, 300, 300)),
      jpgSegment(0xe2, ascii("ICC_PROFILE\0")),
    ]);
    expect(privateBlocks(clean)).toEqual([]);

    expect(privateBlocks(makeJpg([jpgSegment(0xe1, ascii("Exif\0\0"))]))).toEqual(["APP1"]);
    expect(privateBlocks(makeJpg([jpgSegment(0xed, ascii("Photoshop 3.0\0"))]))).toEqual(["APP13"]);
    expect(privateBlocks(makeJpg([jpgSegment(0xfe, ascii("Kommentar"))]))).toEqual(["COM"]);

    const mixed = makeJpg([
      jpgSegment(0xfe, ascii("c1")),
      jpgSegment(0xe1, ascii("Exif\0\0"), 2),
      jpgSegment(0xe2, ascii("ICC_PROFILE\0")),
      jpgSegment(0xfe, ascii("c2")),
      jpgSegment(0xed, ascii("IPTC")),
    ]);
    expect(privateBlocks(mixed)).toEqual(["COM", "APP1", "APP13"]);

    // EXIF-Bytes hinter SOS sind Bilddaten und zählen nicht als Kopf.
    const exifAfterSos = makeJpg(
      [jpgSegment(0xe0, jfifPayload(1, 300, 300))],
      concat(new Uint8Array([0x11, 0x22]), jpgSegment(0xe1, ascii("Exif\0\0")), new Uint8Array([0x33])),
    );
    expect(privateBlocks(exifAfterSos)).toEqual([]);
  });
});
