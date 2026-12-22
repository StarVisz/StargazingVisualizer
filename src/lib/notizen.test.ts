import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { NoteView } from "./notizen";

// Offene Entwürfe merkt sich das Modul. Jeder Test bekommt ein eigenes, sonst wartete er auf die der anderen.
let openDraft: typeof import("./notizen").openDraft;
let flushNotes: typeof import("./notizen").flushNotes;

/** Speicher, dessen Antworten der Test selbst freigibt. */
function setup(projectId = 1) {
  const calls: { text: string; done: () => void; fail: (reason: string) => void }[] = [];
  let view: NoteView = { text: "", state: "saved", problem: null };
  const draft = openDraft(
    projectId,
    (text) => new Promise((resolve, reject) => calls.push({ text, done: resolve, fail: reject })),
    (next) => (view = next),
  );
  return { calls, draft, view: () => view };
}

const settle = () => vi.advanceTimersByTimeAsync(0);

beforeEach(async () => {
  vi.resetModules();
  ({ openDraft, flushNotes } = await import("./notizen"));
  vi.useFakeTimers();
});
afterEach(() => void vi.useRealTimers());

describe("NoteDraft", () => {
  it("speichert von selbst, sobald das Tippen ruht", async () => {
    const { calls, draft, view } = setup();
    draft.loaded("alt", draft.ticket);
    draft.edit("neu");
    await vi.advanceTimersByTimeAsync(700);
    draft.edit("neuer");
    await vi.advanceTimersByTimeAsync(700);
    expect(calls).toHaveLength(0);
    expect(view().state).toBe("open");
    await vi.advanceTimersByTimeAsync(100);
    expect(calls.map((call) => call.text)).toEqual(["neuer"]);
    calls[0]!.done();
    await settle();
    expect(view()).toEqual({ text: "neuer", state: "saved", problem: null });
  });

  it("behält den Entwurf, wenn beim Tippen neu geladen wird", () => {
    const { draft, view } = setup();
    draft.loaded("alt", draft.ticket);
    draft.edit("halb getippt");
    draft.loaded("alt", draft.ticket);
    expect(view().text).toBe("halb getippt");
  });

  it("übernimmt Neues aus dem Index, solange nichts offen ist", () => {
    const { draft, view } = setup();
    draft.loaded("alt", draft.ticket);
    draft.loaded("zusammengelegt", draft.ticket);
    expect(view()).toEqual({ text: "zusammengelegt", state: "saved", problem: null });
  });

  it("verwirft eine Antwort, die vor oder während des Speicherns angefragt wurde", async () => {
    const { calls, draft, view } = setup();
    draft.loaded("alt", draft.ticket);
    draft.edit("neu");
    const before = draft.ticket;
    const saving = draft.flush();
    await settle();
    const during = draft.ticket;
    calls[0]!.done();
    await saving;
    draft.loaded("alt", before);
    draft.loaded("alt", during);
    expect(view().text).toBe("neu");
    draft.loaded("neu", draft.ticket);
    expect(view().state).toBe("saved");
  });

  it("speichert nacheinander und am Ende immer den letzten Stand", async () => {
    const { calls, draft, view } = setup();
    draft.edit("eins");
    void draft.flush();
    await settle();
    draft.edit("zwei");
    const last = draft.flush();
    await settle();
    expect(calls.map((call) => call.text)).toEqual(["eins"]);
    calls[0]!.done();
    await settle();
    expect(calls.map((call) => call.text)).toEqual(["eins", "zwei"]);
    calls[1]!.done();
    expect(await last).toBe(true);
    expect(view()).toEqual({ text: "zwei", state: "saved", problem: null });
  });

  it("zeigt einen Fehler, behält den Text und versucht es beim nächsten Mal wieder", async () => {
    const { calls, draft, view } = setup();
    draft.edit("wichtig");
    const first = draft.flush();
    await settle();
    calls[0]!.fail("Datenbank gesperrt");
    expect(await first).toBe(false);
    expect(view()).toEqual({ text: "wichtig", state: "failed", problem: "Datenbank gesperrt" });
    draft.loaded("", draft.ticket);
    expect(view().text).toBe("wichtig");
    const second = draft.flush();
    await settle();
    calls[1]!.done();
    expect(await second).toBe(true);
    expect(view().state).toBe("saved");
  });

  it("speichert beim Verlassen und vor dem Schließen der App", async () => {
    const { calls, draft } = setup();
    draft.edit("beim Verlassen");
    const left = draft.leave();
    await settle();
    calls[0]!.fail("weg");
    expect(await left).toBe(false);

    const closing = flushNotes();
    await settle();
    calls[1]!.done();
    expect(await closing).toBe(true);
    expect(await draft.leave()).toBe(true);
    expect(calls).toHaveLength(2);
  });

  it("speichert auch, was während des Speicherns noch dazukommt", async () => {
    const { calls, draft, view } = setup();
    draft.edit("A");
    const closing = flushNotes();
    await settle();
    draft.edit("AB");
    calls[0]!.done();
    await settle();
    expect(calls.map((call) => call.text)).toEqual(["A", "AB"]);
    calls[1]!.done();
    expect(await closing).toBe(true);
    expect(view().state).toBe("saved");
  });

  it("nimmt den Fehler zurück, sobald wieder der gespeicherte Text dasteht", async () => {
    const { calls, draft, view } = setup();
    draft.loaded("alt", draft.ticket);
    draft.edit("neu");
    const saving = draft.flush();
    await settle();
    calls[0]!.fail("gesperrt");
    await saving;
    expect(view().state).toBe("failed");
    draft.edit("alt");
    expect(view()).toEqual({ text: "alt", state: "saved", problem: null });
  });

  it("macht beim nächsten Öffnen mit dem ungespeicherten Entwurf weiter, statt ihn später über Neueres zu schreiben", async () => {
    const first = setup(7);
    first.draft.edit("erste Notiz");
    const left = first.draft.leave();
    await settle();
    first.calls[0]!.fail("gesperrt");
    expect(await left).toBe(false);

    const again = setup(7);
    expect(again.draft).toBe(first.draft);
    expect(again.view()).toEqual({ text: "erste Notiz", state: "failed", problem: "gesperrt" });
    again.draft.loaded("", again.draft.ticket);
    expect(again.view().text).toBe("erste Notiz");
    again.draft.edit("neuere Notiz");
    const closing = flushNotes();
    await settle();
    first.calls[1]!.done();
    expect(await closing).toBe(true);
    expect(first.calls.map((call) => call.text)).toEqual(["erste Notiz", "neuere Notiz"]);

    // Verlassen und gespeichert: Das nächste Öffnen beginnt wieder mit dem Stand aus dem Index.
    expect(await again.draft.leave()).toBe(true);
    expect(setup(7).draft).not.toBe(first.draft);
    expect(setup(8).draft).not.toBe(first.draft);
  });
});
