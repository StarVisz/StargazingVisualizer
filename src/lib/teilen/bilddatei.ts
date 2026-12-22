// Bytes fertiger PNG- und JPG-Dateien: Druckauflösung eintragen und prüfen, dass keine fremden Angaben darin stecken.

const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a] as const;
const METERS_PER_INCH = 0.0254;
const CM_PER_INCH = 2.54;

const PNG_PRIVATE = new Set(["eXIf", "tEXt", "zTXt", "iTXt", "tIME"]);
const JPG_PRIVATE: ReadonlyMap<number, string> = new Map([
  [0xe1, "APP1"],
  [0xed, "APP13"],
  [0xfe, "COM"],
]);

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array, start = 0, end = bytes.length): number {
  let c = 0xffffffff;
  for (let i = start; i < end; i++) {
    c = CRC_TABLE[(c ^ bytes[i]!) & 0xff]! ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

type Format = "png" | "jpg";

function detectFormat(bytes: Uint8Array): Format {
  if (bytes.length >= PNG_SIGNATURE.length && PNG_SIGNATURE.every((b, i) => bytes[i] === b)) {
    return "png";
  }
  if (bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xd8) {
    return "jpg";
  }
  throw new Error("Unbekanntes oder unvollständiges Bildformat");
}

interface PngChunk {
  type: string;
  start: number;
  dataStart: number;
  length: number;
  end: number;
}

function parsePng(bytes: Uint8Array): PngChunk[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const chunks: PngChunk[] = [];
  let offset: number = PNG_SIGNATURE.length;
  let hasIend = false;

  while (offset < bytes.length) {
    if (offset + 12 > bytes.length) throw new Error("Abgeschnittene PNG-Datei");
    const length = view.getUint32(offset, false);
    if (length > bytes.length - offset - 12) throw new Error("Abgeschnittene PNG-Datei");
    const type = String.fromCharCode(
      bytes[offset + 4]!,
      bytes[offset + 5]!,
      bytes[offset + 6]!,
      bytes[offset + 7]!,
    );
    const end = offset + 12 + length;
    chunks.push({ type, start: offset, dataStart: offset + 8, length, end });
    offset = end;
    if (type === "IEND") {
      hasIend = true;
      break;
    }
  }

  if (chunks.length === 0 || chunks[0]!.type !== "IHDR") {
    throw new Error("Ungültige PNG-Datei: IHDR fehlt");
  }
  if (!hasIend) {
    throw new Error("Abgeschnittene PNG-Datei: IEND fehlt");
  }
  return chunks;
}

function makePhysChunk(dpi: number): Uint8Array {
  const ppm = Math.round(dpi / METERS_PER_INCH);
  const chunk = new Uint8Array(21);
  const view = new DataView(chunk.buffer);
  view.setUint32(0, 9, false);
  chunk[4] = 0x70;
  chunk[5] = 0x48;
  chunk[6] = 0x59;
  chunk[7] = 0x73;
  view.setUint32(8, ppm, false);
  view.setUint32(12, ppm, false);
  chunk[16] = 1;
  view.setUint32(17, crc32(chunk, 4, 17), false);
  return chunk;
}

function withPngDensity(bytes: Uint8Array, dpi: number): Uint8Array {
  const chunks = parsePng(bytes);
  const phys = makePhysChunk(dpi);
  const ihdr = chunks[0]!;
  const tail = chunks.slice(1).filter((chunk) => chunk.type !== "pHYs");

  let total = ihdr.end + phys.length;
  for (const chunk of tail) total += chunk.end - chunk.start;

  const out = new Uint8Array(total);
  let pos = 0;
  out.set(bytes.subarray(0, ihdr.end), pos);
  pos += ihdr.end;
  out.set(phys, pos);
  pos += phys.length;
  for (const chunk of tail) {
    out.set(bytes.subarray(chunk.start, chunk.end), pos);
    pos += chunk.end - chunk.start;
  }
  return out;
}

interface JpgSegment {
  marker: number;
  start: number;
  dataStart: number;
  end: number;
}

interface JpgHeaders {
  segments: JpgSegment[];
  bodyStart: number;
}

function isStandaloneMarker(marker: number): boolean {
  return marker === 0x01 || (marker >= 0xd0 && marker <= 0xd9);
}

function isJfif(bytes: Uint8Array, segment: JpgSegment): boolean {
  return (
    segment.marker === 0xe0 &&
    segment.end - segment.dataStart >= 14 &&
    bytes[segment.dataStart] === 0x4a &&
    bytes[segment.dataStart + 1] === 0x46 &&
    bytes[segment.dataStart + 2] === 0x49 &&
    bytes[segment.dataStart + 3] === 0x46 &&
    bytes[segment.dataStart + 4] === 0x00
  );
}

function parseJpgHeaders(bytes: Uint8Array): JpgHeaders {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const segments: JpgSegment[] = [];
  let pos = 2;

  while (pos < bytes.length) {
    const start = pos;
    if (bytes[pos] !== 0xff) throw new Error("Ungültige JPG-Datei: Marke erwartet");
    while (pos < bytes.length && bytes[pos] === 0xff) pos += 1;
    if (pos >= bytes.length) throw new Error("Abgeschnittene JPG-Datei");

    const marker = bytes[pos]!;
    pos += 1;
    if (marker === 0x00) throw new Error("Ungültige JPG-Datei: ungültige Marke");

    if (marker === 0xd9) {
      return { segments, bodyStart: start };
    }
    if (marker === 0xda) {
      // Nach SOS folgen Entropiedaten; darin vorkommende FF-Bytes sind keine Köpfe mehr.
      if (pos + 2 > bytes.length) throw new Error("Abgeschnittene JPG-Datei");
      const length = view.getUint16(pos, false);
      if (length < 2 || pos + length > bytes.length) throw new Error("Abgeschnittene JPG-Datei");
      return { segments, bodyStart: start };
    }
    if (isStandaloneMarker(marker)) {
      segments.push({ marker, start, dataStart: pos, end: pos });
      continue;
    }

    if (pos + 2 > bytes.length) throw new Error("Abgeschnittene JPG-Datei");
    const length = view.getUint16(pos, false);
    if (length < 2 || pos + length > bytes.length) throw new Error("Abgeschnittene JPG-Datei");
    const dataStart = pos + 2;
    const end = pos + length;
    segments.push({ marker, start, dataStart, end });
    pos = end;
  }

  throw new Error("Abgeschnittene JPG-Datei: Bilddaten fehlen");
}

function makeJfifSegment(density: number): Uint8Array {
  return new Uint8Array([
    0xff,
    0xe0,
    0x00,
    0x10,
    0x4a,
    0x46,
    0x49,
    0x46,
    0x00,
    0x01,
    0x01,
    0x01,
    (density >>> 8) & 0xff,
    density & 0xff,
    (density >>> 8) & 0xff,
    density & 0xff,
    0x00,
    0x00,
  ]);
}

function withJpgDensity(bytes: Uint8Array, dpi: number): Uint8Array {
  const { segments, bodyStart } = parseJpgHeaders(bytes);
  const density = Math.round(dpi);
  const jfifIndices: number[] = [];
  for (let i = 0; i < segments.length; i++) {
    if (isJfif(bytes, segments[i]!)) jfifIndices.push(i);
  }

  if (jfifIndices.length === 1) {
    const jfif = segments[jfifIndices[0]!]!;
    const out = bytes.slice();
    out[jfif.dataStart + 7] = 1;
    out[jfif.dataStart + 8] = (density >>> 8) & 0xff;
    out[jfif.dataStart + 9] = density & 0xff;
    out[jfif.dataStart + 10] = (density >>> 8) & 0xff;
    out[jfif.dataStart + 11] = density & 0xff;
    return out;
  }

  if (jfifIndices.length > 1) {
    const firstIndex = jfifIndices[0]!;
    const drop = new Set(jfifIndices.slice(1));
    let total = 2 + (bytes.length - bodyStart);
    for (let i = 0; i < segments.length; i++) {
      if (!drop.has(i)) total += segments[i]!.end - segments[i]!.start;
    }
    const out = new Uint8Array(total);
    out[0] = 0xff;
    out[1] = 0xd8;
    let pos = 2;
    for (let i = 0; i < segments.length; i++) {
      if (drop.has(i)) continue;
      const seg = segments[i]!;
      out.set(bytes.subarray(seg.start, seg.end), pos);
      if (i === firstIndex) {
        const dataOffset = pos + (seg.dataStart - seg.start);
        out[dataOffset + 7] = 1;
        out[dataOffset + 8] = (density >>> 8) & 0xff;
        out[dataOffset + 9] = density & 0xff;
        out[dataOffset + 10] = (density >>> 8) & 0xff;
        out[dataOffset + 11] = density & 0xff;
      }
      pos += seg.end - seg.start;
    }
    out.set(bytes.subarray(bodyStart), pos);
    return out;
  }

  const jfif = makeJfifSegment(density);
  const out = new Uint8Array(bytes.length + jfif.length);
  out[0] = 0xff;
  out[1] = 0xd8;
  out.set(jfif, 2);
  out.set(bytes.subarray(2), 2 + jfif.length);
  return out;
}

/**
 * Trägt die Auflösung ein, damit Druckereien und Word das Bild in der richtigen Größe öffnen. Die Bilddaten bleiben
 * Byte für Byte gleich.
 *
 * - PNG: Block `pHYs` (Pixel je Meter, gerundet, Einheit 1) direkt hinter `IHDR`, mit richtiger CRC. Ein vorhandener
 *   `pHYs`-Block wird ersetzt.
 * - JPG: `APP0`/`JFIF` mit Einheit 1 (Punkte je Zoll). Vorhandenes `JFIF` wird geändert, sonst direkt hinter `SOI`
 *   eingefügt (Version 1.1, ohne Vorschaubild).
 *
 * Wirft einen Fehler bei anderen oder abgeschnittenen Dateien und bei unsinniger Auflösung (nicht endlich, unter 1,
 * über 65535).
 */
export function withDensity(bytes: Uint8Array, dpi: number): Uint8Array {
  if (!Number.isFinite(dpi) || dpi < 1 || dpi > 65535) {
    throw new Error("Ungültige Druckauflösung");
  }
  const format = detectFormat(bytes);
  return format === "png" ? withPngDensity(bytes, dpi) : withJpgDensity(bytes, dpi);
}

/** Eingetragene Auflösung in dpi (PNG auf eine Nachkommastelle gerundet), `null` ohne Angabe. Für Prüfungen. */
export function readDensity(bytes: Uint8Array): number | null {
  const format = detectFormat(bytes);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);

  if (format === "png") {
    const chunks = parsePng(bytes);
    const phys = chunks.find((chunk) => chunk.type === "pHYs");
    if (!phys) return null;
    if (phys.length !== 9) throw new Error("Ungültiger pHYs-Block in PNG-Datei");
    const unit = bytes[phys.dataStart + 8];
    if (unit !== 1) return null;
    const ppuX = view.getUint32(phys.dataStart, false);
    if (ppuX === 0) return null;
    return Math.round(ppuX * METERS_PER_INCH * 10) / 10;
  }

  const { segments } = parseJpgHeaders(bytes);
  const jfif = segments.find((segment) => isJfif(bytes, segment));
  if (!jfif) return null;
  const unit = bytes[jfif.dataStart + 7];
  const densityX = view.getUint16(jfif.dataStart + 8, false);
  if (densityX === 0) return null;
  if (unit === 1) return densityX;
  if (unit === 2) return Math.round(densityX * CM_PER_INCH * 10) / 10;
  return null;
}

/**
 * Blöcke, die Angaben über Aufnahme, Ort oder Programm tragen könnten: PNG `eXIf`, `tEXt`, `zTXt`, `iTXt`, `tIME`; JPG
 * `APP1` (EXIF, XMP), `APP13` (IPTC) und `COM`. Leer heißt sauber. Farbprofile (`iCCP`, `sRGB`, `cICP`, `APP2`) zählen
 * nicht dazu. Jede Art einmal, in der Reihenfolge der Datei, z. B. `["eXIf", "tEXt"]` oder `["APP1"]`.
 */
export function privateBlocks(bytes: Uint8Array): string[] {
  const format = detectFormat(bytes);
  const found: string[] = [];
  const seen = new Set<string>();
  const add = (name: string) => {
    if (!seen.has(name)) {
      seen.add(name);
      found.push(name);
    }
  };

  if (format === "png") {
    for (const chunk of parsePng(bytes)) {
      if (PNG_PRIVATE.has(chunk.type)) add(chunk.type);
    }
    return found;
  }

  const { segments } = parseJpgHeaders(bytes);
  for (const segment of segments) {
    const name = JPG_PRIVATE.get(segment.marker);
    if (name !== undefined) add(name);
  }
  return found;
}
