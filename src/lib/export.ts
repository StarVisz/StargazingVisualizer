// Gemeinsames für Exporte (annotiertes Bild, Infotafel, Galaxien-Tafel): Bild laden, als Datei speichern.

import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { privateBlocks, withDensity } from "./teilen/bilddatei";
import type { ImageRef } from "./types";

/** Gestrecktes Bild für Exporte, längste Kante `size` (0 = volle Auflösung). Wird bei jedem Aufruf neu gerechnet. */
export function exportUrl(image: Pick<ImageRef, "id" | "modifiedMs">, size: number): string {
  return `http://vorschau.localhost/${image.id}/${Math.trunc(image.modifiedMs)}/export/${Math.round(size)}`;
}

/** Lädt ein Bild so, dass das Canvas danach noch exportierbar ist (CORS). */
export function loadImage(url: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.crossOrigin = "anonymous";
    image.onload = () => resolve(image);
    image.onerror = () => reject(new Error("Bild ließ sich nicht laden"));
    image.src = url;
  });
}

/** `Höhlennebel infotafel` wird zu `Hoehlennebel_infotafel`: sichere Dateinamen. */
export function fileStem(text: string): string {
  return text
    .replace(/ä/g, "ae")
    .replace(/ö/g, "oe")
    .replace(/ü/g, "ue")
    .replace(/Ä/g, "Ae")
    .replace(/Ö/g, "Oe")
    .replace(/Ü/g, "Ue")
    .replace(/ß/g, "ss")
    .replace(/[^A-Za-z0-9._-]+/g, "_")
    .replace(/^_+|_+$/g, "");
}

/** `2026-12-13_1405` für Dateinamen. */
export function stamp(date = new Date()): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}_${pad(date.getHours())}${pad(date.getMinutes())}`;
}

export interface SaveOptions {
  /** Vorgeschlagene Dateiart, der Nutzer kann im Dialog wechseln */
  file?: "png" | "jpg";
  /** Druckauflösung, die in der Datei steht */
  dpi?: number | null;
  /** Güte für JPG, 0 bis 1 */
  quality?: number;
}

const isJpeg = (path: string) => /\.jpe?g$/i.test(path);

async function choosePath(folder: string | null, name: string, file: "png" | "jpg"): Promise<string | null> {
  const png = { name: "PNG", extensions: ["png"] };
  const jpg = { name: "JPG", extensions: ["jpg", "jpeg"] };
  return save({
    title: "Export speichern",
    defaultPath: folder ? `${folder}\\${name}` : name,
    filters: file === "jpg" ? [jpg, png] : [png, jpg],
  });
}

/** Schreibt ein Canvas an genau diesen Pfad, mit Druckauflösung und geprüft auf fremde Angaben. */
async function writeCanvas(canvas: HTMLCanvasElement, path: string, { dpi = null, quality = 0.93 }: SaveOptions): Promise<string> {
  const jpeg = isJpeg(path);
  const blob = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob(resolve, jpeg ? "image/jpeg" : "image/png", jpeg ? quality : undefined),
  );
  if (!blob) throw new Error("Das Bild ließ sich nicht erzeugen");
  let bytes = new Uint8Array(await blob.arrayBuffer());
  if (dpi) bytes = withDensity(bytes, dpi) as Uint8Array<ArrayBuffer>;
  const found = privateBlocks(bytes);
  if (found.length) throw new Error(`Nicht gespeichert: Die Datei enthielte Zusatzangaben (${found.join(", ")}).`);
  return invoke<string>("save_export", bytes, { headers: { "x-pfad": encodeURIComponent(path) } });
}

/**
 * Fragt nach dem Speicherort und schreibt das Canvas als PNG oder JPG. Vorhandene Dateien überschreibt die App nie.
 * Gibt den Pfad zurück oder `null`, wenn der Nutzer abbricht.
 */
export async function saveCanvas(
  canvas: HTMLCanvasElement,
  folder: string | null,
  name: string,
  options: SaveOptions = {},
): Promise<string | null> {
  const path = await choosePath(folder, name, options.file ?? "png");
  return path ? writeCanvas(canvas, path, options) : null;
}

/** `E:\x\Poster.jpg` wird zu `E:\x\Poster_2von5.jpg`. */
export const seriesPath = (path: string, index: number, count: number): string =>
  path.replace(/(\.[^.\\/]+)$/, `_${index + 1}von${count}$1`);

/**
 * Speichert mehrere Seiten unter einem Namen mit Nummer. `draw` zeichnet Seite `index` in das Canvas. Gefragt wird nur
 * einmal. Gibt die Pfade zurück oder `null`, wenn der Nutzer abbricht.
 */
export async function saveSeries(
  count: number,
  draw: (index: number) => HTMLCanvasElement,
  folder: string | null,
  name: string,
  options: SaveOptions = {},
): Promise<string[] | null> {
  const path = await choosePath(folder, name, options.file ?? "png");
  if (!path) return null;
  const written: string[] = [];
  for (let index = 0; index < count; index++) {
    try {
      written.push(await writeCanvas(draw(index), count > 1 ? seriesPath(path, index, count) : path, options));
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error);
      throw written.length ? new Error(`Nur ${written.length} von ${count} Seiten gespeichert. ${reason}`) : error;
    }
  }
  return written;
}
