// Prüft Plate Solving in der App: Bild ohne Koordinaten öffnen, „Koordinaten bestimmen“, danach Beschriftung.
//
// Nur mit einer KOPIE des Index benutzen (die Lösung wird in den Index geschrieben):
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-loesen.mjs --daten $d --bilder <ordner>
//
// LOESEN_PROJEKT="Nordamerikanebel" wählt das Projekt nach Anzeigenamen, sonst das erste, dessen Hauptbild noch keine
// Koordinaten hat.

import fs from "node:fs";
import path from "node:path";

export default async ({ ev, wait, sleep, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Ordner mit Kopie von index.db> benutzen");
  const out = process.argv.includes("--bilder") ? process.argv[process.argv.indexOf("--bilder") + 1] : daten;
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const check = (what, ok) => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}`);
    if (!ok) process.exitCode = 1;
  };
  async function unsolvedProject() {
    for (const project of await invoke("list_projects")) {
      if (project.kind !== "deepsky" || !project.mainImage) continue;
      const { images } = await invoke("get_project", { id: project.id });
      const main = images.find((image) => image.id === project.mainImage.id);
      if (main && !main.wcs && !main.error) return project.name;
    }
    throw new Error("Jedes Hauptbild hat schon Koordinaten, es gibt nichts zu lösen");
  }

  await wait("document.querySelectorAll('.karte').length > 0", 30_000);
  while ((await invoke("scan_status")).running) await sleep(200);
  const name = process.env.LOESEN_PROJEKT ?? (await unsolvedProject());
  const opened = await ev(`(() => {
    const card = [...document.querySelectorAll(".karte")].find(
      (c) => c.title === ${JSON.stringify(name)} || c.querySelector("h3")?.innerText.trim() === ${JSON.stringify(name)},
    );
    card?.click();
    return Boolean(card);
  })()`);
  if (!opened) throw new Error(`Projekt ${name} nicht gefunden`);
  await wait("document.querySelector('.viewer')?.dataset.uebersichtMs", 30_000);
  const hasButton = await ev("Boolean(document.querySelector('.schalter .loesen'))");
  check("Knopf „Koordinaten bestimmen“ bei einem Bild ohne Lösung", hasButton);
  if (!hasButton) return;

  const started = Date.now();
  await ev("document.querySelector('.schalter .loesen').click()");
  await wait("/Name/.test(document.querySelector('.schalter .stand')?.innerText ?? '')", 240_000);
  console.log(`Gelöst und beschriftet nach ${((Date.now() - started) / 1000).toFixed(1)} s`);
  console.log(`Hinweis: ${await ev("document.querySelector('.hinweise')?.innerText ?? ''")}`);
  const file = await ev("document.querySelector('.datei')?.innerText");
  const projects = await invoke("list_projects");
  for (const project of projects) {
    const detail = await invoke("get_project", { id: project.id });
    const image = detail.images.find((i) => i.relPath === file);
    if (image) check(`${file}: als „solved“ gespeichert`, image.wcsSource === "solved");
  }
  await ev(`window.dispatchEvent(new KeyboardEvent("keydown", { key: "f", bubbles: true }))`);
  await sleep(900);
  const rect = await ev(
    `(() => { const r = document.querySelector(".viewer").getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; })()`,
  );
  const { result } = await cmd("Page.captureScreenshot", { format: "jpeg", quality: 90, clip: { ...rect, scale: 1 } });
  const target = path.join(out, "loesen-beschriftet.jpg");
  fs.writeFileSync(target, Buffer.from(result.data, "base64"));
  console.log(`Bild: ${target}`);
};
