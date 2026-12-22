import { describe, expect, it } from "vitest";
import { changeLook, PLAIN, readLooks, styleOf, writeLooks } from "./fotostil";

describe("Foto-Regler", () => {
  it("merkt sich nur Abweichungen und liest sie wieder", () => {
    let looks = changeLook(new Map(), 7, { opacity: 0.6, lighten: true });
    looks = changeLook(looks, 9, { hidden: true });
    expect(readLooks(writeLooks(looks))).toEqual(looks);
    expect(changeLook(looks, 7, { opacity: 1, lighten: false }).has(7)).toBe(false);
    expect(looks.get(7)).toEqual({ opacity: 0.6, lighten: true, hidden: false });
  });

  it("übersteht kaputte Einträge", () => {
    for (const text of [null, "", "{", "null", "[]", '{"a":{"hidden":true}}', '{"3":5}']) expect(readLooks(text).size).toBe(0);
    expect(readLooks('{"3":{"opacity":-4}}').get(3)?.opacity).toBe(0.1);
    expect(readLooks('{"3":{"opacity":"x","hidden":true}}').get(3)).toEqual({ ...PLAIN, hidden: true });
  });

  it("zeigt Ausgeblendete nur auf Wunsch und dann blass", () => {
    const hidden = { opacity: 0.8, lighten: false, hidden: true };
    expect(styleOf(hidden, false).opacity).toBe(0);
    expect(styleOf(hidden, true).opacity).toBeGreaterThan(0);
    expect(styleOf(undefined, false)).toEqual({ opacity: 1, lighten: false });
  });
});
