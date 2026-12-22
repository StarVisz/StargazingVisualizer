// Prüft die Beschriftung an echten Bildern: Genauigkeit an bekannten Sternen und Bilder bei mehreren Zoomstufen.
//
// Wie pruefung-viewer.mjs nur mit einer KOPIE des Index benutzen:
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-beschriftung.mjs --daten $d --bilder <ordner>
//
// BESCHRIFTUNG_PROJEKTE="Flammensternnebel,Herznebel" wählt die Projekte nach Anzeigenamen.

import fs from "node:fs";
import path from "node:path";
import { skyToImage } from "../src/lib/sky/wcs.ts";

/** Sterne in C31.fit mit im Bild gemessenen FITS-Pixeln (aus crates/astro-sky/src/wcs.rs, Bild 2160 × 3840). */
const REFERENCE = [
  ["14 Aur", 1338.0, 305.0],
  ["AE Aur", 1126.0, 1892.0],
  ["16 Aur", 759.0, 966.0],
  ["19 Aur", 379.0, 1536.0],
];

export default async ({ ev, wait, sleep, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Ordner mit Kopie von index.db> benutzen");
  const out = process.argv.includes("--bilder") ? process.argv[process.argv.indexOf("--bilder") + 1] : daten;
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const check = (what, ok) => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}`);
    if (!ok) process.exitCode = 1;
  };
  const shot = async (name) => {
    const rect = await ev(
      `(() => { const r = document.querySelector(".viewer").getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; })()`,
    );
    const { result } = await cmd("Page.captureScreenshot", { format: "jpeg", quality: 90, clip: { ...rect, scale: 1 } });
    const file = path.join(out, name);
    fs.writeFileSync(file, Buffer.from(result.data, "base64"));
    console.log(`  Bild: ${file}`);
  };
  /** Zoomt um die Mitte der Bildfläche, Faktor e^(steps · 0,75). */
  const zoom = (steps) =>
    ev(`(() => {
      const canvas = document.querySelector(".viewer canvas");
      const r = canvas.getBoundingClientRect();
      for (let i = 0; i < ${Math.abs(steps)}; i++) {
        canvas.dispatchEvent(new WheelEvent("wheel", { deltaY: ${steps > 0 ? -500 : 500}, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, bubbles: true, cancelable: true }));
      }
    })()`);
  const names = () => ev("document.querySelector('.schalter .stand')?.innerText ?? ''");

  await wait("document.querySelectorAll('.karte').length > 0", 30_000);
  while ((await invoke("scan_status")).running) await sleep(200);

  // Genauigkeit: Katalogsterne gegen gemessene Pixel in C 31
  const projects = await invoke("list_projects");
  let image = null;
  for (const project of projects.filter((p) => p.objectCode === "C 31")) {
    const detail = await invoke("get_project", { id: project.id });
    image ??= detail.images.find((i) => i.wcs && i.width === 2160 && i.height === 3840 && i.relPath === "C31.fit");
  }
  const c31 = image;
  if (c31) {
    const field = image && (await invoke("image_field", { imageId: image.id }));
    if (!field) check("C 31: Bild mit Lösung und Feldabfrage gefunden", false);
    else {
      for (const [name, x, y] of REFERENCE) {
        const star = field.stars.find((s) => s.name === name || s.designations.includes(name));
        if (!star) {
          check(`${name}: im Sternverzeichnis gefunden`, false);
          continue;
        }
        const point = skyToImage(image.wcs, star.ra, star.dec);
        const expected = [x - 0.5, image.height + 0.5 - y];
        const distance = Math.hypot(point[0] - expected[0], point[1] - expected[1]);
        check(`${name}: Markierung ${distance.toFixed(2)} px neben dem gemessenen Stern`, distance <= 2);
      }
    }
  } else check("Projekt C 31 gefunden", false);

  const wanted = (process.env.BESCHRIFTUNG_PROJEKTE ?? "Flammensternnebel,Herznebel").split(",");
  for (const name of wanted) {
    const opened = await ev(`(() => {
      const card = [...document.querySelectorAll(".karte")].find((c) => c.querySelector("h3")?.innerText.trim() === ${JSON.stringify(name)});
      card?.click();
      return Boolean(card);
    })()`);
    if (!opened) {
      check(`Projekt ${name} gefunden`, false);
      continue;
    }
    const slug = name.toLowerCase().replace(/[^a-z]/g, "");
    await wait("document.querySelector('.viewer')?.dataset.uebersichtMs", 30_000);
    await ev(`window.dispatchEvent(new KeyboardEvent("keydown", { key: "f", bubbles: true }))`);
    await wait("/Name/.test(document.querySelector('.schalter .stand')?.innerText ?? '')", 15_000);
    await sleep(700);
    console.log(`${name}: ${await names()} im ganzen Bild`);
    await shot(`beschriftung-${slug}-1-ganz.jpg`);
    for (const [step, label] of [
      [1, "2-naeher"],
      [1, "3-nah"],
      [2, "4-sehr-nah"],
    ]) {
      await zoom(step);
      await sleep(900);
      console.log(`  ${label}: ${await names()}`);
      await shot(`beschriftung-${slug}-${label}.jpg`);
    }
    await ev(`window.dispatchEvent(new KeyboardEvent("keydown", { key: "f", bubbles: true }))`);
    await ev("document.querySelector('button.zurueck').click()");
    await wait("document.querySelectorAll('.karte').length > 0");
  }
};
