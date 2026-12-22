// Öffnet lineare Stacks im Viewer, schaltet den Autostretch ein und speichert nur die Bildfläche, damit sie sich
// neben Sirils eigenem Autostretch (`autostretch`, `savejpg`) vergleichen lässt. Gibt die Stretch-Werte aus.
//
// Wie pruefung-viewer.mjs nur mit einer KOPIE des Index benutzen:
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-stretch.mjs --daten $d --bilder <ordner>
//
// STRETCH_DATEIEN="Rosettennebel=NGC_2237,Andromedagalaxie=M_31_" (Projektname = Anfang des Dateinamens)

import fs from "node:fs";
import path from "node:path";

export default async ({ ev, wait, sleep, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Ordner mit Kopie von index.db> benutzen");
  const out = process.argv.includes("--bilder") ? process.argv[process.argv.indexOf("--bilder") + 1] : daten;
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const key = (name) =>
    ev(`window.dispatchEvent(new KeyboardEvent("keydown", { key: ${JSON.stringify(name)}, bubbles: true }))`);

  await wait("document.querySelectorAll('.karte').length > 0", 30_000);
  while ((await invoke("scan_status")).running) await sleep(200);
  const pairs = (process.env.STRETCH_DATEIEN ?? "Rosettennebel=NGC_2237,Andromedagalaxie=M_31_").split(",");

  for (const pair of pairs) {
    const [name, prefix] = pair.split("=");
    await ev(`[...document.querySelectorAll(".karte")].find((c) => c.querySelector("h3")?.innerText.trim() === ${JSON.stringify(name)})?.click()`);
    await wait("document.querySelector('.viewer')");
    await ev(`[...document.querySelectorAll(".streifen .mehr")].find((b) => b.innerText.includes("weitere"))?.click()`);
    await sleep(200);
    const found = await ev(`(() => {
      const button = [...document.querySelectorAll(".streifen button")].find((b) => (b.title ?? "").startsWith(${JSON.stringify(prefix)}));
      if (!button) return null;
      button.click();
      return button.title;
    })()`);
    if (!found) {
      console.log(`FEHLER ${name}: keine Datei beginnt mit ${prefix}`);
      process.exitCode = 1;
      continue;
    }
    console.log(`${name}: ${found}`);
    await key("f");
    await wait("document.querySelector('.viewer')?.dataset.uebersichtMs", 30_000);
    await wait("!document.querySelector('.werkzeuge button')?.disabled", 15_000);
    await key("a");
    await sleep(600);
    const rect = await ev(`(() => { const r = document.querySelector(".viewer canvas").getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; })()`);
    const { result } = await cmd("Page.captureScreenshot", { format: "jpeg", quality: 92, clip: { ...rect, scale: 1 } });
    const file = path.join(out, `stretch-${name.toLowerCase()}-getrennt.jpg`);
    fs.writeFileSync(file, Buffer.from(result.data, "base64"));
    console.log(`  Bild: ${file}`);
    await key("l");
    await sleep(400);
    const { result: linked } = await cmd("Page.captureScreenshot", { format: "jpeg", quality: 92, clip: { ...rect, scale: 1 } });
    const linkedFile = path.join(out, `stretch-${name.toLowerCase()}-gekoppelt.jpg`);
    fs.writeFileSync(linkedFile, Buffer.from(linked.data, "base64"));
    console.log(`  Bild: ${linkedFile}`);
    await key("l");
    await key("a");
    await key("f");
    await ev("document.querySelector('button.zurueck').click()");
    await wait("document.querySelectorAll('.karte').length > 0");
  }

  // Stretch-Werte aller passenden Bilder, zum Vergleich mit Sirils Protokoll ("MTF für den Kanal …").
  for (const project of await invoke("list_projects")) {
    const detail = await invoke("get_project", { id: project.id });
    for (const image of detail.images) {
      const file = image.relPath.split("/").at(-1);
      if (!pairs.some((pair) => file.startsWith(pair.split("=")[1]) && file.endsWith("_og.fit"))) continue;
      const info = await invoke("image_stretch", { imageId: image.id });
      const f = (values) => values.map((v) => v.toFixed(6)).join(" / ");
      console.log(`${file}\n  getrennt  Schatten ${f(info.unlinked.shadows)}  Mitte ${f(info.unlinked.midtones)}`);
      console.log(`  gekoppelt Schatten ${f(info.linked.shadows)}  Mitte ${f(info.linked.midtones)}  linear: ${info.linear}`);
    }
  }
};
