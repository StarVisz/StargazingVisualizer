// Prüft in der App, dass Einlesen, Überschreiben und Entfernen nichts verlieren: überschriebene Bilder im Viewer, neu
// bestimmte Koordinaten, kaputte Kacheln ohne Endlosschleife, Notizen beim Nachladen, unlesbare Ordner, Ordner entfernen
// und an anderer Stelle wieder hinzufügen, Archivprojekt trifft Bibliotheksordner. Nur künstliche Dateien in `--daten`.
//
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-index.mjs --daten <leerer Ordner im Temp-Verzeichnis> --bilder <Ordner>
//
// BILD=<JPG eines Sternfelds> und OBJEKT=<Kennung, Vorgabe NGC 7000> prüfen zusätzlich das Neubestimmen überschriebener
// Koordinaten. Das Bild wird nur gelesen und in den Testordner kopiert. Den unlesbaren Ordner stellt Python nach, das ihn
// exklusiv öffnet. Danach den Ordner löschen.

import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

/** FITS mit drei Kanälen, jeder Bildpunkt hat den Wert `level`. `keep` < 1 schneidet die Daten hinten ab. */
function writeLevel(file, level, { width = 2400, height = 1600, object = "NGC 7000", keep = 1 } = {}) {
  const cards = [
    "SIMPLE  =                    T",
    "BITPIX  =                  -32",
    "NAXIS   =                    3",
    `NAXIS1  = ${String(width).padStart(20)}`,
    `NAXIS2  = ${String(height).padStart(20)}`,
    "NAXIS3  =                    3",
    `OBJECT  = '${object.padEnd(8)}'`,
    "END",
  ];
  const header = Buffer.alloc(2880, " ");
  cards.forEach((card, index) => header.write(card, index * 80, "latin1"));
  const value = Buffer.alloc(4);
  value.writeFloatBE(level);
  const data = Buffer.alloc(Math.ceil((width * height * 12) / 2880) * 2880, value);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, Buffer.concat([header, data.subarray(0, Math.floor(data.length * keep))]));
}

function writeLight(file, { object, ra, dec, seed }) {
  const cards = [
    "SIMPLE  =                    T",
    "BITPIX  =                   16",
    "NAXIS   =                    2",
    "NAXIS1  =                   16",
    "NAXIS2  =                   16",
    `OBJECT  = '${object.padEnd(8)}'`,
    "FILTER  = 'LP      '",
    "EXPTIME =                 20.0",
    `DATE-OBS= '2026-10-01T21:00:${String(seed).padStart(2, "0")}'`,
    `RA      = ${String(ra).padStart(20)}`,
    `DEC     = ${String(dec).padStart(20)}`,
    "END",
  ];
  const header = Buffer.alloc(2880, " ");
  cards.forEach((card, index) => header.write(card, index * 80, "latin1"));
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, Buffer.concat([header, Buffer.alloc(2880, seed)]));
}

/** Hält einen Ordner exklusiv offen: Lesen scheitert dann wie bei einem Zugriffsfehler. Liefert die Freigabe. */
async function lockFolder(folder) {
  const code = [
    "import ctypes, sys",
    "from ctypes import wintypes as w",
    "k = ctypes.WinDLL('kernel32')",
    "k.CreateFileW.restype = w.HANDLE",
    "k.CreateFileW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, ctypes.c_void_p, w.DWORD, w.DWORD, w.HANDLE]",
    "h = k.CreateFileW(sys.argv[1], 0x80000000, 0, None, 3, 0x02000000, None)",
    "print('zu', flush=True)",
    "sys.stdin.read()",
  ].join("\n");
  const child = spawn("python", ["-I", "-c", code, folder], { stdio: ["pipe", "pipe", "inherit"] });
  await new Promise((resolve, reject) => {
    child.once("error", reject);
    child.stdout.once("data", resolve);
  });
  return () =>
    new Promise((resolve) => {
      child.once("exit", resolve);
      child.stdin.end();
    });
}

export default async ({ ev, wait, shot, click, sleep, cmd, daten }) => {
  if (!daten || !path.resolve(daten).toLowerCase().startsWith(path.resolve(process.env.TEMP).toLowerCase() + path.sep)) {
    throw new Error("Nur mit --daten <leerer Ordner im Temp-Verzeichnis> benutzen");
  }
  await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, height: 940, deviceScaleFactor: 1, mobile: false });
  const library = path.join(daten, "bibliothek");
  const moved = path.join(daten, "bibliothek-umgezogen");
  const archive = path.join(daten, "archiv");
  const picture = path.join(library, "Viewernebel", "bild.fit");
  fs.mkdirSync(archive, { recursive: true });
  writeLevel(picture, 0.25);
  writeLevel(path.join(library, "Viewernebel", "old", "kaputt.fit"), 0.5, { keep: 0.02 });
  for (let i = 1; i <= 3; i++) {
    writeLight(path.join(archive, "Archivnebel", "lights", `Light_${i}.fit`), { object: "M 42", ra: 83.8, dec: -5.4, seed: i });
  }

  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const check = (what, ok, detail = "") => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}${ok || detail === "" ? "" : ` (${detail})`}`);
    if (!ok) process.exitCode = 1;
  };
  /** Fragt Rust so lange, bis die Bedingung stimmt. */
  const until = async (read, ok, ms = 30_000) => {
    const end = performance.now() + ms;
    let value;
    do {
      value = await read();
      if (ok(value)) return value;
      await sleep(100);
    } while (performance.now() < end);
    return value;
  };
  const idle = () => until(() => invoke("scan_status"), (status) => !status.running && status.lastReport);
  /** Liest neu ein und liefert genau diesen Bericht, nicht den eines früheren Durchgangs. */
  const scan = async (force = false) => {
    const before = await ev("window.__berichte.length");
    const started = await invoke("start_scan", { force });
    if (started === "blocked") throw new Error("Einlesen ist gesperrt");
    return nextReport(before);
  };
  const nextReport = async (after) => {
    await wait(`window.__berichte.length > ${after}`, 60_000);
    await idle();
    return ev("window.__berichte.at(-1)");
  };
  /** Zeichnet die Berichte des Einlesens auf. Nach jedem Neuladen der Seite wieder nötig. */
  const record = () =>
    ev(`(async () => {
      window.__berichte = [];
      const inner = window.__TAURI_INTERNALS__;
      const handler = inner.transformCallback(({ payload }) => window.__berichte.push(payload));
      await inner.invoke("plugin:event|listen", { event: "scan-finished", target: { kind: "Any" }, handler });
    })()`);
  const notices = () => ev("[...document.querySelectorAll('.hinweise .hinweis')].map((one) => one.innerText).join(' | ')");
  const closeNotices = () => ev("document.querySelectorAll('.hinweise .zu').forEach((button) => button.click())");
  const project = async (name) => (await invoke("list_projects")).find((entry) => entry.name === name);
  const detail = async (name) => invoke("get_project", { id: (await project(name)).id });
  const text = (selector) => ev(`(document.querySelector(${JSON.stringify(selector)})?.innerText ?? "").replace(/\\s+/g, " ").trim()`);
  const openProject = async (name) => {
    await click("header nav button", "Bibliothek");
    await wait(`[...document.querySelectorAll(".karte")].some((card) => card.title === ${JSON.stringify(name)})`);
    await ev(`[...document.querySelectorAll(".karte")].find((card) => card.title === ${JSON.stringify(name)}).click()`);
    await wait(`document.querySelector("aside h1")`);
  };
  const section = async (label, run) => {
    try {
      await run();
    } catch (error) {
      check(`${label}: unerwarteter Fehler`, false, error.message ?? String(error));
      await shot(`index-fehler-${label[0]}.jpg`).catch(() => {});
    }
  };

  await wait("document.querySelector('header')", 30_000);
  await idle();
  const bothRoots = (folder) => [
    { path: folder, role: "library" },
    { path: archive, role: "archive" },
  ];
  await record();
  await invoke("set_roots", { roots: bothRoots(library) });
  await scan();
  await ev("location.reload()");
  await sleep(500);
  await wait(`document.querySelectorAll(".karte").length === 2`, 30_000);
  await record();
  await idle();

  await section("A. Überschriebenes Bild im Viewer", async () => {
    await openProject("Viewernebel");
    await wait("document.querySelector('.viewer')?.dataset.uebersichtMs", 30_000);
    const box = await ev(
      "(() => { const r = document.querySelector('.viewer canvas').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()",
    );
    const sample = async () => {
      await cmd("Input.dispatchMouseEvent", { type: "mouseMoved", x: box[0] + Math.random() * 20, y: box[1] });
      await sleep(60);
      return text(".viewer .unten");
    };
    const shows = (value) => until(sample, (found) => found.includes(`R ${value}`), 15_000);
    check("Viewer zeigt die erste Fassung", (await shows("0,25")).includes("R 0,25"), await sample());
    await ev(`window.dispatchEvent(new KeyboardEvent("keydown", { key: "1", bubbles: true }))`);
    await sleep(400);
    const zoom = () => ev("[...document.querySelectorAll('.viewer .werkzeuge button.zahl')].at(0)?.innerText");
    const zoomBefore = await zoom();
    check("Vergrößerung steht auf 100 %", zoomBefore === "100 %", zoomBefore);

    const before = (await detail("Viewernebel")).images.find((image) => image.relPath === "bild.fit");
    writeLevel(picture, 0.75);
    // Ohne Einlesen: Schon die nächste Kachel merkt, dass die Datei eine andere ist.
    const stale = await ev(`fetch("http://pixel.localhost/${before.id}/${Math.trunc(before.modifiedMs)}/0/0/0").then((r) => r.status)`);
    check("Kachel der alten Fassung kommt nicht mehr (409)", stale === 409, stale);
    await ev(`(() => {
      window.__meldungen = [];
      new MutationObserver(() => window.__meldungen.push(document.querySelector(".viewer .meldung")?.innerText ?? ""))
        .observe(document.querySelector(".viewer"), { childList: true, subtree: true, characterData: true });
    })()`);
    // Bis an den rechten Rand schieben, dort fehlt noch die letzte Spalte der 1024er-Kacheln.
    for (let i = 0; i < 3; i++) {
      await cmd("Input.dispatchMouseEvent", { type: "mousePressed", x: box[0], y: box[1], button: "left", clickCount: 1 });
      await cmd("Input.dispatchMouseEvent", { type: "mouseMoved", x: box[0] - 250, y: box[1], button: "left", buttons: 1 });
      await cmd("Input.dispatchMouseEvent", { type: "mouseReleased", x: box[0] - 250, y: box[1], button: "left" });
      await sleep(150);
    }
    const shown = await shows("0,75");
    const told = await ev("[...new Set(window.__meldungen)].join(' | ')");
    check("Der Betrachter sagt, dass die Datei neu ist", told.includes("liest sie neu ein"), told);
    check("App liest von selbst neu ein und zeigt die neue Fassung", shown.includes("R 0,75"), shown);
    check("Keine Meldung bleibt stehen", (await text(".viewer .meldung")) === "", await text(".viewer .meldung"));
    check("Vergrößerung bleibt bei gleichen Maßen", (await zoom()) === zoomBefore, `${zoomBefore} → ${await zoom()}`);
    const after = (await detail("Viewernebel")).images.find((image) => image.relPath === "bild.fit");
    check("Gleiches Bild, neue Änderungszeit", after.id === before.id && after.modifiedMs !== before.modifiedMs);
    await shot("index-1-viewer.jpg");
  });

  await section("B. Kaputte Kacheln", async () => {
    await ev(`(() => {
      const real = window.fetch;
      window.__kacheln = {};
      window.fetch = (url, ...rest) => {
        if (String(url).includes("pixel.localhost")) window.__kacheln[url] = (window.__kacheln[url] ?? 0) + 1;
        return real(url, ...rest);
      };
    })()`);
    const more = await ev(`Boolean([...document.querySelectorAll(".streifen .mehr")].at(0))`);
    if (more) await ev(`document.querySelector(".streifen .mehr").click()`);
    await wait(`[...document.querySelectorAll(".streifen button")].some((b) => b.title.includes("kaputt.fit"))`);
    await ev(`[...document.querySelectorAll(".streifen button")].find((b) => b.title.includes("kaputt.fit")).click()`);
    await wait("document.querySelector('.viewer .meldung')", 20_000);
    await wait("document.querySelector('.viewer')?.dataset.laedt === 'false'", 20_000);
    const first = await ev("Object.values(window.__kacheln)");
    await sleep(2500);
    const second = await ev("Object.values(window.__kacheln)");
    check("Kacheln wurden überhaupt angefragt", first.length > 0, first.length);
    check("Höchstens drei Versuche je Kachel", Math.max(...second) <= 3, Math.max(...second));
    const total = (counts) => counts.reduce((sum, count) => sum + count, 0);
    check("Danach keine weiteren Anfragen", total(first) === total(second), `${total(first)} → ${total(second)}`);
    await shot("index-2-kaputt.jpg");
  });

  await section("C. Notizen", async () => {
    await ev(`document.querySelector("aside textarea").scrollIntoView({ block: "center" }); document.querySelector("aside textarea").focus()`);
    // Die Seite lädt innerhalb der 800 ms bis zum Speichern neu, solange im Index noch nichts steht.
    const reloaded = await ev(`(async () => {
      const inner = window.__TAURI_INTERNALS__;
      const area = document.querySelector("aside textarea");
      const count = window.__berichte.length;
      area.value = "Erste Zeile";
      area.dispatchEvent(new Event("input", { bubbles: true }));
      const start = performance.now();
      await inner.invoke("start_scan", { force: false });
      while (window.__berichte.length === count && performance.now() - start < 700) await new Promise((done) => setTimeout(done, 10));
      await new Promise((done) => setTimeout(done, 150));
      const stored = (await inner.invoke("get_project", { id: ${(await project("Viewernebel")).id} })).notes;
      return { value: area.value, stored, scans: window.__berichte.length - count, state: document.querySelector(".notizstand").innerText };
    })()`);
    const value = () => ev(`document.querySelector("aside textarea").value`);
    check("Nachgeladen, bevor gespeichert war", reloaded.scans === 1 && reloaded.stored === "", JSON.stringify(reloaded));
    check("Nachladen überschreibt den Entwurf nicht", reloaded.value === "Erste Zeile" && (await value()) === "Erste Zeile", reloaded.value);
    check("Solange nichts gespeichert ist, steht es da", reloaded.state.includes("wird gespeichert"), reloaded.state);
    const saved = await until(async () => (await detail("Viewernebel")).notes, (notes) => notes === "Erste Zeile", 5000);
    check("Speichert von selbst", saved === "Erste Zeile", saved);
    await shot("index-3-notiz.jpg");
    // In einem Zug, damit nicht der Zeitgeber speichert, sondern das Verlassen.
    await ev(`(() => {
      const area = document.querySelector("aside textarea");
      area.value += ", zweite";
      area.dispatchEvent(new Event("input", { bubbles: true }));
      document.querySelector(".zurueck").click();
    })()`);
    const left = await until(async () => (await detail("Viewernebel")).notes, (notes) => notes.includes("zweite"), 5000);
    check("Speichert beim Verlassen der Seite", left === "Erste Zeile, zweite", left);
  });

  await section("D. Unlesbarer Ordner", async () => {
    const before = await detail("Viewernebel");
    // Dazu eine neue Aufnahme in einem abgeschlossenen Projekt: Deren Meldungen dürfen die Warnung nicht verdrängen.
    const orion = await project("Archivnebel");
    await invoke("set_status", { changes: [{ projectId: orion.id, status: "done" }] });
    writeLight(path.join(archive, "Archivnebel", "lights", "Light_4.fit"), { object: "M 42", ra: 83.8, dec: -5.4, seed: 4 });
    const release = await lockFolder(path.join(library, "Viewernebel", "old"));
    let report;
    try {
      report = await scan();
      const expected = ["nicht vollständig lesen", "wieder offen: Orionnebel", "messen"];
      const shown = await until(notices, (all) => expected.every((part) => all.includes(part)), 10_000);
      check("Drei Hinweise stehen untereinander, keiner verdrängt die Warnung", expected.every((part) => shown.includes(part)), shown);
      const inside = await ev(`[...document.querySelectorAll(".hinweise button")].every((b) => {
        const r = b.getBoundingClientRect();
        return r.right <= innerWidth && r.left >= 0 && r.bottom <= innerHeight;
      })`);
      check("Ihre Knöpfe liegen im Fenster", inside);
      await shot("index-4-unlesbar.jpg");
    } finally {
      await release();
    }
    const after = await detail("Viewernebel");
    check("Der Bericht nennt den Ordner", report.unread.length === 1 && report.unread[0].endsWith("old"), report.unread.join());
    check("Bilder darin bleiben", after.images.length === before.images.length, `${before.images.length} → ${after.images.length}`);
    await closeNotices();
    check("Danach liest die App ihn wieder", (await scan()).unread.length === 0);
  });

  await section("E. Alles neu lesen während des Einlesens", async () => {
    // Viele kleine Dateien, damit der erste Durchgang noch läuft, wenn der zweite Wunsch kommt.
    for (let i = 1; i <= 1500; i++) {
      writeLight(path.join(library, "Viewernebel", "lights", `Light_V${i}.fit`), { object: "NGC 7000", ra: 314.7, dec: 44.3, seed: i % 60 });
    }
    const count = await ev("window.__berichte.length");
    const answers = await ev(`(async () => {
      const inner = window.__TAURI_INTERNALS__;
      const first = await inner.invoke("start_scan", { force: false });
      return [first, await inner.invoke("start_scan", { force: true })];
    })()`);
    check("Der zweite Wunsch kommt während des ersten Durchgangs", answers.join() === "started,running", answers.join());
    const report = await nextReport(count + 1);
    check("Das erzwungene Einlesen wird nachgeholt", report.headersRead >= 1500, report.headersRead);
    check("Es bleibt bei diesen zwei Durchgängen", (await ev("window.__berichte.length")) === count + 2);
    await invoke("quality_cancel");
  });

  if (process.env.BILD) {
    await section("F. Überschriebene Koordinaten", async () => {
      const object = process.env.OBJEKT ?? "NGC 7000";
      const target = path.join(library, "Loesnebel", "sternfeld.jpg");
      for (let i = 1; i <= 2; i++) {
        writeLight(path.join(library, "Loesnebel", "lights", `Light_L${i}.fit`), { object, ra: 314.7, dec: 44.3, seed: i });
      }
      fs.copyFileSync(process.env.BILD, target);
      await scan();
      const image = async () => (await detail("Loesnebel")).images.find((entry) => entry.relPath === "sternfeld.jpg");
      const first = await image();
      await invoke("solve_image", { imageId: first.id, projectId: (await project("Loesnebel")).id });
      const solved = await image();
      check("Bild gelöst", solved.wcsSource === "solved");
      // Rechtes unteres Viertel ausschneiden und unter demselben Namen speichern.
      const jpg = await ev(`(async () => {
        const blob = await fetch("http://pixel.localhost/${first.id}/${Math.trunc(first.modifiedMs)}/original").then((r) => r.blob());
        const bitmap = await createImageBitmap(blob);
        const [w, h] = [Math.round(bitmap.width * 0.6), Math.round(bitmap.height * 0.6)];
        const canvas = new OffscreenCanvas(w, h);
        canvas.getContext("2d").drawImage(bitmap, bitmap.width - w, bitmap.height - h, w, h, 0, 0, w, h);
        const bytes = new Uint8Array(await (await canvas.convertToBlob({ type: "image/jpeg", quality: 0.95 })).arrayBuffer());
        let out = "";
        for (let i = 0; i < bytes.length; i += 32768) out += String.fromCharCode(...bytes.subarray(i, i + 32768));
        return btoa(out);
      })()`);
      fs.writeFileSync(target, Buffer.from(jpg, "base64"));
      await openProject("Loesnebel");
      await scan();
      const again = await until(image, (entry) => entry.wcsSource === "solved" && entry.width !== solved.width, 60_000);
      const distance = Math.hypot((again.wcs?.crval[0] ?? 0) - solved.wcs.crval[0], (again.wcs?.crval[1] ?? 0) - solved.wcs.crval[1]);
      check("Neue Fassung selbst gelöst", again.wcsSource === "solved" && again.width < solved.width, again.wcsSource);
      check("Koordinaten gehören zur neuen Fassung", again.wcs?.width === again.width && distance > 0 && distance < 10, distance);
      check("Maßstab gleich geblieben", Math.abs(again.scaleArcsec / solved.scaleArcsec - 1) < 0.01, `${solved.scaleArcsec} → ${again.scaleArcsec}`);
      await until(notices, (shown) => shown.includes("neu bestimmt"), 10_000);
      check("Ein Hinweis sagt es", (await notices()).includes("neu bestimmt"), await notices());
      await wait("document.querySelector('.viewer')?.dataset.uebersichtMs && /Name/.test(document.querySelector('.schalter .stand')?.innerText ?? '')", 30_000);
      await shot("index-5-neu-geloest.jpg");
      await closeNotices();
    });
  }

  await section("G. Archivprojekt bekommt seinen Bibliotheksordner", async () => {
    const old = await project("Archivnebel");
    await invoke("set_notes", { projectId: old.id, notes: "Nur im Archiv" });
    await invoke("set_title", { projectId: old.id, title: "Mein Orion" });
    await invoke("set_status", { changes: [{ projectId: old.id, status: "done" }] });
    writeLevel(path.join(library, "Archivnebel", "final_orion.fit"), 0.4, { width: 64, height: 48, object: "M 42" });
    await openProject("Archivnebel");
    const { merged } = await scan();
    const all = (await invoke("list_projects")).filter((entry) => entry.name === "Archivnebel");
    const now = await detail("Archivnebel");
    check("Ein Projekt mit derselben Kennung", all.length === 1 && all[0].id === old.id, JSON.stringify(all.map((entry) => entry.id)));
    check("Notiz, Name und Status sind noch da", now.notes === "Nur im Archiv" && now.card.title === "Mein Orion" && now.card.status === "done");
    check("Beide Ordner gehören dazu", now.locations.map((location) => location.role).sort().join() === "archive,library");
    check("Der Bericht nennt das Zusammenlegen", merged.length === 1 && merged[0].into === old.id, JSON.stringify(merged));
    await wait(`document.querySelectorAll("aside .ort").length === 2`, 10_000);
    check("Die offene Seite zeigt beide Ordner", (await text("aside h1")) === "Mein Orion", await text("aside h1"));

    // Andersherum: Offen ist die Seite des Bibliotheksprojekts, übrig bleibt das Archivprojekt.
    const cluster = { object: "M 13", ra: 250.4, dec: 36.5 };
    writeLight(path.join(archive, "Kugelarchiv", "lights", "Light_K1.fit"), { ...cluster, seed: 7 });
    writeLevel(path.join(library, "Kugelhaufen", "erstes.fit"), 0.3, { width: 64, height: 48, object: "Test" });
    await scan();
    const [inArchive, inLibrary] = [await project("Kugelarchiv"), await project("Kugelhaufen")];
    check("Noch zwei Projekte", Boolean(inArchive && inLibrary));
    await openProject("Kugelhaufen");
    writeLight(path.join(library, "Kugelhaufen", "lights", "Light_K2.fit"), { ...cluster, seed: 8 });
    const second = (await scan()).merged;
    const followed = second.length === 1 && second[0].from === inLibrary.id && second[0].into === inArchive.id;
    check("Das Archivprojekt übernimmt den Bibliotheksordner", followed, JSON.stringify(second));
    await until(() => ev(`document.querySelectorAll("aside .ort").length`), (folders) => folders === 2, 10_000);
    const folders = await ev(`document.querySelectorAll("aside .ort").length`);
    check("Die offene Seite folgt ihm", folders === 2 && !(await notices()).includes("Nicht gefunden"), `${folders} Ordner, ${await notices()}`);
  });

  await section("H. Ordner entfernen und an anderer Stelle hinzufügen", async () => {
    const id = (await project("Viewernebel")).id;
    const pin = (await detail("Viewernebel")).images.find((image) => image.relPath === "bild.fit").id;
    await invoke("set_main_image", { projectId: id, imageId: pin });
    await invoke("set_status", { changes: [{ projectId: id, status: "done" }] });
    await invoke("set_title", { projectId: id, title: "Mein Viewernebel" });
    const expected = await invoke("removal_impact", { roots: [{ path: archive, role: "archive" }] });
    check("Die App weiß, was verschwände", expected.projects >= 1 && expected.notes >= 1 && expected.pinnedImages === 1, JSON.stringify(expected));
    await click("header nav button", "Einstellungen");
    await wait("document.querySelector('.entfernen')");
    // Die echte Rückfrage ist ein Windows-Fenster. Hier antwortet stattdessen das Skript, unterwegs zu Rust.
    await ev(`(() => {
      const real = window.fetch;
      window.fetch = (url, options) => {
        if (!decodeURIComponent(String(url)).includes("plugin:dialog|message")) return real(url, options);
        window.__gefragt = JSON.parse(options.body);
        const headers = { "Tauri-Response": "ok", "Content-Type": "application/json" };
        return Promise.resolve(new Response(JSON.stringify(window.__antwort), { headers }));
      };
    })()`);
    const count = () => invoke("list_projects").then((list) => list.length);
    const before = await count();
    await ev(`window.__antwort = "Zurück"; document.querySelector(".entfernen").click()`);
    await wait("window.__gefragt", 10_000);
    const asked = await ev("JSON.stringify(window.__gefragt)");
    console.log("Rückfrage:", asked);
    check(
      "Die Rückfrage nennt Verlust und Versprechen",
      ["verschwind", "bleiben auf der Platte", "merkt sich", "wieder da"].every((part) => asked.includes(part)),
      asked,
    );
    await sleep(500);
    check("„Zurück“ entfernt nichts", (await count()) === before);
    await ev(`window.__gefragt = null; window.__antwort = "Aus der App entfernen"; document.querySelector(".entfernen").click()`);
    const left = await until(() => invoke("get_roots"), (roots) => roots.length === 1, 10_000);
    check("Die Bestätigung entfernt genau diesen Ordner", left.length === 1 && left[0].path === archive, JSON.stringify(left));
    await scan();
    check("Viewernebel ist weg, Archivnebel bleibt", !(await project("Viewernebel")) && Boolean(await project("Archivnebel")));
    await shot("index-6-entfernt.jpg");
    fs.renameSync(library, moved);
    await invoke("set_roots", { roots: bothRoots(moved) });
    await scan();
    const back = await detail("Viewernebel");
    check("Notiz ist wieder da", back.notes === "Erste Zeile, zweite", back.notes);
    check("Status und Name sind wieder da", back.card.status === "done" && back.card.title === "Mein Viewernebel", `${back.card.status}, ${back.card.title}`);
    const pinned = back.images.find((image) => image.id === back.card.mainImage?.id);
    check("Festgelegtes Hauptbild ist wieder da", back.card.mainImagePinned && pinned?.relPath === "bild.fit", pinned?.relPath);
    const orion = (await invoke("list_projects")).filter((entry) => entry.name === "Archivnebel");
    check("Archivnebel bleibt ein Projekt mit Namen", orion.length === 1 && orion[0].title === "Mein Orion", JSON.stringify(orion.map((entry) => entry.title)));
  });
};
