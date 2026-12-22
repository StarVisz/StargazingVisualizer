import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("../api", () => ({}));
vi.mock("../app.svelte", () => ({ app: {} }));

const { parseCoordinates } = await import("./karte.svelte");

describe("parseCoordinates", () => {
  it("liest Dezimalgrad mit Punkt und Komma", () => {
    const place = { latitude: 50.123, longitude: 10.456 };
    for (const text of ["50.123, 10.456", "50.123,10.456", "50.123 10.456", "50,123 10,456", "50,123; 10,456", "50.123° 10.456°"]) {
      expect(parseCoordinates(text), text).toEqual(place);
    }
    expect(parseCoordinates("-33.5, -70.25")).toEqual({ latitude: -33.5, longitude: -70.25 });
    expect(parseCoordinates("50 10")).toEqual({ latitude: 50, longitude: 10 });
  });

  it("liest Grad, Minuten und Sekunden", () => {
    const place = parseCoordinates("50°07′24″N 10°27′36″E");
    expect(place?.latitude).toBeCloseTo(50.12333, 4);
    expect(place?.longitude).toBeCloseTo(10.46, 4);
    expect(parseCoordinates("33°30' S, 70°15' W")).toEqual({ latitude: -33.5, longitude: -70.25 });
    expect(parseCoordinates("50°07′24″N 10°27′36″O")?.longitude).toBeCloseTo(10.46, 4);
  });

  it("lehnt Unklares und Unmögliches ab", () => {
    for (const text of ["", "50", "50,5,10,5", "91 10", "50 181", "50°70′N 10°E", "Garten", "50.1 10.2 3"]) {
      expect(parseCoordinates(text), text).toBeNull();
    }
  });
});
