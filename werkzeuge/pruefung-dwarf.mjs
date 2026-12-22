// Holt Aufnahmen von einem nachgebauten DWARF: alle drei Schreibweisen der Dateinamen, Filter aus Name und shotsInfo.json,
// verworfene Aufnahmen, Mosaikfeld. Ein echtes Gerät ersetzt das nicht.
//
//   STARGAZING_SEESTAR=<Ordner unter target> node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-dwarf.mjs --daten <leerer Ordner im Temp-Verzeichnis> --exe <Prüf-Fassung>
//
// Der Ersatzordner spielt das Gerät und muss auf einem anderen Laufwerk liegen als `--daten`. Danach beide löschen.

import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");

function writeLight(file, seed, { object, filter, exposure, dateObs }) {
  const bytes = 2880 * 20;
  const cards = [
    "SIMPLE  =                    T",
    "BITPIX  =                   16",
    "NAXIS   =                    1",
    `NAXIS1  = ${String(bytes / 2).padStart(20)}`,
    `DATE-OBS= '${dateObs}' / Time end of exposure`,
    `EXPTIME = ${exposure.toFixed(1).padStart(20)}`,
    `FILTER  = '${filter.padEnd(8)}'`,
    `OBJECT  = '${object.padEnd(8)}'`,
    "TELESCOP= 'DWARFIII'",
    "ORIGIN  = 'DWARFLAB'",
    "END",
  ];
  const header = Buffer.alloc(2880, " ");
  cards.forEach((card, index) => header.write(card, index * 80, "latin1"));
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, Buffer.concat([header, crypto.createHash("shake256", { outputLength: bytes }).update(String(seed)).digest()]));
}

const snapshot = (folder) =>
  fs.readdirSync(folder, { recursive: true }).toSorted().map((name) => {
    const stat = fs.statSync(path.join(folder, name));
    return `${name} ${stat.size} ${stat.mtimeMs}`;
  }).join("\n");

export default async ({ ev, wait, shot, click, sleep, cmd, daten }) => {
  const device = process.env.STARGAZING_SEESTAR && path.resolve(process.env.STARGAZING_SEESTAR);
  if (!daten || !path.resolve(daten).toLowerCase().startsWith(os.tmpdir().toLowerCase())) throw new Error("--daten muss im Temp-Verzeichnis liegen");
  if (!device?.startsWith(path.join(root, "target") + path.sep)) throw new Error("STARGAZING_SEESTAR muss unter target liegen");
  await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, height: 940, deviceScaleFactor: 1, mobile: false });
  const check = (name, good, detail = "") => {
    console.log(`${good ? "ok    " : "FEHLER"} ${name}${detail === "" ? "" : `: ${detail}`}`);
    if (!good) process.exitCode = 1;
  };
  const invoke = (command, params = {}) => ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);

  const library = path.join(daten, "bibliothek");
  fs.mkdirSync(library, { recursive: true });
  const astronomy = path.join(device, "Astronomy");
  fs.rmSync(astronomy, { recursive: true, force: true });

  // 1. Schreibweise wie in echten Dateien eines DWARF II, eine Ebene tiefer in DWARF_RAW
  const first = path.join(astronomy, "DWARF_RAW", "DWARF_RAW_TELE_M 31_EXP_15_GAIN_60_2026-12-10-22-00-00-000");
  for (let i = 1; i <= 4; i++)
    writeLight(path.join(first, `M 31_15s60_Astro_20261210-22000${i}207.fits`), i, { object: "M 31", filter: "Astro", exposure: 15, dateObs: `2026-12-10T22:00:0${i}.207` });
  writeLight(path.join(first, "failed_M 31_15s60_Astro_20261210-220009207.fits"), 9, { object: "M 31", filter: "Astro", exposure: 15, dateObs: "2026-12-10T22:00:09.207" });
  fs.writeFileSync(path.join(first, "stacked.fits"), Buffer.alloc(2880));
  fs.writeFileSync(path.join(first, "neues Namensmuster.fits"), Buffer.alloc(2880));
  // 2. Zeitstempel als Name, Filter nur in shotsInfo.json, zwei Nächte
  for (const [night, seed] of [["2026-12-11", 20], ["2026-12-12", 30]]) {
    const session = path.join(astronomy, `DWARF_RAW_TELE_NGC 7000_EXP_30_GAIN_70_${night}-21-00-00-000`);
    for (let i = 1; i <= 3; i++)
      writeLight(path.join(session, `${night}-21-00-0${i}-941.fits`), seed + i, { object: "NGC 7000", filter: "Duo-Band", exposure: 30, dateObs: `${night}T21:00:0${i}.941` });
    fs.writeFileSync(path.join(session, "shotsInfo.json"), JSON.stringify({ RA: 20.98, DEC: 44.5, exp: "30", gain: 70, ir: "Duo-Band", format: "FITS" }));
  }
  // 3. Nur laufende Nummern, Weitwinkel und Kalibrierung: nichts davon wird geholt
  const numbered = path.join(astronomy, "DWARF_RAW_TELE_M 45_EXP_15_GAIN_60_2026-12-13-20-00-00-000");
  for (let i = 0; i < 3; i++) writeLight(path.join(numbered, `000${i}.fits`), 40 + i, { object: "M 45", filter: "Astro", exposure: 15, dateObs: `2026-12-13T20:00:0${i}` });
  writeLight(path.join(astronomy, "DWARF_RAW_WIDE_M 42_EXP_15_GAIN_60_2026-12-13-23-00-00-000", "2026-12-13-23-00-01-000.fits"), 50, { object: "M 42", filter: "VIS", exposure: 15, dateObs: "2026-12-13T23:00:01" });
  writeLight(path.join(astronomy, "CALI_FRAME", "dark", "cam_0", "dark_exp_15.fits"), 51, { object: "", filter: "", exposure: 15, dateObs: "2026-12-01T12:00:00" });

  await wait(`document.querySelector("header nav button")`, 30_000);
  await invoke("set_roots", { roots: [{ path: library, role: "library" }] });
  await ev(`localStorage.setItem("rundgang", JSON.stringify({ seen: [], setUp: true }))`);
  await ev(`location.reload()`);
  await sleep(1500);
  await wait(`document.querySelector("header nav button")`);

  const before = snapshot(astronomy);
  const devices = await invoke("seestar_devices");
  check("Als DWARF erkannt", devices.length === 1 && devices[0].kind === "dwarf", JSON.stringify(devices.map((one) => [one.kind, one.label])));
  const view = await invoke("seestar_read");
  const summary = view.groups.map((group) => `${group.code} ${group.filter} ${group.newCount} → ${group.target.folder}`);
  check("Drei Sitzungen mit 4, 3 und 3 Aufnahmen", view.groups.length === 3 && view.groups.reduce((sum, group) => sum + group.newCount, 0) === 10, summary.join(" | "));
  const america = view.groups.filter((group) => group.sourceDir.includes("NGC 7000"));
  check("Zwei Nächte desselben Ziels kommen in einen Ordner", america.length === 2 && america[0].target.lightsDir === america[1].target.lightsDir, america[0]?.target.folder);
  check("Filter aus shotsInfo.json", america.every((group) => group.filter === "Duo-Band"));
  check("Laufende Nummern werden gemeldet, nicht geholt", view.issues.some((issue) => issue.includes("M 45") && issue.includes("von Hand")));
  check("Unbekannte Namen und Verworfenes werden genannt", view.issues.length === 3 && view.issues.some((issue) => issue.includes("unbekannten Namen")) && view.issues.some((issue) => issue.startsWith("1 Aufnahme hat")), view.issues.join(" | "));

  await click("[data-tour=holen]", "Vom Teleskop holen");
  await wait(`document.querySelectorAll(".gruppe").length === 3`, 20_000);
  await sleep(500);
  await shot("dwarf-1-import.jpg");
  await click("button.zurueck", "Bibliothek");

  const ready = await invoke("seestar_read");
  const plan = await invoke("plan_import", {
    choices: ready.groups.map((group) => ({ key: group.key, target: { folder: group.target.folder }, gone: false, restore: false })),
  });
  check("Plan ohne Einwände", plan.files === 10 && !plan.problems.length && plan.parts.every((part) => !part.problems.length), plan.parts.map((part) => part.title).join(" | "));
  await invoke("start_job", { token: plan.token });
  for (let i = 0; i < 300 && (i < 4 || (await invoke("job_list")).running); i++) await sleep(100);
  const copied = fs.readdirSync(library, { recursive: true }).filter((name) => name.endsWith(".fits"));
  check("Alle zehn sind da", copied.length === 10, [...new Set(copied.map((name) => path.dirname(name)))].join(", "));
  const hash = (file) => crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex");
  const originals = new Map(fs.readdirSync(astronomy, { recursive: true }).filter((name) => name.endsWith(".fits")).map((name) => [path.basename(name), hash(path.join(astronomy, name))]));
  check("Inhalte stimmen", copied.every((name) => originals.get(path.basename(name)) === hash(path.join(library, name))));
  check("Auf dem Gerät hat sich nichts geändert", snapshot(astronomy) === before);
  const again = await invoke("seestar_read");
  check("Beim zweiten Mal ist nichts mehr neu", again.groups.every((group) => group.newCount === 0), again.groups.map((group) => `${group.newCount} neu, ${group.knownCount} bekannt`).join(" | "));

  // Kein DWARF schreibt den Aufnahmeort in seine Dateien (Phase 9). Orte hier sind erfunden.
  await ev(`location.reload()`);
  await sleep(1500);
  await wait(`document.querySelectorAll(".karte").length === 2`, 20_000);
  await wait(`!document.querySelector(".stand")?.innerText.includes("werden gelesen")`, 60_000);
  const projects = await invoke("list_projects");
  const galaxy = projects.find((one) => one.exposure.seconds === 60);
  const nebula = projects.find((one) => one.id !== galaxy?.id);
  const assumed = (project) => invoke("plan_assumed_place", { project: project.id });
  check("Ohne Standort bleibt der Ort offen", JSON.stringify(await assumed(galaxy)) === JSON.stringify({ place: null, frames: 4, manual: false }), JSON.stringify(await assumed(galaxy)));
  const home = await invoke("add_place", { latitude: 50, longitude: 10, name: "Garten" });
  const both = [await assumed(galaxy), await assumed(nebula)];
  check("Der erste Standort gilt für alle Aufnahmen ohne Ort", both.every((one) => one.place === home && !one.manual), JSON.stringify(both));
  const field = await invoke("add_place", { latitude: 51.5, longitude: 10, name: "Feldrand" });
  await invoke("plan_default_place", { place: field });
  await invoke("start_scan", { force: true }).catch(() => {});
  await sleep(300);
  for (let i = 0; i < 200 && (await invoke("scan_status")).running; i++) await sleep(100);
  check("Der Ort bleibt, wenn die Voreinstellung wechselt", (await assumed(galaxy)).place === home);

  await ev(`location.reload()`);
  await sleep(1500);
  await wait(`document.querySelectorAll(".karte").length === 2`, 20_000);
  await ev(`[...document.querySelectorAll(".karte")].find((one) => /Andromeda|M 31/.test(one.innerText)).click()`);
  await wait(`document.querySelector('select[aria-label="Standort dieser Aufnahmen"]')`, 10_000);
  const hint = () => ev(`document.querySelector('select[aria-label="Standort dieser Aufnahmen"]').parentElement.innerText.replace(/\\s+/g, " ")`);
  check("Die Projektseite sagt, dass der Ort angenommen ist", (await hint()).includes("4 Aufnahmen nennen keinen Aufnahmeort. Angenommen ist"), await hint());
  await ev(`document.querySelector('select[aria-label="Standort dieser Aufnahmen"]').scrollIntoView({ block: "center" })`);
  await sleep(300);
  await shot("dwarf-2-ort.jpg");
  await ev(`document.querySelector('select[aria-label="Standort dieser Aufnahmen"]').focus()`);
  await cmd("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", windowsVirtualKeyCode: 27 });
  await cmd("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", windowsVirtualKeyCode: 27 });
  await sleep(300);
  check("Esc in der Auswahl verlässt die Projektseite nicht", await ev(`!!document.querySelector('select[aria-label="Standort dieser Aufnahmen"]')`));
  await ev(`(() => { const list = document.querySelector('select[aria-label="Standort dieser Aufnahmen"]'); list.value = "${field}"; list.dispatchEvent(new Event("change", { bubbles: true })); })()`);
  await wait(`document.querySelector('select[aria-label="Standort dieser Aufnahmen"]')?.parentElement.innerText.includes("den du gewählt hast")`, 5000);
  const [chosen, other] = [await assumed(galaxy), await assumed(nebula)];
  check("Die Wahl gilt nur für dieses Projekt", chosen.place === field && chosen.manual && other.place === home && !other.manual, JSON.stringify([chosen, other]));
};
