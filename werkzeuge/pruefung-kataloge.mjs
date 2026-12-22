// Prüft das Laden der Objektkataloge in der App: leerer Datenordner, leerer Katalogordner, Laden ohne Neustart.
// Lädt rund 380 MB von downloads.seiza.fyi.
//
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-kataloge.mjs --daten <leer> --kataloge <leer>

import path from "node:path";
import { writeFits } from "./pruefung-bibliothek.mjs";

export default async ({ ev, wait, sleep, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <leerer Ordner> benutzen");
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const check = (what, ok) => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}`);
    if (!ok) process.exitCode = 1;
  };

  const library = path.join(daten, "bibliothek");
  writeFits(path.join(library, "Testnebel", "Testnebel.fit"), "NGC 7000");
  await wait("document.querySelector('.leer')", 30_000);
  const first = await invoke("scan_status");
  check("Start ohne Kataloge meldet sie als fehlend", !first.catalogReady);
  let loading = false;
  for (let i = 0; i < 100 && !loading; i++, await sleep(50)) loading = (await invoke("scan_status")).catalogLoading;
  check("Laden beginnt von selbst", loading);

  // Der erste Scan startet kurz nach dem Fenster. Erst wenn er fertig ist, nimmt die App neue Ordner an.
  for (;;) {
    const status = await invoke("scan_status");
    if (status.lastReport && !status.running) break;
    await sleep(100);
  }
  await invoke("set_roots", { roots: [{ path: library, role: "library" }] });
  await invoke("start_scan", { force: false });
  await wait("document.querySelectorAll('.karte').length === 1");
  const before = (await invoke("list_projects"))[0];
  check("Vor dem Laden ohne Objektnamen", before.object === null);

  const started = Date.now();
  let last = "";
  for (;;) {
    const status = await invoke("scan_status");
    if (status.catalogReady) break;
    if (!status.catalogLoading) {
      const hint = await ev("document.querySelector('.hinweise')?.innerText ?? ''");
      throw new Error(`Laden beendet ohne Kataloge: ${hint}`);
    }
    const text = await ev("document.querySelector('.stand')?.innerText ?? ''");
    if (text !== last && Date.now() - started > 0) {
      last = text;
    }
    if (Date.now() - started > 15 * 60_000) throw new Error("Laden dauert länger als 15 Minuten");
    await sleep(1000);
  }
  console.log(`Kataloge geladen in ${Math.round((Date.now() - started) / 1000)} s`);
  await sleep(500);
  const after = (await invoke("list_projects"))[0];
  check("Ohne Neustart: Objekt erkannt", after.object?.name === "Nordamerikanebel");
  check("Fortschrittsanzeige wieder weg", !(await ev("document.querySelector('.stand')?.innerText ?? ''")).includes("Kataloge"));
};
