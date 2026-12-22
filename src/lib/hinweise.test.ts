import { describe, expect, it } from "vitest";
import { withNotice, type Notice } from "./hinweise";

let id = 0;
const notice = (text: string, kind: Notice["kind"] = "info"): Notice => ({ id: ++id, text, kind });
const texts = (shown: readonly Notice[]) => shown.map((entry) => entry.text);
const all = (...notices: Notice[]) => notices.reduce<Notice[]>(withNotice, []);

describe("withNotice", () => {
  it("lässt eine Warnung stehen, wenn danach etwas Harmloses kommt", () => {
    const left = { ...notice("2 Dateien wurden ausgelassen.", "fehler"), action: { label: "Ansehen", run: () => {} } };
    const shown = all(left, notice("12 Aufnahmen gemessen."));
    expect(texts(shown)).toEqual(["2 Dateien wurden ausgelassen.", "12 Aufnahmen gemessen."]);
    expect(shown[0]!.action?.label).toBe("Ansehen");
  });

  it("zeigt denselben Satz nur einmal, und zwar den neuen", () => {
    const again = notice("Gespeichert.");
    const shown = all(notice("Gespeichert."), notice("Anderes."), again);
    expect(texts(shown)).toEqual(["Anderes.", "Gespeichert."]);
    expect(shown[1]).toBe(again);
  });

  it("opfert bei Platzmangel zuerst Informationen, die älteste zuerst", () => {
    const four = all(notice("F1", "fehler"), notice("I1"), notice("F2", "fehler"), notice("I2"));
    expect(texts(withNotice(four, notice("F3", "fehler")))).toEqual(["F1", "F2", "I2", "F3"]);
    const errors = all(notice("F1", "fehler"), notice("F2", "fehler"), notice("F3", "fehler"), notice("F4", "fehler"));
    expect(texts(withNotice(errors, notice("I1")))).toEqual(["F2", "F3", "F4", "I1"]);
  });
});
