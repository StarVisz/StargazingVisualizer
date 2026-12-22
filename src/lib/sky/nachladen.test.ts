import { afterEach, describe, expect, it, vi } from "vitest";
import { largestMilkyWay, missingText, NotThere, Retry, WAITS_MS } from "./nachladen";

describe("Retry", () => {
  it("versucht es sofort, dann in wachsenden Abständen und hört nie auf", () => {
    const retry = new Retry();
    let now = 1000;
    expect(retry.due(now)).toBe(true);
    for (const wait of [...WAITS_MS, WAITS_MS.at(-1)!, WAITS_MS.at(-1)!]) {
      retry.started(now);
      expect(retry.due(now + wait - 1)).toBe(false);
      now += wait;
      expect(retry.due(now)).toBe(true);
    }
  });

  it("wartet nach einem Neuanfang nicht", () => {
    const retry = new Retry();
    for (let i = 0; i < 4; i++) retry.started(i);
    expect(retry.due(10)).toBe(false);
    retry.reset();
    expect(retry.due(10)).toBe(true);
  });
});

describe("missingText", () => {
  const image = { what: "Milchstraße", reason: "Das Bild ließ sich nicht öffnen." };
  const stars = { what: "Sterne", reason: "404" };

  it("nennt beim Laden den Fehler des Ladens", () => {
    expect(missingText([stars, image], false, "Keine Verbindung.")).toBe("Sterne und Milchstraße fehlen noch. Keine Verbindung.");
    expect(missingText([stars, image], false, null)).toBe("Sterne und Milchstraße fehlen noch.");
  });

  it("nennt den Grund des Bildes, wenn die Dateien da sind", () => {
    expect(missingText([image], true, null)).toBe("Milchstraße fehlt noch. Das Bild ließ sich nicht öffnen.");
    expect(missingText([image], true, "Keine Verbindung.")).toBe("Milchstraße fehlt noch. Das Bild ließ sich nicht öffnen. Keine Verbindung.");
  });
});

describe("largestMilkyWay", () => {
  afterEach(() => vi.restoreAllMocks());

  /** Ein PC, der Bilder bis `most` Pixel Breite schafft */
  async function tried(limit: number, most: number) {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const queries: string[] = [];
    const done = await largestMilkyWay(limit, async (query) => {
      queries.push(query);
      if (Number(query.split("=")[1] ?? 8192) > most) throw new Error("zu groß");
    }).then(
      () => "da",
      (error: Error) => error.message,
    );
    return { queries, done };
  }

  it("nimmt die Datei selbst, wenn sie aufgeht", async () => {
    expect(await tried(16384, 8192)).toEqual({ queries: [""], done: "da" });
  });

  it("weicht auf kleinere Fassungen aus und nennt sonst den Grund", async () => {
    expect(await tried(16384, 4096)).toEqual({ queries: ["", "?breite=4096"], done: "da" });
    expect(await tried(16384, 0)).toEqual({
      queries: ["", "?breite=4096", "?breite=2048"],
      done: "Das Bild lässt sich auf diesem PC nicht öffnen (zu groß).",
    });
  });

  it("versucht nichts, was die Grafikkarte nicht nimmt", async () => {
    expect((await tried(4096, 8192)).queries).toEqual(["?breite=4096"]);
    expect((await tried(1024, 8192)).queries).toEqual(["?breite=2048"]);
  });

  it("hört auf, wenn die Datei fehlt", async () => {
    let count = 0;
    const missing = largestMilkyWay(8192, async () => {
      count += 1;
      throw new NotThere("noch nicht vorhanden");
    });
    await expect(missing).rejects.toThrow("noch nicht vorhanden");
    expect(count).toBe(1);
  });
});
