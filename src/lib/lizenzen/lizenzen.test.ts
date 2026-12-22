import { describe, expect, it } from "vitest";
import file from "./lizenzen.json";

describe("Lizenztexte", () => {
  it("nennt zu jeder Bibliothek Lizenz und mindestens einen vorhandenen Text", () => {
    expect(file.packages.length).toBeGreaterThan(300);
    for (const { name, license, texts } of file.packages) {
      expect(license, name).not.toBe("");
      // Manche Pakete legen neben die vollen Texte einen Einzeiler, einer davon muss aber vollständig sein.
      expect(texts.every((index) => file.texts[index]), name).toBe(true);
      expect(texts.some((index) => file.texts[index]!.length > 100), name).toBe(true);
    }
  });

  it("führt jede Bibliothek einmal je Version", () => {
    const keys = file.packages.map(({ name, version }) => `${name} ${version}`);
    expect(new Set(keys).size).toBe(keys.length);
  });
});
