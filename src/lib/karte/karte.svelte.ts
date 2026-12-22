import { listen } from "@tauri-apps/api/event";
import * as api from "../api";
import { app } from "../app.svelte";

export interface MapInfo {
  minZoom: number;
  maxZoom: number;
  /** West, Süd, Ost, Nord */
  bounds: [number, number, number, number];
  bytes: number;
  dataDate: string | null;
}

/** Ein Kartenpaket. `broken`: Die Datei ist da, lässt sich aber nicht lesen. */
export interface MapPackage {
  id: string;
  name: string;
  detail: string;
  state: "missing" | "waiting" | "loading" | "ready" | "broken";
  /** Auf der Platte oder als Download. `null`: Zum Herunterladen gibt es das Paket noch nicht */
  bytes: number | null;
  dataDate: string | null;
  problem: string | null;
}

export interface MapStatus {
  /** Alle vorhandenen Karten zusammen, `null` ohne Karte */
  info: MapInfo | null;
  packages: MapPackage[];
}

/** Ein Ort aus der eingebauten Liste (crates/astro-places), ohne Koordinaten */
export interface TownHit {
  id: number;
  name: string;
  country: string;
  region: string;
}

/** Genauer Ort eines Standorts. Nur für die Kartenansicht, nirgends sonst verwenden. */
export interface PlacePosition {
  id: number;
  latitude: number;
  longitude: number;
  /** Kennung des Kartenpakets, das diese Gegend am genauesten zeigt */
  package: string | null;
}

/** Die Karten auf der Platte und was es noch zu laden gibt. */
class MapData {
  status = $state.raw<MapStatus | null>(null);
  /** Ändert sich nur mit den Karten selbst: Sonst baute sich die Ansicht bei jedem Klick auf „Laden“ neu auf. */
  info = $state.raw<MapInfo | null>(null);
  progress = $state.raw<{ id: string; done: number; total: number } | null>(null);
  #listening = false;

  async load() {
    if (!this.#listening) {
      this.#listening = true;
      await listen<{ id: string; done: number; total: number }>("karte-fortschritt", ({ payload }) => (this.progress = payload));
      await listen("karte-fertig", () => {
        this.progress = null;
        void this.load();
      });
      await listen<string>("karte-fehler", ({ payload }) => {
        this.progress = null;
        app.say(`Karte nicht geladen: ${payload}`);
        void this.load();
      });
    }
    const status = await app.attempt(api.mapStatus);
    if (!status) return;
    this.status = status;
    if (JSON.stringify(status.info) !== JSON.stringify(this.info)) this.info = status.info;
  }

  download = (id: string) => this.#change(() => api.mapDownload(id));
  cancel = (id: string) => this.#change(() => api.mapCancel(id));
  remove = (id: string) => this.#change(() => api.mapRemove(id));

  async #change(action: () => Promise<void>) {
    await app.attempt(action);
    await this.load();
  }
}

export const map = new MapData();

/**
 * Liest Breite und Länge aus einem Textfeld: `50.123, 10.456`, `50,123 10,456`, `50°07′24″N 10°27′22″E`. `null`, wenn das
 * nicht eindeutig geht.
 */
export function parseCoordinates(text: string): { latitude: number; longitude: number } | null {
  const plain = text.trim().replace(/[′’']/g, "'").replace(/[″”“]/g, '"').replace(/−/g, "-");
  const decimal = plain.match(/^([+-]?\d{1,2}(?:[.,]\d+)?)°?\s*(?:[;\s]|,\s)\s*([+-]?\d{1,3}(?:[.,]\d+)?)°?$/);
  if (decimal) return checked(number(decimal[1]!), number(decimal[2]!));
  const point = plain.match(/^([+-]?\d{1,2}\.\d+),([+-]?\d{1,3}\.\d+)$/);
  if (point) return checked(number(point[1]!), number(point[2]!));
  const part = "(\\d{1,3})°\\s*(?:(\\d{1,2})'\\s*)?(?:(\\d{1,2}(?:[.,]\\d+)?)\"\\s*)?";
  const sexagesimal = plain.match(new RegExp(`^${part}([NS])[,;\\s]*${part}([EOW])$`, "i"));
  if (!sexagesimal) return null;
  const angle = (from: number) => {
    const [degrees, minutes, seconds] = [0, 1, 2].map((at) => number(sexagesimal[from + at] ?? "0"));
    return minutes! < 60 && seconds! < 60 ? degrees! + minutes! / 60 + seconds! / 3600 : NaN;
  };
  const south = sexagesimal[4]!.toUpperCase() === "S";
  const west = sexagesimal[8]!.toUpperCase() === "W";
  return checked(south ? -angle(1) : angle(1), west ? -angle(5) : angle(5));
}

const number = (text: string) => Number(text.replace(",", "."));

const checked = (latitude: number, longitude: number) =>
  Math.abs(latitude) <= 90 && Math.abs(longitude) <= 180 ? { latitude, longitude } : null;
