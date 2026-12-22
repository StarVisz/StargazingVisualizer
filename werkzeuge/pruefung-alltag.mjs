// Klickt die Ansichten aus Phase 6 an den echten Daten durch: Statusliste, Speicher-Übersicht, Auswahl zum Archivieren,
// Durchsicht und Import. Plant Aufträge, startet aber KEINEN: Auf den Platten des Nutzers ändert sich nichts.
//
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-alltag.mjs --daten <Kopie des Index> --bilder <Ordner>
//
// `--daten` ist ein Ordner mit einer KOPIE von `index.db` (und am besten `vorschau\*.jpg`), denn Status und „Behalten“
// schreibt der Lauf in den Index. `PROJEKT=<Ordnername>` wählt das Projekt für die Durchsicht, sonst das mit den
// meisten auffälligen Aufnahmen, über die noch nicht entschieden ist.

import { assess } from "../src/lib/quality.ts";

/** Merker der Oberfläche, die der Nutzer nicht vom Prüflauf erben soll. */
const MERKER = "status-spaeter";

export default async ({ ev, wait, shot, click, sleep, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie des Index>, dieser Lauf schreibt in den Index");
  await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, height: 940, deviceScaleFactor: 1, mobile: false });

  const text = (selector) => ev(`(document.querySelector(${JSON.stringify(selector)})?.innerText ?? "").replace(/\\s+/g, " ")`);
  const key = async (name, code = name) => {
    await cmd("Input.dispatchKeyEvent", { type: "keyDown", key: name, code, ...(name === " " ? { text: " " } : {}) });
    await cmd("Input.dispatchKeyEvent", { type: "keyUp", key: name, code });
  };
  const images = (selector) =>
    wait(`(() => { const all = [...document.querySelectorAll(${JSON.stringify(selector)})]; return all.length && all.every((i) => i.complete && i.naturalWidth); })()`, 60_000);
  const noJob = async () => {
    const jobs = await ev(`window.__TAURI_INTERNALS__.invoke("job_list")`);
    if (jobs.running) throw new Error("Es läuft ein Auftrag, das darf hier nie passieren");
  };

  // Direkt nach dem Start ist die Seite noch leer und hat keinen Speicher.
  await wait(`document.querySelector("header nav")`);
  const gemerkt = await ev(`localStorage.getItem("${MERKER}")`);
  await ev(`localStorage.removeItem("${MERKER}")`);
  try {
    await wait(`document.querySelectorAll(".karte").length > 5`, 60_000);
    await wait(`!document.querySelector(".stand")?.innerText.includes("werden gelesen")`, 120_000);
    await shot("01-bibliothek.jpg");

    // ---- Statusliste ----
    let start = performance.now();
    const decided = (await ev(`window.__TAURI_INTERNALS__.invoke("list_projects")`)).some((p) => p.statusMs !== null);
    await click("nav button", "Speicher");
    if (decided) {
      console.log("Status ist in dieser Kopie schon festgelegt. Frische Kopie nehmen, um die Liste zu sehen.");
    } else {
      await wait(`document.querySelector("#status-titel")`);
      console.log(`Speicher geöffnet, Statusliste nach ${Math.round(performance.now() - start)} ms`);
      await images(".dialog img");
      await shot("02-status.jpg");
      console.log("Status:", await text(".dialog footer strong"));
      await click(".dialog button", "So übernehmen");
      await wait(`!document.querySelector("#status-titel")`);
    }

    // ---- Übersicht ----
    await wait(`document.querySelectorAll(".foto").length > 10`);
    await wait(`[...document.querySelectorAll(".schritt h3")].some((e) => e.innerText.includes("Stack"))`, 30_000);
    await sleep(700);
    await images(".karte .foto img");
    await shot("03-uebersicht.jpg");
    console.log("Freiräumbar:", await text(".freiraeumbar"));
    for (const schritt of await ev(`[...document.querySelectorAll(".schritt")].map((e) => e.innerText.replace(/\\s+/g, " "))`)) {
      console.log("Schritt:", schritt);
    }
    await click(".zeile .wahl button", "Beide");
    await sleep(600);
    await shot("04-uebersicht-beide.jpg");
    await ev(`document.querySelector(".zeile .wahl button").click()`);
    await sleep(500);
    await ev(`document.querySelector(".karte .foto").click()`);
    await wait(`document.querySelector(".zoom")`);
    await images(".zoom img");
    await sleep(500);
    await shot("05-projektordner.jpg");
    await click("button", "← Alle Projekte");

    // ---- Auswahl und Plan für viele, ohne zu starten ----
    if (await ev(`[...document.querySelectorAll(".schritt button")].some((e) => e.innerText.includes("Ansehen"))`)) {
      await click(".schritt button", "Ansehen");
      await wait(`document.querySelector(".auswahl")`);
      console.log("Auswahl:", await text(".auswahl p"));
      await shot("06-archivieren.jpg");
      start = performance.now();
      await click(".auswahl button", "Archivieren …");
      await wait(`document.querySelector("#plan-titel")`, 120_000);
      console.log(`Plan für alle nach ${Math.round(performance.now() - start)} ms:`, await text(".dialog h2"), "|", await text(".zahlen"));
      await shot("07-plan-viele.jpg");
      await click(".dialog button", "Zurück");
      await noJob();
    } else {
      console.log("Auswahl zum Archivieren übersprungen: In diesem Index ist gerade nichts zu archivieren.");
    }
    await click(".reiter button", "Aufräumen");
    await sleep(300);
    await shot("08-aufraeumen.jpg");
    await click(".reiter button", "Verlauf");
    await sleep(300);
    await shot("09-verlauf.jpg");
    await click(".reiter button", "Übersicht");

    // ---- Projektseite und Durchsicht ----
    let PROJEKT = process.env.PROJEKT;
    if (!PROJEKT) {
      let most = 0;
      for (const { id, name } of await ev(`window.__TAURI_INTERNALS__.invoke("list_projects")`)) {
        const lights = await ev(`window.__TAURI_INTERNALS__.invoke("project_quality", { projectId: ${id} })`);
        const odd = assess(lights).filter(({ light, flags }) => flags.length && !light.rejected && !light.kept && light.reachable).length;
        if (odd > most) [most, PROJEKT] = [odd, name];
      }
      if (!PROJEKT) throw new Error("In keinem Projekt ist etwas durchzusehen");
      console.log(`Durchsicht mit ${PROJEKT}: ${most} auffällige Aufnahmen`);
    }
    await click("nav button", "Bibliothek");
    await wait(`[...document.querySelectorAll(".karte")].some((e) => e.title === ${JSON.stringify(PROJEKT)})`);
    await ev(`[...document.querySelectorAll(".karte")].find((e) => e.title === ${JSON.stringify(PROJEKT)}).click()`);
    await wait(`document.querySelector("aside h1")`);
    // Neue Fassung der Messung: Die App misst alte Werte von selbst neu.
    for (let i = 0; i < 400 && (await ev(`window.__TAURI_INTERNALS__.invoke("quality_status")`)); i++) await sleep(1000);
    await ev(`document.querySelector(".hinweise .zu")?.click()`);
    await sleep(1500);
    await ev(`[...document.querySelectorAll("aside h2")].find((e) => e.innerText.includes("Einzelbilder"))?.scrollIntoView({ block: "center" })`);
    await shot("10-projekt.jpg");
    console.log("Einzelbilder:", await ev(`[...document.querySelectorAll("aside .stand, aside .merkmale")].map((e) => e.innerText.replace(/\\s+/g, " ")).join(" | ")`));

    start = performance.now();
    await click("button", "Durchsehen");
    await wait(`document.querySelector(".durchsicht img")?.complete && document.querySelector(".lupe canvas")`, 30_000);
    console.log(`Durchsicht mit Bild und Lupe nach ${Math.round(performance.now() - start)} ms`);
    await images(".streifen img");
    await sleep(500);
    await shot("11-durchsicht.jpg");
    console.log("Aufnahme:", await text(".durchsicht h1"), "|", await text(".durchsicht .grund"));

    const steps = [];
    for (let i = 0; i < 6; i++) {
      const before = await ev(`document.querySelector(".buehne img").src`);
      start = performance.now();
      await key("ArrowRight");
      await wait(`document.querySelector(".buehne img").src !== ${JSON.stringify(before)} && document.querySelector(".buehne img").complete && !document.querySelector(".ebene.alt")`, 15_000);
      steps.push(Math.round(performance.now() - start));
      await sleep(450);
    }
    console.log("Blättern in ms:", steps.join(", "));
    await key(" ", "Space");
    await wait(`document.querySelector(".vergleich")`);
    await sleep(400);
    await shot("12-durchsicht-typisch.jpg");
    await key(" ", "Space");
    await key("a", "KeyA");
    await sleep(300);
    await key("b", "KeyB");
    await sleep(300);
    await key("a", "KeyA");
    await sleep(700);
    await shot("13-durchsicht-entschieden.jpg");
    console.log("Entschieden:", await text(".summe"));
    const spur = await ev(`[...document.querySelectorAll(".filter button")].some((e) => e.innerText.includes("Spur"))`);
    if (spur) {
      await click(".filter button", "Spur");
      await wait(`document.querySelector(".buehne line")`, 20_000);
      await sleep(700);
      await shot("14-durchsicht-spur.jpg");
    }
    await click(".summe button", "Verschieben");
    await wait(`document.querySelector("#plan-titel")`, 30_000);
    console.log("Plan:", await text(".dialog h2"), "|", await text(".dialog .zahlen"), "|", await text(".dialog .wege"));
    await shot("15-plan-aussortieren.jpg");
    await click(".dialog button", "Zurück");
    await noJob();
    await key("Escape");
    await wait(`!document.querySelector(".durchsicht")`);
    await sleep(300);
    console.log("Hinweis nach dem Schließen:", await text(".hinweise"));
    await ev(`document.querySelector(".hinweise .zu")?.click()`);

    // ---- Import (ohne Gerät: die Anleitung) und Einstellungen ----
    await click("nav button", "Bibliothek");
    await click("button", "Vom Teleskop holen");
    await wait(`document.querySelector(".inhalt .stand") || document.querySelector(".gruppe") || document.querySelector(".bekannt")`, 60_000);
    await wait(`![...document.querySelectorAll(".inhalt .stand")].some((e) => e.innerText.includes("Vergleicht"))`, 60_000);
    await sleep(500);
    await shot("16-import.jpg");
    console.log("Import:", (await text(".rahmen")).slice(0, 400));
    await click("nav button", "Einstellungen");
    await sleep(500);
    await ev(`[...document.querySelectorAll("h2")].find((e) => e.innerText.includes("Qualität"))?.scrollIntoView({ block: "center" })`);
    await shot("17-einstellungen.jpg");
    await noJob();
  } finally {
    await ev(gemerkt === null ? `localStorage.removeItem("${MERKER}")` : `localStorage.setItem("${MERKER}", ${JSON.stringify(gemerkt)})`);
  }
};
