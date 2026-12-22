// Prüft das Objektfenster: Klick auf einen Namen öffnet es, Wikipedia-Text auf Klick, danach aus dem Index.
// Fragt einmal die deutsche Wikipedia (nur der Titel des Objekts wird gesendet).
//
// Nur mit einer KOPIE des Index benutzen:
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-objektfenster.mjs --daten $d --bilder <ordner>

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
  /** Klick ohne Ziehen auf die Bildfläche, Koordinaten relativ zur Fläche. */
  const clickAt = (x, y) =>
    ev(`(() => {
      const canvas = document.querySelector(".viewer canvas");
      const r = canvas.getBoundingClientRect();
      const options = { clientX: r.x + ${x}, clientY: r.y + ${y}, button: 0, pointerId: 1, bubbles: true };
      canvas.dispatchEvent(new PointerEvent("pointerdown", options));
      canvas.dispatchEvent(new PointerEvent("pointerup", options));
    })()`);

  await wait("document.querySelectorAll('.karte').length > 0", 30_000);
  while ((await invoke("scan_status")).running) await sleep(200);
  await ev(`[...document.querySelectorAll(".karte")].find((c) => c.querySelector("h3")?.innerText.trim() === "Flammensternnebel")?.click()`);
  await wait("document.querySelector('.viewer')?.dataset.uebersichtMs", 30_000);
  await ev(`window.dispatchEvent(new KeyboardEvent("keydown", { key: "f", bubbles: true }))`);
  await wait("document.querySelector('.ueber canvas')?.dataset.namen?.includes('Flammensternnebel')", 15_000);
  await sleep(500);
  const names = JSON.parse(await ev("document.querySelector('.ueber canvas').dataset.namen"));
  const target = names.find((entry) => entry.name === "Flammensternnebel");
  await clickAt(target.x, target.y);
  await wait("document.querySelector('.fenster h2')", 5_000);
  check("Klick auf die Markierung öffnet das Objektfenster", (await ev("document.querySelector('.fenster h2').innerText")) === "Flammensternnebel");
  console.log(`  Angaben: ${(await ev("document.querySelector('.fenster dl')?.innerText ?? ''")).replace(/\n/g, " | ")}`);

  const before = Date.now();
  await ev(`[...document.querySelectorAll(".fenster button")].find((b) => b.innerText.includes("Wikipedia"))?.click()`);
  await wait("document.querySelector('.fenster .text') || document.querySelector('.fenster .fehler') || /Kein passender/.test(document.querySelector('.fenster')?.innerText)", 20_000);
  const text = await ev("document.querySelector('.fenster .text')?.innerText ?? document.querySelector('.fenster')?.innerText");
  check(`Wikipedia-Text geladen nach ${Date.now() - before} ms`, Boolean(await ev("document.querySelector('.fenster .text')")));
  console.log(`  ${text.slice(0, 160)}…`);
  await sleep(300);
  const rect = await ev(
    `(() => { const r = document.querySelector(".viewer").getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; })()`,
  );
  const { result } = await cmd("Page.captureScreenshot", { format: "jpeg", quality: 90, clip: { ...rect, scale: 1 } });
  const file = path.join(out, "objektfenster.jpg");
  fs.writeFileSync(file, Buffer.from(result.data, "base64"));
  console.log(`Bild: ${file}`);

  const cached = await invoke("wikipedia_summary", { candidates: ["Flammensternnebel", "IC 405"] });
  check("Zweites Mal aus dem Index, ohne Netz", cached?.cached === true);

  await clickAt(5, 5);
  await sleep(200);
  check("Klick daneben schließt das Fenster", !(await ev("Boolean(document.querySelector('.fenster'))")));
};
