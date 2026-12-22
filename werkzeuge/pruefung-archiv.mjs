// Prüft Archivieren, Zurückholen, Aussortieren, Rückgängig, Auftragsreihen, Abbrechen, Aufräumen und optional den
// Import vom Seestar in der App mit künstlichen Dateien in einem Temp-Ordner. Berührt weder Astro-Ordner noch Index
// des Nutzers. Aufräumen und Archivieren mit „In den Papierkorb“ legen künstliche Testdateien (wenige MB) in den
// echten Papierkorb des Laufwerks, auf dem der Temp-Ordner liegt.
//
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-archiv.mjs --daten <leerer Ordner im Temp-Verzeichnis>
//
// Für den Import-Teil zusätzlich STARGAZING_SEESTAR=<Ordner unter target, auf einem anderen Laufwerk als --daten>.
// Braucht gut 5 GB im Temp-Verzeichnis. Danach beide Ordner löschen.

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { writeFits } from "./pruefung-bibliothek.mjs";

const BIG_DATA_BYTES = 24 * 2880 * 364; // 25.159.680 Bytes (~24 MiB), Vielfaches von 2880
const STATUS_LATER_KEY = "status-spaeter";

/** FITS-Einzelaufnahme mit eigenem Inhalt: Kopf plus `bytes` (auf 2880 aufgerundet) aus einem festen Zufallsstrom. */
function writeLight(file, seed, bytes, { object = "NGC 7000", filter = "LP", exposure = 10.0, dateObs = null } = {}) {
  const padded = Math.ceil(bytes / 2880) * 2880;
  const cards = [
    "SIMPLE  =                    T",
    "BITPIX  =                   16",
    "NAXIS   =                    1",
    `NAXIS1  = ${String(padded / 2).padStart(20)}`,
    `OBJECT  = '${object.padEnd(8)}'`,
    `FILTER  = '${filter.padEnd(8)}'`,
    `EXPTIME = ${exposure.toFixed(1).padStart(20)}`,
    ...(dateObs ? [`DATE-OBS= '${dateObs}'`] : []),
    "END",
  ];
  const header = Buffer.alloc(2880, " ");
  cards.forEach((card, index) => header.write(card, index * 80, "latin1"));
  const data = Buffer.alloc(padded);
  let state = (seed * 2654435761) >>> 0;
  for (let i = 0; i < data.length; i += 4) {
    state = (Math.imul(state, 1103515245) + 12345) >>> 0;
    data.writeUInt32LE(state, i);
  }
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, Buffer.concat([header, data]));
}

/** Große FITS-Einzelaufnahme (~24 MB, Größe ein Vielfaches von 2880) für Abbruch-Prüfungen auf SSDs. */
function writeBigLight(file, { object = "NGC 1499", filter = "LP", exposure = 10.0, dateObs = null } = {}) {
  const cards = [
    "SIMPLE  =                    T",
    "BITPIX  =                    8",
    "NAXIS   =                    1",
    `NAXIS1  = ${String(BIG_DATA_BYTES).padStart(20)}`,
    `OBJECT  = '${object.padEnd(8)}'`,
    `FILTER  = '${filter.padEnd(8)}'`,
    `EXPTIME = ${exposure.toFixed(1).padStart(20)}`,
    ...(dateObs ? [`DATE-OBS= '${dateObs}'`] : []),
    "END",
  ];
  const header = Buffer.alloc(2880, " ");
  cards.forEach((card, index) => header.write(card, index * 80, "latin1"));
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, Buffer.concat([header, crypto.randomBytes(BIG_DATA_BYTES)]));
}

const sha = (file) => crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex");
const listFiles = (dir) => (fs.existsSync(dir) ? fs.readdirSync(dir).sort() : []);
const fitFiles = (dir) => listFiles(dir).filter((name) => /\.fits?$/i.test(name));

/** Liest alle `_Pruefsummen-*.b3`-Listen in `dir` als Map<Dateiname, komplette Zeile>. */
function readChecksums(dir) {
  const files = listFiles(dir).filter((name) => /^_pruefsummen-.*\.b3$/i.test(name));
  const entries = new Map();
  for (const file of files) {
    const text = fs.readFileSync(path.join(dir, file), "utf8").trim();
    if (!text) continue;
    for (const line of text.split(/\r?\n/)) {
      const match = /^([0-9a-f]{64}) {2}(.+)$/i.exec(line);
      if (match) entries.set(match[2], line);
    }
  }
  return { files, entries };
}

/** Erfasst alle Dateien unter `root` mit relativem Pfad, Größe, Änderungszeit und SHA-256. */
function snapshotTree(root) {
  const entries = new Map();
  const walk = (dir, prefix) => {
    if (!fs.existsSync(dir)) return;
    for (const item of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const full = path.join(dir, item.name);
      const rel = prefix ? `${prefix}/${item.name}` : item.name;
      if (item.isDirectory()) {
        walk(full, rel);
      } else if (item.isFile()) {
        const stat = fs.statSync(full);
        entries.set(rel, { size: stat.size, mtimeMs: stat.mtimeMs, sha: sha(full) });
      }
    }
  };
  walk(root, "");
  return entries;
}

/** Vergleicht zwei Baum-Abbilder; leerer Text heißt: identisch. */
function diffSnapshots(before, after) {
  if (before.size !== after.size) return `Dateizahl ${before.size} → ${after.size}`;
  for (const [rel, oldEntry] of before) {
    const newEntry = after.get(rel);
    if (!newEntry) return `fehlt: ${rel}`;
    if (
      oldEntry.size !== newEntry.size ||
      Math.abs(oldEntry.mtimeMs - newEntry.mtimeMs) >= 2 ||
      oldEntry.sha !== newEntry.sha
    ) {
      return `geändert: ${rel} (size ${oldEntry.size}/${newEntry.size}, mtime ${oldEntry.mtimeMs}/${newEntry.mtimeMs}, sha gleich=${oldEntry.sha === newEntry.sha})`;
    }
  }
  return "";
}

const allProblems = (plan) => [...(plan?.problems ?? []), ...(plan?.parts ?? []).flatMap((part) => part.problems ?? [])];
const sumCopyBytes = (plan) => (plan?.parts ?? []).reduce((sum, part) => sum + part.copyBytes, 0);
const sumExisting = (plan) => (plan?.parts ?? []).reduce((sum, part) => sum + part.existing, 0);
const archiveItem = (lightSetId, rejected = "take", target = null) => ({ lightSetId, target, rejected });
const importTargetChoice = (group) =>
  group.target.kind === "project" ? { projectId: group.target.projectId } : { folder: group.target.folder };

export default async ({ ev, wait, shot, click, sleep, daten }) => {
  const within = (folder, parent) => path.resolve(folder).toLowerCase().startsWith(path.resolve(parent).toLowerCase() + path.sep);
  if (!daten || !within(daten, process.env.TEMP)) {
    throw new Error("Nur mit --daten <Ordner im Temp-Verzeichnis> benutzen");
  }
  const seestarEnv = process.env.STARGAZING_SEESTAR?.trim();
  const seestarDir = seestarEnv ? path.resolve(seestarEnv) : null;
  // Dieses Skript löscht dort `MyWorks`: Das echte Seestar darf nie gemeint sein.
  if (seestarDir && !within(seestarDir, path.join(import.meta.dirname, "..", "target"))) {
    throw new Error(`STARGAZING_SEESTAR muss im target-Ordner des Projekts liegen: ${seestarDir}`);
  }
  if (seestarDir && seestarDir.slice(0, 2).toLowerCase() === path.resolve(daten).slice(0, 2).toLowerCase()) {
    throw new Error(`STARGAZING_SEESTAR (${seestarDir}) muss auf einem anderen Laufwerk als --daten (${daten}) liegen`);
  }

  const library = path.join(daten, "bibliothek");
  const archive = path.join(daten, "archiv");
  const archive2 = path.join(daten, "archiv2");
  const lights = path.join(library, "Testnebel", "lights");
  const big = path.join(library, "Grossnebel", "lights");
  const process_ = path.join(library, "Testnebel", "process");
  const sortLibLights = path.join(library, "Sortiernebel", "lights");
  const sortLibOut = path.join(library, "Sortiernebel", "aussortiert");
  const sortArchLights = path.join(archive, "Sortiernebel", "lights");
  const sortArchOut = path.join(archive, "Sortiernebel", "aussortiert");
  const mitLights = path.join(library, "Mitnebel", "lights");
  const mitOut = path.join(library, "Mitnebel", "aussortiert");
  const wegLights = path.join(library, "Wegnebel", "lights");
  const wegOut = path.join(library, "Wegnebel", "aussortiert");
  const reihe1 = path.join(library, "Reihe1", "lights");
  const reihe2 = path.join(library, "Reihe2", "lights");

  // Testnebel: 12 lights (NGC 7000), Siril-Zwischendateien, Stack lights.fit mit pixelgleicher _og.fit.
  for (let i = 1; i <= 12; i++) {
    writeLight(path.join(lights, `Light_${String(i).padStart(3, "0")}.fit`), i, 200_000, { object: "NGC 7000" });
  }
  const conversion = [];
  for (let i = 1; i <= 3; i++) {
    const n = String(i).padStart(5, "0");
    for (const prefix of ["", "pp_", "r_pp_"]) {
      writeLight(path.join(process_, `${prefix}light_${n}.fit`), 100 + i, 50_000, { object: "NGC 7000" });
    }
    conversion.push(`'${path.join(lights, `Light_${String(i).padStart(3, "0")}.fit`)}' -> '../process\\light_${n}.fit'`);
  }
  for (const prefix of ["", "pp_", "r_pp_"]) fs.writeFileSync(path.join(process_, `${prefix}light_.seq`), "#Siril sequence file\n");
  fs.writeFileSync(path.join(process_, "light_conversion.txt"), `${conversion.join("\n")}\n`);
  writeFits(path.join(process_, "lights.fit"), "NGC 7000", { filter: "LP" });
  writeFits(path.join(library, "Testnebel", "Testnebel_og.fit"), "NGC 7000", { filter: "mixed" });

  // Grossnebel: genug Daten (48 × 24 MB), um auch auf einer SSD mitten im Kopieren abzubrechen.
  for (let i = 1; i <= 48; i++) {
    writeBigLight(path.join(big, `Light_${String(i).padStart(3, "0")}.fit`), { object: "NGC 1499" });
  }

  // Sortiernebel (Abschnitte A–C): 10 lights, eigenes Objekt, damit Archiv und Import eindeutig bleiben.
  for (let i = 1; i <= 10; i++) {
    writeLight(path.join(sortLibLights, `Light_${String(i).padStart(3, "0")}.fit`), 200 + i, 200_000, { object: "M 42" });
  }

  // Mitnebel und Wegnebel (Abschnitt D): je 5 lights und 2 in aussortiert.
  for (let i = 1; i <= 5; i++) {
    writeLight(path.join(mitLights, `Light_${String(i).padStart(3, "0")}.fit`), 300 + i, 200_000, { object: "M 31" });
    writeLight(path.join(wegLights, `Light_${String(i).padStart(3, "0")}.fit`), 400 + i, 200_000, { object: "M 45" });
  }
  for (let i = 6; i <= 7; i++) {
    writeLight(path.join(mitOut, `Light_${String(i).padStart(3, "0")}.fit`), 300 + i, 200_000, { object: "M 31" });
    writeLight(path.join(wegOut, `Light_${String(i).padStart(3, "0")}.fit`), 400 + i, 200_000, { object: "M 45" });
  }

  // Reihe1 und Reihe2 (Abschnitt E): je 24 große Dateien in einem Plan zum Abbrechen einer Auftragsreihe.
  for (let i = 1; i <= 24; i++) {
    writeBigLight(path.join(reihe1, `Light_${String(i).padStart(3, "0")}.fit`), { object: "NGC 2244" });
    writeBigLight(path.join(reihe2, `Light_${String(i).padStart(3, "0")}.fit`), { object: "NGC 6960" });
  }

  fs.mkdirSync(archive, { recursive: true });
  fs.mkdirSync(archive2, { recursive: true });

  // Spiegelnebel: Im Archiv zeigt eine Abzweigung (Junction) auf den Projektordner. Das vorgeschlagene Ziel wäre
  // dieselbe Datei wie die Quelle; die App muss das ablehnen (unabhängige Prüfung, Befund R1).
  const mirror = path.join(library, "Spiegelnebel");
  for (let i = 1; i <= 2; i++) {
    writeLight(path.join(mirror, "lights", `Light_${String(i).padStart(3, "0")}.fit`), 500 + i, 50_000, { object: "NGC 6888" });
  }
  fs.symlinkSync(mirror, path.join(archive, "Spiegelnebel"), "junction");

  const originals = new Map(fitFiles(lights).map((name) => [name, sha(path.join(lights, name))]));
  const times = new Map(fitFiles(lights).map((name) => [name, fs.statSync(path.join(lights, name)).mtimeMs]));
  const sortOriginals = new Map(fitFiles(sortLibLights).map((name) => [name, sha(path.join(sortLibLights, name))]));
  const sortTimes = new Map(fitFiles(sortLibLights).map((name) => [name, fs.statSync(path.join(sortLibLights, name)).mtimeMs]));
  const sortSizes = new Map(fitFiles(sortLibLights).map((name) => [name, fs.statSync(path.join(sortLibLights, name)).size]));
  const mitLightsBefore = new Map(fitFiles(mitLights).map((name) => [name, sha(path.join(mitLights, name))]));
  const mitOutBefore = new Map(fitFiles(mitOut).map((name) => [name, sha(path.join(mitOut, name))]));
  const wegLightsBefore = new Map(fitFiles(wegLights).map((name) => [name, sha(path.join(wegLights, name))]));

  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const check = (what, ok, detail = "") => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}${ok || !detail ? "" : ` (${detail})`}`);
    if (!ok) process.exitCode = 1;
  };

  /** Wartet, bis Einlesen und automatische Qualitätsmessung beide fertig und kurz stabil inaktiv sind. */
  const settled = async (timeoutMs = 180_000) => {
    const deadline = performance.now() + timeoutMs;
    await sleep(400);
    let quietSince = null;
    while (performance.now() < deadline) {
      const scan = await invoke("scan_status");
      const quality = await invoke("quality_status");
      if (!scan.running && quality === null) {
        if (quietSince === null) quietSince = performance.now();
        // Kurze Ruhephase fängt das direkt nach scan-finished startende quality::after_scan ab.
        if (performance.now() - quietSince >= 500) return;
      } else {
        quietSince = null;
      }
      await sleep(100);
    }
    throw new Error("Einlesen oder Qualitätsmessung wurde nicht rechtzeitig fertig");
  };

  const rescan = async (force = false) => {
    for (let i = 0; i < 60; i++) {
      const result = await invoke("start_scan", { force });
      if (result !== "blocked") break;
      await sleep(250);
    }
    await settled();
  };

  /** Wartet, bis eine gestartete Auftragsreihe fertig ist, danach auf Einlesen und Qualitätsmessung. */
  const waitJobs = async (ids, { started = performance.now(), during, timeoutMs = 180_000 } = {}) => {
    let duringError = null;
    if (during) {
      try {
        await during(ids);
      } catch (error) {
        duringError = error;
        await invoke("cancel_job").catch(() => {});
      }
    }
    const deadline = performance.now() + timeoutMs;
    while (performance.now() < deadline) {
      const list = await invoke("job_list");
      if (!list.running) {
        const all = [...list.open, ...list.history];
        const jobs = ids.map((id) => all.find((entry) => entry.id === id) ?? null);
        const seconds = (performance.now() - started) / 1000;
        await settled();
        return { ids, jobs, job: jobs[0], seconds, duringError };
      }
      await sleep(100);
    }
    throw new Error(`Aufträge ${ids.join(",")} wurden nach ${timeoutMs / 1000} s nicht fertig`);
  };

  /** Startet alle Aufträge eines Plans und liefert alle Endzustände samt Dauer. */
  const runPlan = async (plan, during) => {
    const started = performance.now();
    const ids = await invoke("start_job", { token: plan.token });
    return waitJobs(ids, { started, during });
  };

  /** Wartet direkt über `job_list().progress`, bis im Kopierlauf mindestens `minDone` Dateien fertig sind. */
  const waitCopying = async (minDone = 2, timeoutMs = 60_000) => {
    const deadline = performance.now() + timeoutMs;
    while (performance.now() < deadline) {
      const { progress, running } = await invoke("job_list");
      if (progress?.state === "copying" && progress.filesDone >= minDone) return true;
      if (!running) return false;
      await sleep(50);
    }
    return false;
  };

  const openStorageTab = async (tabLabel) => {
    await click("header nav button", "Speicher");
    await wait("document.querySelector('.reiter button')", 20_000);
    await click(".reiter button", tabLabel);
  };

  const closeNotice = () => ev("document.querySelectorAll('.hinweise .zu').forEach((button) => button.click())").catch(() => {});
  const offers = () => invoke("archive_offers");
  const lightSetOf = (list, name) => list.find((offer) => offer.source.toLowerCase().includes(`\\${name.toLowerCase()}\\`));

  /** Führt einen Prüfabschnitt isoliert aus, damit ein Fehler die übrigen Abschnitte nicht abbricht. */
  const section = async (label, fn) => {
    try {
      await fn();
    } catch (error) {
      check(`${label}: unerwarteter Fehler`, false, error instanceof Error ? error.message : String(error));
      await invoke("cancel_job").catch(() => {});
      const deadline = performance.now() + 30_000;
      while (performance.now() < deadline) {
        const list = await invoke("job_list").catch(() => ({ running: false }));
        if (!list.running) break;
        await sleep(150);
      }
      await settled(60_000).catch(() => {});
      await ev("document.querySelector('.dialog .knoepfe button')?.click()").catch(() => {});
    }
  };

  await wait("document.querySelector('header')", 30_000);
  const savedStatusLater = await ev(`localStorage.getItem(${JSON.stringify(STATUS_LATER_KEY)})`);
  // Beim ersten Öffnen von „Speicher“ den Statusdialog unterdrücken; am Ende wiederherstellen.
  await ev(`localStorage.setItem(${JSON.stringify(STATUS_LATER_KEY)}, "1")`);

  try {
    await settled();
    await invoke("set_roots", {
      roots: [
        { path: library, role: "library" },
        { path: archive, role: "archive" },
        { path: archive2, role: "archive" },
      ],
    });
    await rescan(false);

    const target = path.join(archive, "Testnebel", "lights");

    // 0. Verknüpfung im Zielpfad: Plan lehnt ab, nichts wird angefasst
    await section("0. Verknüpfung im Zielpfad", async () => {
      const available = await offers();
      const mirrorOffer = lightSetOf(available.archive, "Spiegelnebel");
      check("Spiegelnebel als Angebot gefunden", Boolean(mirrorOffer), JSON.stringify(available.archive));
      if (!mirrorOffer) return;
      const mirrorPlan = await invoke("plan_archive", { items: [archiveItem(mirrorOffer.lightSetId)] });
      const problems = allProblems(mirrorPlan);
      check(
        "Verknüpfung im Zielpfad wird abgelehnt",
        problems.some((problem) => problem.includes("Verknüpfung")),
        JSON.stringify(problems),
      );
      check("Spiegelnebel unberührt", fitFiles(path.join(mirror, "lights")).length === 2);
    });

    // 1. Archivieren über die Oberfläche
    await section("1. Archivieren über die Oberfläche", async () => {
      const available = await offers();
      const testOffer = lightSetOf(available.archive, "Testnebel");
      check("Angebot zum Archivieren mit Vorschlag im Archivordner", testOffer?.target === target, JSON.stringify(testOffer));
      if (!testOffer) return;
      await openStorageTab("Archivieren und Zurückholen");
      await wait(
        "[...document.querySelectorAll('.schmal li')].some((row) => row.querySelector('input[type=\"checkbox\"]') && row.innerText.includes('Testnebel'))",
        30_000,
      );
      await closeNotice();
      await shot("archiv-1-angebote.jpg");
      await ev(`(() => {
        const row = [...document.querySelectorAll('.schmal li')].find((li) => li.querySelector('input[type="checkbox"]') && li.innerText.includes('Testnebel'));
        if (!row) throw new Error("Zeile Testnebel nicht gefunden");
        const box = row.querySelector('input[type="checkbox"]');
        if (!box.checked) box.click();
      })()`);
      await wait("document.querySelector('.auswahl button.voll')", 15_000);
      await click(".auswahl button", "Archivieren …");
      await wait("document.querySelector('.dialog')", 20_000);
      await shot("archiv-2-plan.jpg");
      await click(".dialog button", "Zurück");
      await wait("!document.querySelector('.dialog')", 15_000);
      await click(".auswahl button", "Auswahl aufheben");
      await wait("!document.querySelector('.auswahl')", 15_000);

      const plan = await invoke("plan_archive", { items: [archiveItem(testOffer.lightSetId)] });
      check(
        "Plan: 12 Dateien, keine Probleme",
        plan.files === 12 && plan.parts.length === 1 && allProblems(plan).length === 0,
        JSON.stringify(allProblems(plan)),
      );
      const moved = await runPlan(plan);
      const targetFiles = fitFiles(target);
      check("Auftrag fertig", moved.ids.length === 1 && moved.job?.state === "done", `${moved.job?.state}: ${moved.job?.message}`);
      check("Quelle gelöscht und Ordner entfernt", !fs.existsSync(lights));
      check("12 Dateien im Archiv", targetFiles.length === 12, targetFiles.join());
      check("Inhalt im Archiv gleich", targetFiles.every((name) => sha(path.join(target, name)) === originals.get(name)));
      check(
        "Änderungszeit erhalten",
        targetFiles.every((name) => Math.abs(fs.statSync(path.join(target, name)).mtimeMs - times.get(name)) < 2),
      );
      const own = listFiles(target).filter((name) => name.startsWith("_"));
      const sums = own.find((name) => name.endsWith(".b3"));
      const sumLines = sums ? fs.readFileSync(path.join(target, sums), "utf8").trim().split(/\r?\n/) : [];
      check("Prüfsummenliste und Erklärung im Archiv", own.length === 2 && sumLines.length === 12, own.join());
      check("Liste im Format von b3sum", sumLines.every((line) => /^[0-9a-f]{64} {2}Light_\d{3}\.fit$/.test(line)));
      check("Keine Zwischendateien", !listFiles(target).some((name) => name.includes(".part-")));
      const project = (await invoke("list_projects")).find((entry) => entry.name === "Testnebel");
      check("Projekt meldet lights im Archiv", project?.lights === "archived", project?.lights);
      console.log(`Archivieren: ${moved.seconds.toFixed(1)} s`);
    });

    // 2. Zurückholen: Kopie in den Projektordner, Archiv bleibt
    await section("2. Zurückholen", async () => {
      const available = await offers();
      const restoreOffer = lightSetOf(available.restore, "Testnebel");
      check("Angebot zum Zurückholen", restoreOffer?.target === lights, JSON.stringify(restoreOffer));
      if (!restoreOffer) return;
      const restorePlan = await invoke("plan_restore", { lightSetId: restoreOffer.lightSetId });
      check("Zurückholen-Plan ohne Probleme", restorePlan.files === 12 && allProblems(restorePlan).length === 0, JSON.stringify(allProblems(restorePlan)));
      const restored = await runPlan(restorePlan);
      check("Zurückholen fertig", restored.job?.state === "done", `${restored.job?.state}: ${restored.job?.message}`);
      check(
        "Dateien wieder im Projekt, gleich",
        [...originals].every(([name, hash]) => fs.existsSync(path.join(lights, name)) && sha(path.join(lights, name)) === hash),
      );
      check("Archiv unverändert", fitFiles(target).length === 12);
    });

    // 3. Erneut archivieren: gleiche Dateien am Ziel werden erkannt, nichts wird neu kopiert
    await section("3. Erneut archivieren", async () => {
      const available = await offers();
      const again = lightSetOf(available.archive, "Testnebel");
      check("Angebot kennt die Dateien im Archiv", again?.existingAtTarget === 12, JSON.stringify(again));
      if (!again) return;
      const againPlan = await invoke("plan_archive", { items: [archiveItem(again.lightSetId)] });
      check("Plan kopiert nichts neu", sumCopyBytes(againPlan) === 0 && sumExisting(againPlan) === 12, JSON.stringify(againPlan));
      const second = await runPlan(againPlan);
      const secondFiles = await invoke("job_files", { id: second.ids[0] });
      check(
        "Zweites Archivieren fertig, Quelle weg",
        second.job?.state === "done" && !fs.existsSync(lights),
        `${second.job?.state}: ${second.job?.message}`,
      );
      check("Alle als schon vorhanden erkannt", secondFiles.length === 12 && secondFiles.every((file) => file.state === "deleted"));
    });

    // 4. Abbrechen mitten im Kopieren: Kopien verschwinden, Quelle bleibt vollständig
    await section("4. Abbrechen mitten im Kopieren", async () => {
      await openStorageTab("Archivieren und Zurückholen");
      const bigOffer = lightSetOf((await offers()).archive, "Grossnebel");
      check("Grossnebel als Angebot gefunden", Boolean(bigOffer));
      if (!bigOffer) return;
      const bigBefore = new Map(fitFiles(big).map((name) => [name, sha(path.join(big, name))]));
      let shotTaken = false;
      const cancelPlan = await invoke("plan_archive", { items: [archiveItem(bigOffer.lightSetId)] });
      const cancelled = await runPlan(cancelPlan, async () => {
        await wait(
          "document.querySelector('.auftrag.laeuft .etikett')?.textContent.startsWith('Kopiert') && Number(document.querySelector('.auftrag.laeuft p.zahl')?.textContent.trim().split(' ')[0]) >= 2",
          60_000,
        );
        await shot("archiv-3-laeuft.jpg");
        shotTaken = true;
        await invoke("cancel_job");
      });
      const bigTarget = path.join(archive, "Grossnebel");
      check("Laufender Auftrag sichtbar", shotTaken && !cancelled.duringError, String(cancelled.duringError ?? ""));
      check("Abgebrochen", cancelled.job?.state === "cancelled", `${cancelled.job?.state}: ${cancelled.job?.message}`);
      check(
        "Ziel ohne Reste",
        !fs.existsSync(bigTarget) || listFiles(path.join(bigTarget, "lights")).length === 0,
        listFiles(path.join(bigTarget, "lights")).join(),
      );
      check("Quelle vollständig", [...bigBefore].every(([name, hash]) => sha(path.join(big, name)) === hash));

      // Ganz archivieren, um den Durchsatz zu sehen
      const fullOffer = lightSetOf((await offers()).archive, "Grossnebel");
      check("Grossnebel weiterhin zum Archivieren angeboten", Boolean(fullOffer));
      if (!fullOffer) return;
      const full = await runPlan(await invoke("plan_archive", { items: [archiveItem(fullOffer.lightSetId)] }));
      const mb = [...bigBefore.keys()].reduce((sum, name) => sum + fs.statSync(path.join(bigTarget, "lights", name)).size, 0) / 1e6;
      check("Großer Auftrag fertig", full.job?.state === "done", `${full.job?.state}: ${full.job?.message}`);
      console.log(`Durchsatz (Kopieren und Zurücklesen auf derselben Platte): ${(mb / full.seconds).toFixed(0)} MB/s, ${full.seconds.toFixed(1)} s für ${mb.toFixed(0)} MB`);
    });

    // A. Aussortieren in Bibliothek und Archiv
    let sortProject = null;
    let sortJobIds = [];
    let sortSumsBefore = null;
    const sortPick3 = ["Light_001.fit", "Light_002.fit", "Light_003.fit"];
    const sortStay7 = Array.from({ length: 7 }, (_, index) => `Light_${String(index + 4).padStart(3, "0")}.fit`);

    await section("A. Aussortieren in Bibliothek und Archiv", async () => {
      // Erst archivieren und zurückholen, damit im Archiv eine Prüfsummenliste entsteht.
      const sortOffer = lightSetOf((await offers()).archive, "Sortiernebel");
      check("A: Sortiernebel zum Archivieren gefunden", Boolean(sortOffer));
      if (!sortOffer) return;
      const archRes = await runPlan(await invoke("plan_archive", { items: [archiveItem(sortOffer.lightSetId)] }));
      check("A: Sortiernebel archiviert", archRes.job?.state === "done", `${archRes.job?.state}: ${archRes.job?.message}`);
      const sortRestoreOffer = lightSetOf((await offers()).restore, "Sortiernebel");
      check("A: Sortiernebel zum Zurückholen gefunden", Boolean(sortRestoreOffer));
      if (!sortRestoreOffer) return;
      const restRes = await runPlan(await invoke("plan_restore", { lightSetId: sortRestoreOffer.lightSetId }));
      check("A: Sortiernebel zurückgeholt", restRes.job?.state === "done", `${restRes.job?.state}: ${restRes.job?.message}`);

      sortSumsBefore = readChecksums(sortArchLights);
      check("A: Prüfsummenliste im Archiv hat 10 Einträge", sortSumsBefore.entries.size === 10, `gefunden=${sortSumsBefore.entries.size}`);

      sortProject = (await invoke("list_projects")).find((entry) => entry.name === "Sortiernebel") ?? null;
      check("A: Projekt Sortiernebel im Index", Boolean(sortProject));
      if (!sortProject) return;

      const sortPlan = await invoke("plan_sort", {
        projectId: sortProject.id,
        lights: sortPick3.map((fileName) => ({ fileName, sizeBytes: sortSizes.get(fileName) })),
        out: true,
      });
      check(
        "A: Plan hat zwei Teile und keine Probleme",
        sortPlan.parts.length === 2 && sortPlan.files === 6 && allProblems(sortPlan).length === 0,
        `parts=${sortPlan.parts.length}, files=${sortPlan.files}, problems=${JSON.stringify(allProblems(sortPlan))}`,
      );
      const sortRes = await runPlan(sortPlan);
      sortJobIds = sortRes.ids;
      check(
        "A: Beide Aussortieren-Aufträge fertig",
        sortRes.ids.length === 2 && sortRes.jobs.every((job) => job?.state === "done"),
        JSON.stringify(sortRes.jobs.map((job) => [job?.id, job?.state, job?.message])),
      );

      check(
        "A: Je 3 in aussortiert und 7 in lights (Bibliothek und Archiv)",
        fitFiles(sortLibOut).join() === sortPick3.join() &&
          fitFiles(sortArchOut).join() === sortPick3.join() &&
          fitFiles(sortLibLights).join() === sortStay7.join() &&
          fitFiles(sortArchLights).join() === sortStay7.join(),
        `libOut=${fitFiles(sortLibOut).length}, archOut=${fitFiles(sortArchOut).length}, lib=${fitFiles(sortLibLights).length}, arch=${fitFiles(sortArchLights).length}`,
      );
      const contentAndTimeOk = [
        [sortLibOut, sortPick3],
        [sortArchOut, sortPick3],
        [sortLibLights, sortStay7],
        [sortArchLights, sortStay7],
      ].every(([dir, names]) =>
        names.every(
          (name) =>
            sha(path.join(dir, name)) === sortOriginals.get(name) &&
            Math.abs(fs.statSync(path.join(dir, name)).mtimeMs - sortTimes.get(name)) < 2,
        ),
      );
      check("A: Inhalte und Änderungszeiten an beiden Orten unverändert", contentAndTimeOk);

      const archLightsSums = readChecksums(sortArchLights);
      const archOutSums = readChecksums(sortArchOut);
      check(
        "A: Archivliste in lights hat 7 passende Einträge",
        archLightsSums.entries.size === 7 &&
          sortStay7.every((name) => archLightsSums.entries.get(name) === sortSumsBefore.entries.get(name)),
        `lights=${archLightsSums.entries.size}`,
      );
      check(
        "A: Archivliste in aussortiert hat 3 passende Einträge",
        archOutSums.entries.size === 3 &&
          sortPick3.every((name) => archOutSums.entries.get(name) === sortSumsBefore.entries.get(name)),
        `aussortiert=${archOutSums.entries.size}`,
      );

      const card = (await invoke("list_projects")).find((entry) => entry.name === "Sortiernebel");
      check(
        "A: Projektkarte zählt 7 Aufnahmen und 3 aussortierte",
        card?.exposure?.count === 7 && card?.rejected?.count === 3,
        JSON.stringify({ exposure: card?.exposure?.count, rejected: card?.rejected?.count }),
      );

      // Verlauf mit „Rückgängig“-Knopf zeigen, bevor Abschnitt B die Aufträge zurücknimmt.
      await openStorageTab("Verlauf");
      await wait(
        "document.querySelector('.schmal h2')?.textContent === 'Verlauf' && [...document.querySelectorAll('.schmal button')].some((button) => button.innerText.includes('Rückgängig'))",
        20_000,
      );
      await closeNotice();
      await sleep(200);
      await shot("archiv-6-aussortiert.jpg");
    });

    // B. Rückgängig
    await section("B. Rückgängig", async () => {
      if (sortJobIds.length !== 2 || !sortSumsBefore) {
        check("B: Voraussetzung aus Abschnitt A fehlt", false, `sortJobIds=${JSON.stringify(sortJobIds)}`);
        return;
      }
      const undoStarted = performance.now();
      const undoIds = await invoke("undo_job", { id: sortJobIds[0] });
      const undoRes = await waitJobs(undoIds, { started: undoStarted });
      check(
        "B: undo_job einer ID holt beide Aufträge zurück",
        undoIds.length === 2 && undoRes.jobs.every((job) => job?.state === "done"),
        JSON.stringify(undoRes.jobs.map((job) => [job?.id, job?.state, job?.message])),
      );
      check(
        "B: Wieder 10 und 10 in lights, kein Ordner aussortiert mehr",
        fitFiles(sortLibLights).length === 10 &&
          fitFiles(sortArchLights).length === 10 &&
          !fs.existsSync(sortLibOut) &&
          !fs.existsSync(sortArchOut),
        `lib=${fitFiles(sortLibLights).length}, arch=${fitFiles(sortArchLights).length}, libOut=${fs.existsSync(sortLibOut)}, archOut=${fs.existsSync(sortArchOut)}`,
      );
      const allIntact = [sortLibLights, sortArchLights].every((dir) =>
        [...sortOriginals].every(([name, hash]) => sha(path.join(dir, name)) === hash),
      );
      check("B: Alle 20 Dateien inhaltlich unverändert", allIntact);
      const sumsAfterUndo = readChecksums(sortArchLights);
      check(
        "B: Archivliste hat wieder alle 10 ursprünglichen Einträge",
        sumsAfterUndo.entries.size === 10 &&
          [...sortSumsBefore.entries].every(([name, line]) => sumsAfterUndo.entries.get(name) === line),
        `entries=${sumsAfterUndo.entries.size}`,
      );
      const card = (await invoke("list_projects")).find((entry) => entry.name === "Sortiernebel");
      check(
        "B: Projektkarte zählt wieder 10 Aufnahmen und 0 aussortierte",
        card?.exposure?.count === 10 && card?.rejected?.count === 0,
        JSON.stringify({ exposure: card?.exposure?.count, rejected: card?.rejected?.count }),
      );
      const history = (await invoke("job_list")).history;
      const oldJobs = sortJobIds.map((id) => history.find((entry) => entry.id === id));
      check(
        "B: Verlauf zeigt bei beiden alten Aufträgen undoneBy",
        oldJobs.every((job) => job?.undoneBy !== null && undoIds.includes(job.undoneBy)),
        JSON.stringify(oldJobs.map((job) => [job?.id, job?.undoneBy])),
      );
      let secondError = null;
      try {
        await invoke("undo_job", { id: sortJobIds[0] });
      } catch (error) {
        secondError = error instanceof Error ? error.message : String(error);
      }
      check("B: Zweites undo_job derselben ID schlägt fehl", Boolean(secondError), secondError ?? "kein Fehler");
    });

    // C. Offene Datei
    await section("C. Offene Datei", async () => {
      if (!sortProject) {
        sortProject = (await invoke("list_projects")).find((entry) => entry.name === "Sortiernebel") ?? null;
      }
      if (!sortProject) {
        check("C: Projekt Sortiernebel fehlt", false);
        return;
      }
      const pick2 = ["Light_001.fit", "Light_002.fit"];
      const openPath = path.join(sortLibLights, pick2[0]);
      let fd = fs.openSync(openPath, "r+");
      try {
        const openPlan = await invoke("plan_sort", {
          projectId: sortProject.id,
          lights: pick2.map((fileName) => ({ fileName, sizeBytes: sortSizes.get(fileName) })),
          out: true,
        });
        check("C: Plan mit offener Datei ohne Probleme", openPlan.parts.length === 2 && allProblems(openPlan).length === 0, JSON.stringify(allProblems(openPlan)));
        const openRes = await runPlan(openPlan);
        check(
          "C: Aufträge laufen sauber durch",
          openRes.jobs.every((job) => job?.state === "done"),
          JSON.stringify(openRes.jobs.map((job) => [job?.id, job?.state, job?.message])),
        );
        // Jede Datei liegt in Bibliothek und Archiv genau einmal vollständig in genau einem der beiden Ordner.
        const everyExactlyOnce = [
          [sortLibLights, sortLibOut],
          [sortArchLights, sortArchOut],
        ].every(([dirLights, dirOut]) =>
          [...sortOriginals].every(([name, hash]) => {
            const pLights = path.join(dirLights, name);
            const pOut = path.join(dirOut, name);
            const inLights = fs.existsSync(pLights);
            const inOut = fs.existsSync(pOut);
            if (inLights === inOut) return false;
            const file = inLights ? pLights : pOut;
            return fs.statSync(file).size === sortSizes.get(name) && sha(file) === hash;
          }),
        );
        check("C: Keine Datei verschwunden oder doppelt, alle vollständig", everyExactlyOnce);
      } finally {
        if (fd !== null) {
          fs.closeSync(fd);
          fd = null;
        }
      }
      // Alles zurücklegen (`out: false`): holt genau die verschobenen Dateien aus beiden aussortiert-Ordnern zurück.
      const backPlan = await invoke("plan_sort", {
        projectId: sortProject.id,
        lights: pick2.map((fileName) => ({ fileName, sizeBytes: sortSizes.get(fileName) })),
        out: false,
      });
      check("C: Zurücklegen-Plan ohne Probleme", allProblems(backPlan).length === 0, JSON.stringify(allProblems(backPlan)));
      const backRes = await runPlan(backPlan);
      check(
        "C: Alles zurückgelegt, beide Ordner aussortiert weg",
        backRes.jobs.every((job) => job?.state === "done") &&
          fitFiles(sortLibLights).length === 10 &&
          fitFiles(sortArchLights).length === 10 &&
          !fs.existsSync(sortLibOut) &&
          !fs.existsSync(sortArchOut),
        `lib=${fitFiles(sortLibLights).length}, arch=${fitFiles(sortArchLights).length}`,
      );
    });

    // D. Archivieren mit Aussortiertem
    await section("D. Archivieren mit Aussortiertem", async () => {
      const available = await offers();
      const mitOffer = lightSetOf(available.archive, "Mitnebel");
      const wegOffer = lightSetOf(available.archive, "Wegnebel");
      check(
        "D: Beide Angebote mit je 2 Aussortierten gefunden",
        mitOffer?.files === 5 && mitOffer?.rejected?.files === 2 && wegOffer?.files === 5 && wegOffer?.rejected?.files === 2,
        JSON.stringify({ mit: mitOffer, weg: wegOffer }),
      );
      if (!mitOffer || !wegOffer) return;

      const mixedPlan = await invoke("plan_archive", {
        items: [archiveItem(mitOffer.lightSetId, "take"), archiveItem(wegOffer.lightSetId, "recycle")],
      });
      check(
        "D: Plan hat vier Teile (je Projekt lights und Aussortierte) ohne Probleme",
        mixedPlan.parts.length === 4 &&
          allProblems(mixedPlan).length === 0 &&
          mixedPlan.parts.map((part) => part.kind).join() === "move,move,move,recycle",
        `parts=${mixedPlan.parts.map((part) => part.kind).join()}, problems=${JSON.stringify(allProblems(mixedPlan))}`,
      );
      const mixedRes = await runPlan(mixedPlan);
      check(
        "D: Alle vier Aufträge fertig",
        mixedRes.ids.length === 4 && mixedRes.jobs.every((job) => job?.state === "done"),
        JSON.stringify(mixedRes.jobs.map((job) => [job?.id, job?.state, job?.message])),
      );

      const mitArchLights = path.join(archive, "Mitnebel", "lights");
      const mitArchOut = path.join(archive, "Mitnebel", "aussortiert");
      const wegArchLights = path.join(archive, "Wegnebel", "lights");
      const wegArchOut = path.join(archive, "Wegnebel", "aussortiert");

      check(
        "D: Mitnebel im Archiv mit lights (5) und aussortiert (2), inhaltlich gleich",
        fitFiles(mitArchLights).length === 5 &&
          fitFiles(mitArchOut).length === 2 &&
          [...mitLightsBefore].every(([name, hash]) => sha(path.join(mitArchLights, name)) === hash) &&
          [...mitOutBefore].every(([name, hash]) => sha(path.join(mitArchOut, name)) === hash),
        `lights=${fitFiles(mitArchLights).length}, aussortiert=${fitFiles(mitArchOut).length}`,
      );
      const wegRecycled = await invoke("job_files", { id: mixedRes.ids[3] });
      check(
        "D: Wegnebel im Archiv nur mit lights (5), 2 Aussortierte im Papierkorb",
        fitFiles(wegArchLights).length === 5 &&
          !fs.existsSync(wegArchOut) &&
          [...wegLightsBefore].every(([name, hash]) => sha(path.join(wegArchLights, name)) === hash) &&
          wegRecycled.length === 2 &&
          wegRecycled.every((file) => file.state === "recycled"),
        `lights=${fitFiles(wegArchLights).length}, out=${fs.existsSync(wegArchOut)}, recycled=${JSON.stringify(wegRecycled)}`,
      );
      check(
        "D: In der Bibliothek sind lights und aussortiert beider Projekte weg",
        !fs.existsSync(mitLights) && !fs.existsSync(mitOut) && !fs.existsSync(wegLights) && !fs.existsSync(wegOut),
      );

      const mitDetail = await invoke("get_project", { id: mitOffer.projectId });
      const wegDetail = await invoke("get_project", { id: wegOffer.projectId });
      const mitArchFolder = path.join(archive, "Mitnebel").toLowerCase();
      const wegArchFolder = path.join(archive, "Wegnebel").toLowerCase();
      check(
        "D: get_project für Mitnebel zählt 5 Aufnahmen, Archivordner verknüpft",
        mitDetail.card.exposure.count === 5 &&
          mitDetail.card.rejected.count === 2 &&
          mitDetail.locations.some((loc) => loc.role === "archive" && loc.available && loc.path.toLowerCase() === mitArchFolder),
        JSON.stringify({ count: mitDetail.card.exposure.count, rejected: mitDetail.card.rejected.count, locs: mitDetail.locations.map((l) => [l.role, l.available, l.path]) }),
      );
      check(
        "D: get_project für Wegnebel zählt 5 Aufnahmen, Archivordner verknüpft",
        wegDetail.card.exposure.count === 5 &&
          wegDetail.card.rejected.count === 0 &&
          wegDetail.locations.some((loc) => loc.role === "archive" && loc.available && loc.path.toLowerCase() === wegArchFolder),
        JSON.stringify({ count: wegDetail.card.exposure.count, rejected: wegDetail.card.rejected.count, locs: wegDetail.locations.map((l) => [l.role, l.available, l.path]) }),
      );
    });

    // E. Reihe abbrechen
    await section("E. Reihe abbrechen", async () => {
      const available = await offers();
      const r1Offer = lightSetOf(available.archive, "Reihe1");
      const r2Offer = lightSetOf(available.archive, "Reihe2");
      check("E: Reihe1 und Reihe2 gefunden", Boolean(r1Offer && r2Offer));
      if (!r1Offer || !r2Offer) return;

      const r1Before = new Map(fitFiles(reihe1).map((name) => [name, sha(path.join(reihe1, name))]));
      const r2Before = new Map(fitFiles(reihe2).map((name) => [name, sha(path.join(reihe2, name))]));

      await openStorageTab("Übersicht");
      await wait("document.querySelector('.uebersicht')", 20_000);
      await closeNotice();

      const queuePlan = await invoke("plan_archive", {
        items: [archiveItem(r1Offer.lightSetId), archiveItem(r2Offer.lightSetId)],
      });
      check("E: Plan mit zwei Teilen ohne Probleme", queuePlan.parts.length === 2 && allProblems(queuePlan).length === 0, JSON.stringify(allProblems(queuePlan)));

      let shotTaken = false;
      const queueRes = await runPlan(queuePlan, async () => {
        // `p.zahl` wählt den Dateizähler und nicht den Reihenzähler „1 von 2“ in `.zeile .zahl`.
        await wait(
          "document.querySelector('.auftrag.laeuft .etikett')?.textContent.startsWith('Kopiert') && Number(document.querySelector('.auftrag.laeuft p.zahl')?.textContent.trim().split(' ')[0]) >= 2",
          60_000,
        );
        await shot("archiv-7-reihe-laeuft.jpg");
        shotTaken = true;
        await invoke("cancel_job");
      });

      check("E: Laufende Reihe in Übersicht sichtbar", shotTaken && !queueRes.duringError, String(queueRes.duringError ?? ""));
      check(
        "E: Erster Auftrag abgebrochen",
        queueRes.ids.length === 2 && queueRes.jobs[0]?.state === "cancelled",
        `${queueRes.jobs[0]?.state}: ${queueRes.jobs[0]?.message}`,
      );
      check(
        "E: Zweiter Auftrag mit Abbruchmeldung nicht gestartet",
        queueRes.jobs[1]?.state === "cancelled" && queueRes.jobs[1]?.message === "Nicht gestartet, weil du abgebrochen hast.",
        `${queueRes.jobs[1]?.state}: ${queueRes.jobs[1]?.message}`,
      );
      check(
        "E: Beide Quellen vollständig und unverändert",
        fitFiles(reihe1).length === 24 &&
          fitFiles(reihe2).length === 24 &&
          [...r1Before].every(([name, hash]) => sha(path.join(reihe1, name)) === hash) &&
          [...r2Before].every(([name, hash]) => sha(path.join(reihe2, name)) === hash),
      );
      const r1Target = path.join(archive, "Reihe1");
      const r2Target = path.join(archive, "Reihe2");
      check(
        "E: Kein Ordner der beiden im Archiv",
        !fs.existsSync(r1Target) && !fs.existsSync(r2Target),
        `Reihe1=${fs.existsSync(r1Target)}, Reihe2=${fs.existsSync(r2Target)}`,
      );
    });

    // F. Import vom Seestar (nur wenn STARGAZING_SEESTAR gesetzt)
    if (!seestarDir) {
      console.log("Import entfällt (STARGAZING_SEESTAR nicht gesetzt)");
    } else {
      const myWorks = path.join(seestarDir, "MyWorks");
      try {
        await section("F. Import vom Seestar", async () => {
          fs.rmSync(myWorks, { recursive: true, force: true });
          const dummyJpg = Buffer.from(
            await ev(`(() => {
              const c = document.createElement("canvas");
              c.width = 16;
              c.height = 12;
              const g = c.getContext("2d");
              g.fillStyle = "#223355";
              g.fillRect(0, 0, 16, 12);
              g.fillStyle = "#e8d6a8";
              g.fillRect(6, 4, 4, 4);
              return c.toDataURL("image/jpeg", 0.85).split(",")[1];
            })()`),
            "base64",
          );

          const ngcSub = path.join(myWorks, "NGC 7000_sub");
          const ngcStack = path.join(myWorks, "NGC 7000");
          const icSub = path.join(myWorks, "IC 63_sub");
          const ngcNames = [];
          const icNames = [];

          for (let i = 1; i <= 6; i++) {
            const ss = String(i).padStart(2, "0");
            const stem = `Light_NGC 7000_10.0s_LP_20261210-2200${ss}`;
            const fit = `${stem}.fit`;
            ngcNames.push(fit);
            writeLight(path.join(ngcSub, fit), 600 + i, 200_000, {
              object: "NGC 7000",
              filter: "LP",
              exposure: 10.0,
              dateObs: `2026-12-10T21:00:${ss}`,
            });
            fs.writeFileSync(path.join(ngcSub, `${stem}.jpg`), dummyJpg);
            fs.writeFileSync(path.join(ngcSub, `${stem}_thn.jpg`), dummyJpg);
          }
          fs.mkdirSync(ngcStack, { recursive: true });
          fs.writeFileSync(path.join(ngcStack, "Stacked_6_NGC 7000_10.0s_LP_20261210-220100.jpg"), dummyJpg);

          for (let i = 1; i <= 3; i++) {
            const ss = String(i).padStart(2, "0");
            const stem = `Light_IC 63_20.0s_IRCUT_20261211-2300${ss}`;
            const fit = `${stem}.fit`;
            icNames.push(fit);
            writeLight(path.join(icSub, fit), 700 + i, 200_000, {
              object: "IC 63",
              filter: "IRCUT",
              exposure: 20.0,
              dateObs: `2026-12-11T22:00:${ss}`,
            });
          }

          const deviceBefore = snapshotTree(myWorks);

          const devices = await invoke("seestar_devices");
          check("F: seestar_devices liefert genau ein Gerät", devices.length === 1, JSON.stringify(devices));
          if (devices.length !== 1) return;

          const view1 = await invoke("seestar_read");
          const g7000 = view1.groups.find((group) => group.sourceDir.toLowerCase().includes("ngc 7000_sub"));
          const gIC63 = view1.groups.find((group) => group.sourceDir.toLowerCase().includes("ic 63_sub"));
          check(
            "F: seestar_read liefert zwei Gruppen mit 6 und 3 neuen",
            view1.groups.length === 2 && g7000?.newCount === 6 && gIC63?.newCount === 3 && view1.issues.length === 0,
            JSON.stringify({ groups: view1.groups.map((g) => [g.key, g.newCount, g.target]), issues: view1.issues }),
          );
          if (!g7000 || !gIC63) return;

          // Import-Ansicht in der Oberfläche zeigen und anschließend schließen, damit kein Timer dazwischenfunkt.
          await click("header nav button", "Bibliothek");
          await wait("[...document.querySelectorAll('button')].some((b) => b.innerText.includes('Vom Teleskop holen'))", 20_000);
          await click("button", "Vom Teleskop holen");
          await wait(
            "document.querySelectorAll('.gruppe').length === 2 && ![...document.querySelectorAll('.inhalt .stand')].some((e) => e.innerText.includes('Vergleicht'))",
            60_000,
          );
          await closeNotice();
          await sleep(300);
          await shot("archiv-8-import.jpg");
          await click("button.zurueck", "Bibliothek");
          await wait("!document.querySelector('.gruppe')", 15_000);

          // Frisch einlesen, damit der letzte Stand in Rust genau zu den gewählten Schlüsseln passt.
          const readyView = await invoke("seestar_read");
          const ready7000 = readyView.groups.find((group) => group.sourceDir.toLowerCase().includes("ngc 7000_sub"));
          const readyIC63 = readyView.groups.find((group) => group.sourceDir.toLowerCase().includes("ic 63_sub"));
          if (!ready7000 || !readyIC63) {
            check("F: Gruppen nach Ansicht-Schließen weiter vorhanden", false, JSON.stringify(readyView.groups));
            return;
          }
          const dir7000 = ready7000.target.lightsDir;
          const dirIC63 = readyIC63.target.lightsDir;
          const icFolder = readyIC63.target.folder;
          if (!within(dir7000, daten) || !within(dirIC63, daten)) {
            throw new Error(`Ziel außerhalb der künstlichen Bibliothek: ${dir7000}, ${dirIC63}`);
          }

          const importPlan = await invoke("plan_import", {
            choices: [ready7000, readyIC63].map((group) => ({
              key: group.key,
              target: importTargetChoice(group),
              gone: false,
              restore: false,
            })),
          });
          check(
            "F: Import-Plan für beide Gruppen (9 Dateien) ohne Probleme",
            importPlan.parts.length === 2 && importPlan.files === 9 && allProblems(importPlan).length === 0,
            JSON.stringify(allProblems(importPlan)),
          );
          const impRes = await runPlan(importPlan);
          check(
            "F: Beide Import-Aufträge fertig",
            impRes.ids.length === 2 && impRes.jobs.every((job) => job?.state === "done"),
            JSON.stringify(impRes.jobs.map((job) => [job?.id, job?.state, job?.message])),
          );

          const importedOk = [
            [ngcSub, dir7000, ngcNames],
            [icSub, dirIC63, icNames],
          ].every(([srcDir, dstDir, names]) =>
            names.every((name) => {
              const src = path.join(srcDir, name);
              const dst = path.join(dstDir, name);
              return (
                fs.existsSync(dst) &&
                sha(dst) === sha(src) &&
                Math.abs(fs.statSync(dst).mtimeMs - fs.statSync(src).mtimeMs) < 2
              );
            }),
          );
          check("F: Alle 9 Aufnahmen mit gleichem Inhalt und gleicher Zeit in der Bibliothek", importedOk);
          check(
            "F: Keine .part-Dateien in der Bibliothek",
            ![...listFiles(dir7000), ...listFiles(dirIC63)].some((name) => name.includes(".part-")),
          );
          const deviceDiff = diffSnapshots(deviceBefore, snapshotTree(myWorks));
          check("F: Auf dem Gerät nichts geändert, hinzugekommen oder verschwunden", deviceDiff === "", deviceDiff);

          const viewAfter = await invoke("seestar_read");
          const knownTotal = viewAfter.groups.reduce((sum, group) => sum + group.knownCount, 0);
          check(
            "F: Nach dem Einlesen 0 neue, alle 9 bekannt",
            viewAfter.groups.every((group) => group.newCount === 0) && knownTotal === 9,
            JSON.stringify(viewAfter.groups.map((g) => [g.key, g.newCount, g.knownCount, g.goneCount])),
          );

          const projectsAfter = await invoke("list_projects");
          const icProject = projectsAfter.find((entry) => entry.name.toLowerCase() === icFolder.toLowerCase());
          check("F: Neues Projekt (IC 63) steht in list_projects", Boolean(icProject && icProject.exposure.count === 3), JSON.stringify(icProject));

          const ngcProjectId =
            ready7000.target.kind === "project"
              ? ready7000.target.projectId
              : projectsAfter.find((entry) => entry.name.toLowerCase() === ready7000.target.folder.toLowerCase())?.id;
          const icQuality = icProject ? await invoke("project_quality", { projectId: icProject.id }) : [];
          const ngcQuality = ngcProjectId
            ? (await invoke("project_quality", { projectId: ngcProjectId })).filter((entry) => ngcNames.includes(entry.fileName))
            : [];
          const allMeasured = [...icQuality, ...ngcQuality];
          check(
            "F: App hat alle 9 neuen Aufnahmen von selbst gemessen (quality oder error)",
            allMeasured.length === 9 && allMeasured.every((entry) => entry.quality !== null || entry.error !== null),
            JSON.stringify(allMeasured.map((entry) => [entry.fileName, Boolean(entry.quality), Boolean(entry.error)])),
          );

          // Gelöschte Datei erkennen (`goneCount: 1`) und mit `gone: true` wieder holen
          const deletedName = icNames[0];
          fs.unlinkSync(path.join(dirIC63, deletedName));
          await rescan(false);
          const viewGone = await invoke("seestar_read");
          const gIC63Gone = viewGone.groups.find((group) => group.sourceDir.toLowerCase().includes("ic 63_sub"));
          check(
            "F: Gelöschte Aufnahme als goneCount: 1 und newCount: 0 erkannt",
            gIC63Gone?.goneCount === 1 && gIC63Gone?.newCount === 0,
            JSON.stringify(gIC63Gone),
          );
          if (gIC63Gone) {
            const gonePlan = await invoke("plan_import", {
              choices: [{ key: gIC63Gone.key, target: importTargetChoice(gIC63Gone), gone: true, restore: false }],
            });
            check("F: Plan zum Wiederholen (gone: true) hat 1 Datei", gonePlan.files === 1 && allProblems(gonePlan).length === 0, JSON.stringify(allProblems(gonePlan)));
            const goneRes = await runPlan(gonePlan);
            check(
              "F: Mit gone: true wieder geholt, Inhalt gleich",
              goneRes.job?.state === "done" &&
                fs.existsSync(path.join(dirIC63, deletedName)) &&
                sha(path.join(dirIC63, deletedName)) === sha(path.join(icSub, deletedName)),
              `${goneRes.job?.state}: ${goneRes.job?.message}`,
            );
          }

          // Abbrechen beim Import: 40 × 24 MB, nach 2 fertigen Dateien abbrechen
          const m101Sub = path.join(myWorks, "M 101_sub");
          const m101Names = [];
          for (let i = 1; i <= 40; i++) {
            const ss = String(i).padStart(2, "0");
            const fit = `Light_M 101_10.0s_LP_20261212-2200${ss}.fit`;
            m101Names.push(fit);
            writeBigLight(path.join(m101Sub, fit), {
              object: "M 101",
              filter: "LP",
              exposure: 10.0,
              dateObs: `2026-12-12T21:00:${ss}`,
            });
          }
          const viewBig = await invoke("seestar_read");
          const gM101 = viewBig.groups.find((group) => group.sourceDir.toLowerCase().includes("m 101_sub"));
          check("F: Dritte Gruppe (M 101) mit 40 neuen erkannt", gM101?.newCount === 40, JSON.stringify(gM101));
          if (!gM101) return;

          const m101TargetDir = gM101.target.lightsDir;
          if (!within(m101TargetDir, daten)) throw new Error(`Ziel außerhalb der künstlichen Bibliothek: ${m101TargetDir}`);
          const bigImpPlan = await invoke("plan_import", {
            choices: [{ key: gM101.key, target: importTargetChoice(gM101), gone: false, restore: false }],
          });
          check("F: Großer Import-Plan ohne Probleme", bigImpPlan.files === 40 && allProblems(bigImpPlan).length === 0, JSON.stringify(allProblems(bigImpPlan)));

          let cancelledInCopy = false;
          const bigImpRes = await runPlan(bigImpPlan, async () => {
            cancelledInCopy = await waitCopying(2, 60_000);
            await invoke("cancel_job");
          });
          const m101AtTarget = listFiles(m101TargetDir);
          const m101Copied = fitFiles(m101TargetDir);
          check("F: Import beim Kopieren abgebrochen", cancelledInCopy && bigImpRes.job?.state === "cancelled", `inCopy=${cancelledInCopy}, state=${bigImpRes.job?.state}: ${bigImpRes.job?.message}`);
          check("F: Mindestens zwei vollständige Dateien am Ziel", m101Copied.length >= 2 && m101Copied.length < 40, `kopiert=${m101Copied.length}`);
          check(
            "F: Jede kopierte Datei am Ziel vollständig und gleich",
            m101Copied.every((name) => {
              const src = path.join(m101Sub, name);
              const dst = path.join(m101TargetDir, name);
              return fs.statSync(dst).size === fs.statSync(src).size && sha(dst) === sha(src);
            }),
          );
          check("F: Keine .part-Datei nach Abbruch am Ziel", !m101AtTarget.some((name) => name.includes(".part-")), m101AtTarget.join());

          const viewRest = await invoke("seestar_read");
          const gM101Rest = viewRest.groups.find((group) => group.sourceDir.toLowerCase().includes("m 101_sub"));
          check(
            "F: seestar_read meldet genau den Rest als neu",
            gM101Rest?.newCount === 40 - m101Copied.length && gM101Rest?.knownCount === m101Copied.length,
            JSON.stringify({ expectedNew: 40 - m101Copied.length, newCount: gM101Rest?.newCount, knownCount: gM101Rest?.knownCount }),
          );

          // Gleicher Name, anderer Inhalt: fremde Datei bleibt unverändert, genau diese eine wird skipped
          const collideName = m101Names.find((name) => !m101Copied.includes(name));
          check("F: Noch nicht geholte Aufnahme für Kollisionstest gefunden", Boolean(collideName));
          if (collideName && gM101Rest) {
            const foreignPath = path.join(m101TargetDir, collideName);
            writeLight(foreignPath, 9999, 200_000, { object: "M 101", filter: "LP", exposure: 10.0, dateObs: "2026-12-12T21:59:59" });
            const foreignSha = sha(foreignPath);
            const foreignSize = fs.statSync(foreignPath).size;

            const viewCollide = await invoke("seestar_read");
            const gM101Collide = viewCollide.groups.find((group) => group.sourceDir.toLowerCase().includes("m 101_sub"));
            check(
              "F: Gruppe M 101 zielt weiter auf denselben Projektordner",
              Boolean(gM101Collide && gM101Collide.target.lightsDir.toLowerCase() === m101TargetDir.toLowerCase()),
              JSON.stringify(gM101Collide?.target),
            );
            if (!gM101Collide) return;
            const collidePlan = await invoke("plan_import", {
              choices: [{ key: gM101Collide.key, target: importTargetChoice(gM101Collide), gone: false, restore: false }],
            });
            check(
              "F: Kollisions-Plan ohne Probleme und erkennt 1 vorhandene Datei",
              allProblems(collidePlan).length === 0 && sumExisting(collidePlan) === 1,
              JSON.stringify(collidePlan),
            );
            const collideRes = await runPlan(collidePlan);
            check("F: Import mit Namenskollision endet mit done", collideRes.job?.state === "done", `${collideRes.job?.state}: ${collideRes.job?.message}`);
            const notice = await ev("[...document.querySelectorAll('.hinweise .hinweis')].map((one) => one.innerText).join(' | ')");
            check(
              "F: Die Meldung nennt die ausgelassene Datei und führt zur Liste",
              notice.includes("nicht kopiert") && notice.includes("Ansehen"),
              notice,
            );
            check(
              "F: Fremde Datei am Ziel unverändert",
              fs.existsSync(foreignPath) && fs.statSync(foreignPath).size === foreignSize && sha(foreignPath) === foreignSha,
            );
            const collideFiles = collideRes.ids.length ? await invoke("job_files", { id: collideRes.ids[0] }) : [];
            const skipped = collideFiles.filter((file) => file.state === "skipped");
            check(
              "F: job_files nennt genau die kollidierende Datei als skipped",
              skipped.length === 1 && skipped[0].relPath.toLowerCase() === collideName.toLowerCase(),
              JSON.stringify(skipped),
            );
          }
        });

        // G. Import in ein Projekt, das nur im Archiv liegt, und ältere Aufnahmen dazuholen
        await section("G. Ältere dazuholen", async () => {
          const oldLights = path.join(archive, "Altnebel", "lights");
          const name = (i) => `Light_M 27_10.0s_LP_20261201-2200${String(i).padStart(2, "0")}.fit`;
          const meta = (i) => ({ object: "M 27", filter: "LP", exposure: 10.0, dateObs: `2026-12-01T21:00:${String(i).padStart(2, "0")}` });
          for (let i = 1; i <= 4; i++) writeLight(path.join(oldLights, name(i)), 800 + i, 200_000, meta(i));
          fs.writeFileSync(path.join(oldLights, "notiz.txt"), "gehört nicht zum Angebot");
          await rescan(false);
          const before = (await invoke("list_projects")).find((entry) => entry.name === "Altnebel");
          check("G: Altnebel liegt nur im Archiv", before?.lights === "archived", before?.lights);
          await invoke("set_notes", { projectId: before.id, notes: "bleibt erhalten" });

          const sub = path.join(myWorks, "M 27_sub");
          const fresh = (i) => `Light_M 27_10.0s_LP_20261213-2200${String(i).padStart(2, "0")}.fit`;
          const freshMeta = (i) => ({ ...meta(i), dateObs: `2026-12-13T21:00:${String(i).padStart(2, "0")}` });
          for (let i = 1; i <= 2; i++) writeLight(path.join(sub, fresh(i)), 820 + i, 200_000, freshMeta(i));
          const group = async () =>
            (await invoke("seestar_read")).groups.find((entry) => entry.sourceDir.toLowerCase().includes("m 27_sub"));
          const importWithOlder = async (wanted) => {
            const plan = await invoke("plan_import", {
              choices: [{ key: wanted.key, target: importTargetChoice(wanted), gone: false, restore: true }],
            });
            return { plan, result: await runPlan(plan) };
          };

          const first = await group();
          check("G: Angebot nennt 4 ältere", first?.target.kind === "project" && first.target.archivedCount === 4, JSON.stringify(first?.target));
          const libraryDir = first.target.lightsDir;
          if (!within(libraryDir, daten)) throw new Error(`Ziel außerhalb der künstlichen Bibliothek: ${libraryDir}`);
          const one = await importWithOlder(first);
          check("G: Plan holt genau 2 neue und 4 ältere", one.plan.files === 6 && allProblems(one.plan).length === 0, `${one.plan.files}: ${JSON.stringify(allProblems(one.plan))}`);
          check("G: 6 Aufnahmen in der Bibliothek, fremde Datei nicht", listFiles(libraryDir).length === 6, listFiles(libraryDir).join());
          const same = (await invoke("list_projects")).filter((entry) => entry.name === "Altnebel");
          check("G: Es bleibt dasselbe Projekt", same.length === 1 && same[0].id === before.id, JSON.stringify(same.map((entry) => entry.id)));
          const detail = await invoke("get_project", { id: before.id }).catch((error) => ({ notes: String(error) }));
          check("G: Seine Notiz ist noch da", detail.notes === "bleibt erhalten", detail.notes);

          // Nur ein Teil fehlt: Das Angebot nennt ihn, und der Plan fasst den Rest nicht an.
          for (const i of [1, 2]) fs.unlinkSync(path.join(libraryDir, name(i)));
          writeLight(path.join(sub, fresh(3)), 823, 200_000, freshMeta(3));
          await rescan(false);
          const second = await group();
          check("G: Danach fehlen noch 2 ältere", second?.target.archivedCount === 2, JSON.stringify(second?.target));
          const two = await importWithOlder(second);
          const older = two.plan.parts.find((part) => part.kind === "copy");
          check("G: Plan holt nur diese 2", older?.files === 2 && older.existing === 0, JSON.stringify(older));
          check("G: Wieder alle 7 in der Bibliothek", listFiles(libraryDir).length === 7, listFiles(libraryDir).join());
        });
      } finally {
        fs.rmSync(myWorks, { recursive: true, force: true });
      }
    }

    // 5. Aufräumen: Siril-Zwischendateien, doppelter Stack, doppelte lights in einem zweiten Archiv
    await section("5. Aufräumen", async () => {
      const twinDir = path.join(archive2, "Testnebel", "lights");
      fs.mkdirSync(twinDir, { recursive: true });
      for (const name of [...originals.keys()].slice(0, 5)) fs.copyFileSync(path.join(target, name), path.join(twinDir, name));
      await rescan(false);

      await openStorageTab("Aufräumen");
      await wait("document.querySelector('.schmal h2')?.textContent === 'Aufräumen'", 20_000);
      await wait("!document.querySelector('.schmal section > button.knopf')?.disabled", 30_000);
      // Die Übersicht sucht von selbst, der Knopf heißt daher meist „Neu suchen“; für den frischen Stand erneut anstoßen.
      await ev("document.querySelector('.schmal section > button.knopf')?.click()");
      await sleep(200);
      await wait(
        "!document.querySelector('.schmal section > button.knopf')?.disabled && document.querySelectorAll('.schmal li').length >= 3",
        30_000,
      );
      const found = await invoke("cleanup_offers");
      await closeNotice();
      await shot("archiv-4-aufraeumen.jpg");
      const kinds = found.map((offer) => offer.kind).sort().join();
      check("Drei Arten gefunden", kinds === "duplicateLights,duplicateStack,sirilIntermediates", kinds);
      const siril = found.find((offer) => offer.kind === "sirilIntermediates");
      check("Siril: 9 Bilder, 3 Sequenzen, Protokoll", siril?.files === 13, JSON.stringify(siril));
      const duplicates = found.find((offer) => offer.kind === "duplicateLights");
      check("Doppelte lights im zweiten Archiv", duplicates?.title.includes(archive2) && duplicates.files === 5, JSON.stringify(duplicates));
      for (const offer of found) {
        const plan = await invoke("plan_cleanup", { keys: [offer.key] });
        const problems = allProblems(plan);
        check(`Plan ${offer.kind} ohne Probleme`, problems.length === 0, problems.join(" "));
        const res = await runPlan(plan);
        const files = await invoke("job_files", { id: res.ids[0] });
        check(
          `${offer.kind}: alles im Papierkorb`,
          res.job?.state === "done" && files.every((file) => file.state === "recycled"),
          `${res.job?.state}: ${res.job?.message} ${files.filter((file) => file.state !== "recycled").map((file) => `${file.relPath}: ${file.message}`).join("; ")}`,
        );
      }
      check("process enthält nur noch, was kein Siril-Zwischenstand ist", listFiles(process_).join() === "", listFiles(process_).join());
      check("_og.fit bleibt", fs.existsSync(path.join(library, "Testnebel", "Testnebel_og.fit")));
      check("Zweites Archiv leer, erstes vollständig", listFiles(twinDir).length === 0 && fitFiles(target).length === 12);
    });

    await section("Verlauf-Ansicht", async () => {
      await openStorageTab("Verlauf");
      await wait(
        "document.querySelector('.schmal h2')?.textContent === 'Verlauf' && document.querySelectorAll('.schmal li').length > 0",
        20_000,
      );
      await closeNotice();
      await sleep(200);
      await shot("archiv-5-verlauf.jpg");
    });
  } finally {
    await ev(
      savedStatusLater === null
        ? `localStorage.removeItem(${JSON.stringify(STATUS_LATER_KEY)})`
        : `localStorage.setItem(${JSON.stringify(STATUS_LATER_KEY)}, ${JSON.stringify(savedStatusLater)})`,
    ).catch(() => {});
  }
};
