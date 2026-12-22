// Misst, wie genau Fotos und DSS2-Himmel auf den Gaia-Sternen liegen. Dieses Skript macht die Bildschirmfotos, die
// Auswertung folgt mit werkzeuge/deckung-auswerten.py. Nur mit einer KOPIE des Index, es setzt die Ansicht im Himmel:
//
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-deckung.mjs --daten $d --bilder $b     (vorher $env:BILDER = $b)
//   uv run werkzeuge/deckung-auswerten.py $b
//
// Stand 2026-12-19: Fotos 0,1 bis 0,5″, DSS2 1 bis 4″ (0,3 Bildschirmpixel). Der Versatz von DSS2 steckt in den Kacheln.

import fs from "node:fs";
import path from "node:path";

const DEG = Math.PI / 180;

/** Himmelsposition der Bildmitte aus einer TAN-Lösung, SIP spielt dafür keine Rolle */
function middle({ width, height, crpix, crval, cd }) {
  const [x, y] = [width / 2 + 0.5 - crpix[0], height / 2 + 0.5 - crpix[1]];
  const [xi, eta] = [(cd[0][0] * x + cd[0][1] * y) * DEG, (cd[1][0] * x + cd[1][1] * y) * DEG];
  const dec0 = crval[1] * DEG;
  const depth = Math.cos(dec0) - eta * Math.sin(dec0);
  const ra = crval[0] + Math.atan2(xi, depth) / DEG;
  return { ra: (ra + 360) % 360, dec: Math.atan2(Math.sin(dec0) + eta * Math.cos(dec0), Math.hypot(xi, depth)) / DEG };
}

export default async ({ ev, wait, sleep, cmd, daten }) => {
  const folder = process.env.BILDER;
  if (!folder || !daten) throw new Error("Nur mit --daten und der Umgebungsvariable BILDER (Ordner von --bilder)");
  const list = [];
  const take = async (name, view, pause) => {
    await ev("location.reload()").catch(() => {});
    await sleep(700);
    await wait("document.querySelectorAll('.karte').length > 0", 60_000);
    await ev(`localStorage.setItem("himmel", JSON.stringify({ frames: false })); localStorage.setItem("himmel-ansicht", ${JSON.stringify(JSON.stringify(view))})`);
    await ev(`[...document.querySelectorAll("nav button")].find((b) => b.innerText.trim() === "Himmel").click()`);
    await wait("document.querySelector('.himmel .kugel')?.dataset.fotosMs && document.querySelector('.himmel .kugel').dataset.daten", 60_000);
    await sleep(pause);
    const { result } = await cmd("Page.captureScreenshot", { format: "png" });
    fs.writeFileSync(path.join(folder, `deckung-${name}.png`), Buffer.from(result.data, "base64"));
    const box = await ev(`(() => { const r = document.querySelector(".himmel .kugel").getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()`);
    list.push({ name, box, view });
  };
  const before = await ev(`[localStorage.getItem("himmel"), localStorage.getItem("himmel-ansicht")]`);
  await take("sterne-60", { ra: 60, dec: 30, fov: 60 }, 1500);
  await take("dss-3", { ra: 303.5, dec: 47.2, fov: 3 }, 9000);
  await take("dss-pol", { ra: 40, dec: 88.2, fov: 5 }, 9000);
  const photos = await ev(`window.__TAURI_INTERNALS__.invoke("sky_photos")`);
  // Jedes fünfte reicht. Die volle Auflösung braucht nach dem Stillstand einige Sekunden.
  for (const photo of photos.filter((_, index) => index % 5 === 0)) await take(`foto-${photo.projectId}`, { ...middle(photo.wcs), fov: 1.6 }, 6500);
  fs.writeFileSync(path.join(folder, "deckung.json"), JSON.stringify(list));
  await ev(`(([a, b]) => { a === null ? localStorage.removeItem("himmel") : localStorage.setItem("himmel", a); b === null ? localStorage.removeItem("himmel-ansicht") : localStorage.setItem("himmel-ansicht", b); })(${JSON.stringify(before)})`);
  console.log(`${list.length} Ansichten gespeichert, weiter mit: uv run werkzeuge/deckung-auswerten.py ${folder}`);
};
