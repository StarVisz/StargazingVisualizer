import { describe, expect, it } from "vitest";
import { goalHours, parseGoal } from "./zielzeit";

describe("Zielzeiten", () => {
  it("schreibt Stunden ohne überflüssige Nullen", () => {
    expect([28_800, 5_400, 4_500, 360_000].map(goalHours)).toEqual(["8", "1,5", "1,25", "100"]);
  });

  it("liest Komma und Punkt", () => {
    expect(parseGoal("1,5")).toBe(5_400);
    expect(parseGoal(" 1.5 ")).toBe(5_400);
    expect(parseGoal("0,17")).toBe(612);
  });

  it("trennt leer von falsch", () => {
    expect(parseGoal("  ")).toBeNull();
    for (const wrong of ["0", "0,1", "101", "-3", "acht", "1,5 h", "Infinity"]) expect(parseGoal(wrong), wrong).toBeUndefined();
  });
});
