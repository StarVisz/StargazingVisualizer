// Klickt die Bibliothek mit künstlichen Daten durch. Berührt weder Astro-Ordner noch Index des Nutzers.
//
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-bibliothek.mjs --daten <leerer Ordner>

import fs from "node:fs";
import path from "node:path";

/** Schreibt ein kleines FITS-Bild: drei Kanäle, 32-Bit-Kommazahlen, unterste Zeile zuerst. */
export function writeFits(file, object, { width = 64, height = 96, filter = "mixed" } = {}) {
  const cards = [
    "SIMPLE  =                    T",
    "BITPIX  =                  -32",
    "NAXIS   =                    3",
    `NAXIS1  = ${String(width).padStart(20)}`,
    `NAXIS2  = ${String(height).padStart(20)}`,
    "NAXIS3  =                    3",
    `OBJECT  = '${object.padEnd(8)}'`,
    `FILTER  = '${filter.padEnd(8)}'`,
    "END",
  ];
  const pad = (length) => Math.ceil(length / 2880) * 2880;
  const header = Buffer.alloc(pad(cards.length * 80), " ");
  cards.forEach((card, index) => header.write(card, index * 80, "latin1"));
  const data = Buffer.alloc(pad(width * height * 12));
  for (let i = 0; i < width * height * 3; i++) data.writeFloatBE(0.1 + 0.5 * ((i % 97) / 97), i * 4);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, Buffer.concat([header, data]));
}

export default async ({ ev, wait, shot, click, sleep, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <leerer Ordner> benutzen, sonst würde der echte Index verändert");
  const library = path.join(daten, "bibliothek");
  writeFits(path.join(library, "Testnebel", "Testnebel.fit"), "NGC 7000");
  writeFits(path.join(library, "Testnebel", "Andere_Fassung.fit"), "NGC 7000");

  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const check = (what, ok) => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}`);
    if (!ok) process.exitCode = 1;
  };
  const cards = () => ev("[...document.querySelectorAll('.karte')].map((card) => card.title).join()");
  const typeInto = (selector, value, event) =>
    ev(`(() => {
      const field = document.querySelector(${JSON.stringify(selector)});
      field.focus();
      field.value = ${JSON.stringify(value)};
      field.dispatchEvent(new Event("input", { bubbles: true }));
      ${event};
    })()`);

  await wait("document.querySelector('.leer')");
  // Beim ersten Start liest die App von selbst ein. Beginnt das genau zwischen Frage und Setzen, lehnt sie ab.
  for (let tries = 0; ; tries++) {
    while ((await invoke("scan_status")).running) await sleep(50);
    try {
      await invoke("set_roots", { roots: [{ path: library, role: "library" }] });
      break;
    } catch (error) {
      if (tries >= 20 || !String(error).includes("Einlesen")) throw error;
    }
  }
  await invoke("start_scan", { force: false });
  await wait("[...document.querySelectorAll('.karte')].some((card) => card.title === 'Testnebel')");
  await wait("!document.querySelector('.fortschritt')");
  check("Nur das Testprojekt ist da", (await cards()) === "Testnebel");

  await ev("document.querySelector('.karte').click()");
  await wait("document.querySelector('aside h1')");
  const main = () => invoke("list_projects").then(([project]) => project);
  const before = await main();

  await ev("document.querySelector('aside h1 button').click()");
  await wait("document.querySelector('input.titel')");
  await typeInto("input.titel", "Mein Testname", "field.blur()");
  await wait("document.querySelector('aside h1')?.innerText === 'Mein Testname'");
  check("Anzeigename geändert und gespeichert", (await main()).title === "Mein Testname");

  await typeInto("textarea", "Notiz aus der Prüfung", 'field.dispatchEvent(new Event("change", { bubbles: true }))');
  // Die Notiz speichert sich, sobald das Tippen 0,8 s ruht.
  let saved = "";
  for (let i = 0; i < 30 && saved !== "Notiz aus der Prüfung"; i++) {
    await sleep(100);
    saved = (await invoke("get_project", { id: before.id })).notes;
  }
  check("Notiz gespeichert", saved === "Notiz aus der Prüfung");

  await ev("[...document.querySelectorAll('.streifen button')].find((b) => !b.innerText.includes('Hauptbild')).click()");
  await click(".leiste button", "Als Hauptbild");
  await wait("[...document.querySelectorAll('.leiste button')].some((b) => b.innerText.includes('Festlegung aufheben'))");
  const pinned = await main();
  check("Anderes Hauptbild festgelegt", pinned.mainImagePinned && pinned.mainImage.id !== before.mainImage.id);
  await click(".leiste button", "Festlegung aufheben");
  await sleep(400);
  const released = await main();
  check("Festlegung aufgehoben", !released.mainImagePinned && released.mainImage.id === before.mainImage.id);
  await shot("projektseite.jpg");

  await click("button.zurueck", "Zurück");
  writeFits(path.join(library, "Neues_Projekt", "Neues_Projekt.fit"), "M 31");
  await sleep(30_500); // Beim Zurückkehren sieht die App frühestens nach 30 s wieder nach.
  await ev("window.dispatchEvent(new Event('focus'))");
  await wait("document.querySelectorAll('.karte').length === 2");
  check("Neues Projekt beim Zurückkehren erkannt", (await cards()).includes("Neues_Projekt"));
  check("Tägliche Sicherung angelegt", fs.readdirSync(path.join(daten, "sicherung")).length === 1);
  await shot("bibliothek.jpg");

  // Archivordner in der Oberfläche einem anderen Projekt zuordnen; erneutes Einlesen ändert das nicht.
  const archive = path.join(daten, "archiv");
  writeFits(path.join(archive, "Testnebel", "lights", "Light_NGC7000_001.fit"), "NGC 7000", { width: 16, height: 16 });
  const scanned = async (force) => {
    while ((await invoke("scan_status")).running) await sleep(50);
    await invoke("start_scan", { force });
    await sleep(300);
    while ((await invoke("scan_status")).running) await sleep(50);
  };
  while ((await invoke("scan_status")).running) await sleep(50);
  await invoke("set_roots", {
    roots: [
      { path: library, role: "library" },
      { path: archive, role: "archive" },
    ],
  });
  await scanned(false);
  const projects = await invoke("list_projects");
  const testnebel = projects.find((p) => p.name === "Testnebel");
  const other = projects.find((p) => p.name === "Neues_Projekt");
  const archived = (await invoke("get_project", { id: testnebel.id })).locations.find((l) => l.role === "archive");
  check("Archivordner automatisch dem Testnebel zugeordnet", archived?.linkSource === "auto");

  await ev("[...document.querySelectorAll('.karte')].find((card) => card.title === 'Testnebel').click()");
  await wait("document.querySelector('aside h1')");
  await click("aside .link", "Zuordnung ändern");
  await wait("document.querySelector('select.zuordnung')");
  await ev(`(() => {
    const select = document.querySelector("select.zuordnung");
    select.value = "${other.id}";
    select.dispatchEvent(new Event("change", { bubbles: true }));
  })()`);
  await sleep(600);
  const moved = (await invoke("get_project", { id: other.id })).locations.find((l) => l.role === "archive");
  check("Archivordner in der Oberfläche umgehängt", moved?.linkSource === "user");
  await scanned(true);
  const kept = (await invoke("get_project", { id: other.id })).locations.find((l) => l.role === "archive");
  check("Zuordnung bleibt nach erneutem Einlesen", kept?.linkSource === "user");
  await shot("archiv-zuordnung.jpg");
};
