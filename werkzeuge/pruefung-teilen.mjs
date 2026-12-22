// Prüft Phase 8 im App-Fenster: Exportvorgaben für Bild und Infotafel, Vergleichstafel und Jahresposter. Speichert jede
// Vorgabe wirklich, aber in einen eigenen Ordner (`BILDER/export`), und liest Maße, Druckauflösung und Zusatzangaben aus
// den Dateien. Der Speicherdialog von Windows wird dafür im Fenster durch eine feste Antwort ersetzt.
//
// Nur mit einer KOPIE des Index (index.db* und vorschau\*.jpg in einen eigenen Ordner kopieren):
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-teilen.mjs --daten $d --bilder $b --exe target\pruefung\release\stargazing-pruefung.exe
// PROJEKT=<Ordnername> wählt das Projekt (Vorgabe: Plejaden, es hat mehrere Fassungen), GEGEN=<Teil des Dateinamens>
// die zweite Fassung des Vergleichs. TEIL=export,tafel,vergleich,poster beschränkt den Lauf.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const PRINT = {
  "druck-a4": [2550, 3578],
  "druck-a3": [3578, 5031],
  "druck-30x40": [3613, 4794],
};
const PHONE = {
  handy: [1440, 3120],
  "instagram-4x5": [1080, 1350],
  "instagram-3x4": [1080, 1440],
  "instagram-9x16": [1080, 1920],
};

/** Maße, dpi und verräterische Blöcke, unabhängig von der App gelesen. */
function inspect(file) {
  const bytes = fs.readFileSync(file);
  const result = { width: 0, height: 0, dpi: null, extra: [], kb: Math.round(bytes.length / 1024) };
  /** Ende der Köpfe. Dahinter stehen nur Bilddaten, in denen vier Buchstaben auch zufällig vorkommen. */
  let head = 0;
  if (bytes.readUInt32BE(0) === 0x89504e47) {
    for (let at = 8; at < bytes.length; ) {
      const length = bytes.readUInt32BE(at);
      const type = bytes.toString("latin1", at + 4, at + 8);
      if (type === "IHDR") [result.width, result.height] = [bytes.readUInt32BE(at + 8), bytes.readUInt32BE(at + 12)];
      if (type !== "IDAT") head = Math.max(head, type === "IEND" ? 0 : at + 12 + length);
      if (type === "pHYs") result.dpi = Math.round(bytes.readUInt32BE(at + 8) * 0.0254);
      if (["eXIf", "tEXt", "zTXt", "iTXt", "tIME"].includes(type)) result.extra.push(type);
      at += 12 + length;
    }
  } else {
    for (let at = 2; bytes[at] === 0xff; ) {
      const marker = bytes[at + 1];
      const length = bytes.readUInt16BE(at + 2);
      if (marker === 0xe0 && bytes[at + 11] === 1) result.dpi = bytes.readUInt16BE(at + 12);
      if ([0xe1, 0xed, 0xfe].includes(marker)) result.extra.push(marker.toString(16));
      if (marker >= 0xc0 && marker <= 0xc3) [result.height, result.width] = [bytes.readUInt16BE(at + 5), bytes.readUInt16BE(at + 7)];
      head = at;
      if (marker === 0xda) break;
      at += 2 + length;
    }
  }
  if (/SITELAT|SITELONG|GPSL|Exif/.test(bytes.toString("latin1", 0, head))) result.extra.push("Ort");
  return result;
}

export default async ({ ev, wait, shot, sleep, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie des Index> benutzen");
  const parts = (process.env.TEIL ?? "export,tafel,vergleich,poster").split(",");
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "stargazing-teilen-")), "export");
  fs.mkdirSync(out, { recursive: true });
  console.log(`Dateien: ${out}`);

  let failures = 0;
  const check = (what, ok, detail = "") => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}${detail ? `: ${detail}` : ""}`);
    if (!ok) {
      failures += 1;
      process.exitCode = 1;
    }
  };
  const find = (selector, text) =>
    `[...document.querySelectorAll(${JSON.stringify(selector)})].findLast((e) => e.innerText.trim().startsWith(${JSON.stringify(text)}))`;
  const press = async (text, selector = "button") => {
    await wait(find(selector, text));
    await ev(`${find(selector, text)}.click()`);
  };
  const radio = (value) =>
    ev(`(() => { const r = [...document.querySelectorAll('.dialog input[type=radio]')].findLast((r) => r.value === ${JSON.stringify(value)});
      if (!r) throw new Error('Auswahl fehlt: ' + ${JSON.stringify(value)}); r.click(); })()`);
  const CANVAS = "[...document.querySelectorAll('.dialog canvas')].at(-1)";
  const sized = (width, height) => wait(`${CANVAS}?.width === ${width} && ${CANVAS}?.height === ${height}`, 60_000);
  const settle = () => ev("new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(true))))");

  // Erst wenn die Seite steht: Was vorher im Fenster ersetzt wird, geht beim Laden verloren.
  await wait("document.querySelectorAll('.karte').length > 0", 60_000);
  // Antwort des Speicherdialogs: Ordner und Name kommen von hier, die Endung schlägt die App vor.
  await ev(`(() => {
    const original = window.fetch;
    window.__ziel = null;
    window.__vorschlag = null;
    window.fetch = (input, init) => {
      const url = decodeURIComponent(String(input?.url ?? input));
      if (!url.includes("plugin:dialog|save")) return original(input, init);
      const { options } = JSON.parse(typeof init?.body === "string" ? init.body : new TextDecoder().decode(init?.body));
      window.__vorschlag = options.defaultPath;
      const ending = options.filters[0].extensions[0];
      const answer = window.__ziel === null ? null : window.__ziel + "." + ending;
      return Promise.resolve(new Response(JSON.stringify(answer), { headers: { "Tauri-Response": "ok", "content-type": "application/json" } }));
    };
  })()`);
  const save = async (name, count = 1) => {
    if (!(await ev("'__ziel' in window"))) throw new Error("Der Ersatz für den Speicherdialog fehlt, die Seite wurde neu geladen");
    await ev(`window.__ziel = ${JSON.stringify(path.join(out, name))}`);
    const before = fs.readdirSync(out).length;
    await ev(`${CANVAS.replace("canvas", ".haupt")}.click()`);
    const start = Date.now();
    while (fs.readdirSync(out).length < before + count) {
      if (Date.now() - start > 90_000) throw new Error(`Nicht gespeichert: ${name}, ${await ev("document.querySelector('.hinweise')?.innerText ?? ''")}`);
      await sleep(50);
    }
    // Die Datei ist erst fertig, wenn die App den Pfad meldet.
    await wait(`document.body.innerText.includes(${JSON.stringify(count > 1 ? `${count} Bilder gespeichert` : name)})`, 60_000);
    return fs.readdirSync(out).filter((file) => file.startsWith(`${name}.`) || file.startsWith(`${name}_`)).map((file) => path.join(out, file));
  };
  const verify = (what, file, [width, height], dpi) => {
    const { width: w, height: h, dpi: d, extra, kb } = inspect(file);
    const good = w === width && h === height && d === dpi && !extra.length;
    check(what, good, `${path.extname(file)} ${w} × ${h}, ${d ?? "ohne"} dpi, ${kb} KB${extra.length ? `, Zusatzangaben ${extra}` : ""}`);
  };

  const name = process.env.PROJEKT ?? "Plejaden";
  const openProject = async () => {
    const card = `[...document.querySelectorAll('.karte')].find((c) => c.title === ${JSON.stringify(name)})`;
    await wait(card);
    await ev(`${card}.click()`);
    await wait(find("button", "Exportieren"), 30_000);
  };
  if (parts.some((part) => part !== "poster")) await openProject();

  /** Taste wie vom Nutzer, wahlweise aus einem Feld heraus. */
  const escape = async (from = null) => {
    if (from) await ev(`document.querySelector(${JSON.stringify(from)}).focus()`);
    else await ev("document.activeElement?.blur()");
    for (const type of ["keyDown", "keyUp"]) await cmd("Input.dispatchKeyEvent", { type, key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await settle();
  };

  if (parts.some((part) => part !== "poster")) {
    for (const name of ["Exportieren", "Infotafel", "Vergleichen"]) {
      await press(name);
      await wait("document.querySelector('.dialog')");
      await escape();
      const state = await ev("({ dialog: Boolean(document.querySelector('.dialog')), projekt: Boolean(document.querySelector('.leiste')) })");
      check(`Escape schließt nur „${name}“`, !state.dialog && state.projekt, JSON.stringify(state));
    }
  }

  if (parts.includes("export")) {
    await press("Exportieren");
    await wait(`${CANVAS}?.width > 300 && !document.querySelector('.laedt')`, 60_000);
    const full = await ev(`(async () => { const p = ${CANVAS}; return [p.width, p.height]; })()`);
    check("Export 3200 px", Math.max(...full) === 3200, full.join(" × "));
    for (const [id, size] of Object.entries({ ...PHONE, ...PRINT })) {
      await radio(id);
      await sized(...size);
      await settle();
      if (id === "handy" || id === "instagram-4x5" || id === "instagram-9x16" || id === "druck-30x40") await shot(`teilen-export-${id}.jpg`);
      const [file] = await save(`bild-${id}`);
      verify(`Export ${id}`, file, size, id in PRINT ? 300 : null);
    }
    await radio("true");
    await sized(4794, 3613);
    check("Export 30 × 40 quer", true);
    await radio("false");
    await radio("ganz");
    await sized(3613, 4794);
    await settle();
    await shot("teilen-export-ganz.jpg");
    for (const id of ["verschicken", "astrobin"]) {
      await radio(id);
      await wait(`!document.querySelector('.laedt') && ${CANVAS}.width > 0`, 60_000);
      await wait(id === "verschicken" ? `Math.max(${CANVAS}.width, ${CANVAS}.height) === 2048` : `Math.max(${CANVAS}.width, ${CANVAS}.height) > 3200`, 60_000);
      await settle();
      const size = await ev(`[${CANVAS}.width, ${CANVAS}.height]`);
      const [file] = await save(`bild-${id}`);
      verify(`Export ${id}`, file, size, null);
    }
    await press("Schließen");
  }

  if (parts.includes("tafel")) {
    await press("Infotafel");
    await sized(1920, 1080);
    for (const [id, size] of Object.entries({ ...PHONE, ...PRINT })) {
      await radio(id);
      await sized(...size);
      await settle();
      await shot(`teilen-tafel-${id}.jpg`);
      const [file] = await save(`tafel-${id}`);
      verify(`Infotafel ${id}`, file, size, id in PRINT ? 300 : null);
    }
    await radio("true");
    await sized(4794, 3613);
    await settle();
    await shot("teilen-tafel-quer.jpg");
    await radio("false");
    await ev(`${find(".dialog .art", "Datenblatt")}.click()`);
    await radio("druck-a3");
    await sized(...PRINT["druck-a3"]);
    await settle();
    await shot("teilen-datenblatt-a3.jpg");
    const [file] = await save("datenblatt-a3");
    verify("Datenblatt A3", file, PRINT["druck-a3"], 300);
    await press("Schließen");
  }

  if (parts.includes("vergleich")) {
    await press("Vergleichen");
    const against = process.env.GEGEN ?? "2026_11_16";
    await wait(`[...document.querySelectorAll('.dialog option')].some((o) => o.innerText.includes(${JSON.stringify(against)}))`, 30_000);
    await ev(`(() => { const s = document.querySelector('.dialog select'); s.value = [...s.options].find((o) => o.innerText.includes(${JSON.stringify(against)})).value;
      s.dispatchEvent(new Event('change', { bubbles: true })); })()`);
    await wait(`${find(".dialog button", "Als Tafel")} && !${find(".dialog button", "Als Tafel")}.disabled`, 60_000);
    await press("Als Tafel");
    await sized(1920, 1080);
    await wait("document.querySelectorAll('.dialog fieldset').length === 2", 30_000);
    await settle();
    console.log(`       ${await ev("[...document.querySelectorAll('.dialog fieldset')].map((f) => [...f.querySelectorAll('input')].map((i) => i.value).join(' | ')).join('  gegen  ')")}`);
    await shot("teilen-vergleich-16x9.jpg");
    verify("Vergleich 16:9", (await save("vergleich-16x9"))[0], [1920, 1080], null);
    for (const style of ["neben", "geteilt"]) {
      await radio(style);
      for (const id of ["instagram-4x5", "instagram-9x16", "druck-a4"]) {
        const size = { ...PHONE, ...PRINT }[id];
        await radio(id);
        await sized(...size);
        await settle();
        await shot(`teilen-vergleich-${style}-${id}.jpg`);
        verify(`Vergleich ${style} ${id}`, (await save(`vergleich-${style}-${id}`))[0], size, id in PRINT ? 300 : null);
      }
    }
    await press("Zurück");
    await wait(find(".dialog button", "Als Tafel"));
    check("„Zurück“ führt zum Vergleich", true);
    await press("Schließen");
  }

  if (parts.includes("poster")) {
    if (await ev("Boolean(document.querySelector('.zurueck'))")) await ev("document.querySelector('.zurueck').click()");
    await wait("document.querySelectorAll('.karte').length > 0");
    const started = Date.now();
    await press("Jahresposter");
    await sized(...PRINT["druck-30x40"]);
    const loaded = () => wait("!document.querySelector('.dialog .warten') && document.querySelectorAll('.dialog .liste .eintrag').length > 0", 180_000);
    await loaded();
    await settle();
    const rows = await ev("[...document.querySelectorAll('.dialog .liste .eintrag')].map((l) => l.innerText.replace(/\\s+/g, ' ').trim())");
    check("Poster vorausgewählt", rows.length > 0, `${rows.length} Objekte, alle Bilder nach ${Date.now() - started} ms`);
    console.log(`       ${rows.join(", ")}`);
    await shot("teilen-poster.jpg");
    for (const [id, size] of Object.entries(PRINT)) {
      await radio(id);
      await sized(...size);
      await loaded();
      verify(`Poster ${id}`, (await save(`poster-${id}`))[0], size, 300);
    }
    for (const id of ["instagram-4x5", "instagram-3x4"]) {
      await radio(id);
      await sized(...PHONE[id]);
      await loaded();
      verify(`Poster ${id}`, (await save(`poster-${id}`))[0], PHONE[id], null);
    }
    await radio("serie");
    await loaded();
    const count = await ev("Number(document.querySelector('.dialog .blaettern .zahl').innerText.split('/')[1])");
    const files = await save("serie", count);
    check("Serie vollständig", files.length === count, `${files.length} von ${count}`);
    for (const file of files) verify(`Serie ${path.basename(file)}`, file, PHONE["instagram-3x4"], null);

    // Herausnehmen, Titelbild und Reihenfolge bleiben nach dem Schließen erhalten.
    await radio("druck-30x40");
    await sized(...PRINT["druck-30x40"]);
    const order = () => ev("[...document.querySelectorAll('.dialog .liste .eintrag')].map((l) => (l.querySelector('input').checked ? '' : '-') + l.querySelector('.wer').innerText)");
    const before = await order();
    await ev("document.querySelectorAll('.dialog .liste input')[3].click()");
    const tile = async (index) =>
      ev(`(() => { const c = ${CANVAS}.getBoundingClientRect(); const [x, y] = [[0.1, 0.18], [0.9, 0.9]][${index}]; return [c.left + c.width * x, c.top + c.height * y]; })()`);
    const pointer = (type, [x, y], buttons) =>
      ev(`document.querySelector('.dialog .flaeche').dispatchEvent(new PointerEvent(${JSON.stringify(type)}, { bubbles: true, clientX: ${x}, clientY: ${y}, button: 0, buttons: ${buttons}, pointerId: 1 }))`).catch(() => null);
    // Zeiger künstlich: setPointerCapture kennt die Kennung nicht und wird dafür abgeschaltet.
    await ev("Element.prototype.setPointerCapture = () => undefined");
    const [from, to] = [await tile(0), await tile(1)];
    await pointer("pointerdown", from, 1);
    await pointer("pointermove", [from[0] + 20, from[1] + 20], 1);
    await pointer("pointermove", to, 1);
    await settle();
    await shot("teilen-poster-ziehen.jpg");
    await pointer("pointerup", to, 0);
    await settle();
    const after = await order();
    check("Ziehen ändert die Reihenfolge", after.join() !== before.join(), `vorher ${before.slice(0, 4).join(", ")} … nachher ${after.slice(0, 4).join(", ")}`);
    await wait(find(".dialog button", "Als Titelbild"));
    await press("Als Titelbild");
    await settle();
    await loaded();
    const final = await order();
    await shot("teilen-poster-geaendert.jpg");
    // Sofort schließen und wieder öffnen: Das Speichern darf das Laden nicht überholen lassen.
    await press("Schließen");
    await press("Jahresposter");
    await sized(...PRINT["druck-30x40"]);
    await loaded();
    check("Angaben bleiben erhalten", (await order()).join() === final.join(), final.slice(0, 3).join(", "));
    await ev("document.querySelectorAll('.dialog .liste .wer')[5].click()");
    await wait("document.querySelector('.dialog .auswahl .name')");
    check("Auswahl über die Liste", await ev("document.querySelector('.dialog .auswahl .name').innerText === document.querySelectorAll('.dialog .liste .wer')[5].innerText"));
    await escape(".dialog input.feld");
    check("Escape verlässt erst das Textfeld", await ev("Boolean(document.querySelector('.dialog'))"));
    await escape();
    await wait("!document.querySelector('.dialog')", 5_000);
    check("Escape schließt das Poster", true);
  }
  console.log(failures ? `${failures} Fehler` : "Alles in Ordnung");
};
