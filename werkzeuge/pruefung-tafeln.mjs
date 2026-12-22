// Klickt alle Tafelarten des Infotafel-Dialogs durch (Vorlage 16:9 und 4:5, Seitenleiste, Datenblatt, Übersicht) und
// legt jede fertige Tafel in voller Größe als JPG ab (tafel-*.jpg im Bilderordner). Speichert nichts in der App.
//
// Nur mit einer KOPIE des Index (index.db* in einen eigenen Ordner kopieren):
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-tafeln.mjs --daten $d --bilder $b
// PROJEKT=<Ordnername> wählt das Projekt (Vorgabe: Heartnebula), BILDER=<Ordner> muss zu --bilder passen.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export default async ({ ev, wait, shot, sleep, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie des Index> benutzen");
  const bilder = process.env.BILDER ?? path.join(os.tmpdir(), "stargazing-bilder");
  const check = (what, ok, detail = "") => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}${detail ? `: ${detail}` : ""}`);
    if (!ok) process.exitCode = 1;
  };
  const button = (text) =>
    ev(`[...document.querySelectorAll("button")].find((b) => b.innerText.trim().startsWith(${JSON.stringify(text)})).click()`);
  const inDialog = (selector, text) =>
    `[...document.querySelectorAll('.dialog ${selector}')].find((element) => element.innerText.trim() === ${JSON.stringify(text)})`;
  /** Setzt ein Kästchen oder Optionsfeld im Dialog über die Beschriftung. */
  const set = async (label, on = true) => {
    const found = await ev(`(() => {
      const label = ${inDialog("label", label)};
      const input = label?.querySelector('input');
      if (!input) return false;
      if (input.checked !== ${on}) input.click();
      return true;
    })()`);
    if (!found) check(`Schalter „${label}“ gefunden`, false);
  };
  const size = () => ev(`(() => { const c = document.querySelector('.dialog canvas'); return [c.width, c.height]; })()`);
  const save = async (file) => {
    await sleep(900);
    const data = await ev(`document.querySelector('.dialog canvas').toDataURL('image/jpeg', 0.9)`);
    fs.writeFileSync(path.join(bilder, file), Buffer.from(data.split(",")[1], "base64"));
    const [width, height] = await size();
    check(file, data.length > 20_000, `${width} × ${height}`);
  };
  const kind = async (label) => {
    await ev(`${inDialog(".art", label)}.click()`);
    await sleep(300);
  };

  await wait("document.querySelectorAll('.karte').length > 0", 60_000);
  const name = process.env.PROJEKT ?? "Heartnebula";
  const card = `[...document.querySelectorAll('.karte')].find((c) => c.title === ${JSON.stringify(name)})`;
  await wait(card);
  await ev(`${card}.click()`);
  await wait("document.querySelector('.leiste')");
  await sleep(1200);

  const started = Date.now();
  await button("Infotafel");
  await wait("document.querySelector('.dialog canvas')?.width === 1920 && !document.querySelector('.laedt')", 90_000);
  check("Infotafel geöffnet", true, `${Date.now() - started} ms`);
  await save("tafel-vorlage-16x9.jpg");

  await set("Koordinatengitter");
  await set("Kompass");
  await set("Maßstab");
  await set("Namen");
  await set("Umrisse");
  await save("tafel-vorlage-16x9-alles.jpg");
  await shot("tafel-dialog.jpg");

  await set("4:5");
  await save("tafel-vorlage-4x5-alles.jpg");

  await kind("Seitenleiste");
  await set("Namen", false);
  await set("16:9");
  await save("tafel-seitenleiste-16x9.jpg");
  await set("passend zum Bild");
  await save("tafel-seitenleiste-passend.jpg");

  await kind("Datenblatt");
  await save("tafel-datenblatt.jpg");

  await kind("Übersicht");
  await save("tafel-uebersicht.jpg");
  await shot("tafel-dialog-uebersicht.jpg");

  // Der Dialog merkt sich nur Name und Angaben, die Schalter muss niemand zurückstellen.
  await button("Schließen");

  // Galaxien-Gesamtübersicht, nur mit galaxien.db im Katalogordner (--kataloge)
  const galaxies = await ev(`Boolean([...document.querySelectorAll("button")].find((b) => b.innerText.trim().startsWith("Galaxien")))`);
  if (!galaxies) return;
  await button("Galaxien");
  const ready = await wait("document.querySelector('.dialog canvas:not([hidden])')?.width > 1000 || document.querySelector('.dialog .haupt')?.innerText.includes('Katalog laden')", 120_000)
    .then(() => ev(`!document.querySelector('.dialog .haupt')?.innerText.includes('Katalog laden')`))
    .catch(() => false);
  if (ready) {
    await sleep(1500);
    const data = await ev(`document.querySelector('.dialog canvas:not([hidden])').toDataURL('image/jpeg', 0.88)`);
    fs.writeFileSync(path.join(bilder, "tafel-galaxien-gesamt.jpg"), Buffer.from(data.split(",")[1], "base64"));
    const [width, height] = await ev(`(() => { const c = document.querySelector('.dialog canvas:not([hidden])'); return [c.width, c.height]; })()`);
    check("tafel-galaxien-gesamt.jpg", data.length > 50_000, `${width} × ${height}`);
    await shot("tafel-dialog-galaxien.jpg");
  } else check("Galaxienkatalog geladen", false, "kein galaxien.db im Katalogordner");
  await button("Schließen");
};
