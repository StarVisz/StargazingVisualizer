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

export interface MapStatus {
  info: MapInfo | null;
  /** `null`: Es gibt gerade keine Karte zum Herunterladen */
  downloadBytes: number | null;
  loading: boolean;
  problem: string | null;
}

/** Genauer Ort eines Standorts. Nur für die Kartenansicht, nirgends sonst verwenden. */
export interface PlacePosition {
  id: number;
  latitude: number;
  longitude: number;
}

/** Die Kartendatei auf der Platte: vorhanden, wird geladen oder fehlt. */
class MapData {
  status = $state.raw<MapStatus | null>(null);
  progress = $state.raw<{ done: number; total: number } | null>(null);
  #listening = false;

  async load() {
    if (!this.#listening) {
      this.#listening = true;
      await listen<{ done: number; total: number }>("karte-fortschritt", ({ payload }) => (this.progress = payload));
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
    // Nur bei echter Änderung ersetzen, sonst baute sich die Karte neu auf und verlöre ihren Ausschnitt.
    if (status && JSON.stringify(status) !== JSON.stringify(this.status)) this.status = status;
  }

  async download() {
    await app.attempt(api.mapDownload);
    await this.load();
  }

  cancel = () => app.attempt(api.mapCancel);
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
