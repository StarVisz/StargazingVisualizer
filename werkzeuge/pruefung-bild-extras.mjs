// Prüft die Bild-Extras aus Phase 5 im App-Fenster: annotierter Export, Infotafel (16:9 und 4:5), Versionsvergleich
// und Objektnamen im Himmel. Speichert nichts, macht nur Screenshots (bild-*.jpg im Bilderordner des Werkzeugs).
//
// Nur mit einer KOPIE des Index (index.db* und den Ordner vorschau in einen eigenen Ordner kopieren):
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-bild-extras.mjs --daten $d
// PROJEKT=<Ordnername> wählt das Projekt (Vorgabe: Heartnebula). Für die Galaxien-Tafel `--kataloge` mit galaxien.db.

export default async ({ ev, wait, shot, sleep, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie des Index> benutzen");
  const check = (what, ok, detail = "") => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}${detail ? `: ${detail}` : ""}`);
    if (!ok) process.exitCode = 1;
  };
  const button = (text) =>
    ev(`[...document.querySelectorAll("button")].find((b) => b.innerText.trim().startsWith(${JSON.stringify(text)})).click()`);
  const area = (label) =>
    ev(`[...document.querySelectorAll("nav button")].find((b) => b.innerText.trim() === ${JSON.stringify(label)}).click()`);

  await wait("document.querySelectorAll('.karte').length > 0", 60_000);
  const name = process.env.PROJEKT ?? "Heartnebula";
  const card = `[...document.querySelectorAll('.karte')].find((c) => c.title === ${JSON.stringify(name)})`;
  await wait(card);
  await ev(`${card}.click()`);
  await wait("document.querySelector('.leiste')");
  await sleep(1500);
  await shot("bild-projekt.jpg");

  // Annotierter Export
  let started = Date.now();
  await button("Exportieren");
  await wait("document.querySelector('.dialog canvas')?.width > 300 && !document.querySelector('.laedt')", 60_000);
  await sleep(500);
  const exported = await ev(`(() => { const c = document.querySelector('.dialog canvas'); return { w: c.width, h: c.height, info: document.querySelector('.dialog .zahl')?.innerText ?? '' }; })()`);
  check("Export gezeichnet", exported.w > 0, `${exported.w} × ${exported.h}, ${exported.info}, ${Date.now() - started} ms`);
  await shot("bild-export.jpg");
  await button("Schließen");

  // Infotafel 16:9 und 4:5
  started = Date.now();
  await button("Infotafel");
  await wait("document.querySelector('.dialog canvas')?.width === 1920", 60_000);
  await sleep(800);
  check("Infotafel 16:9", true, `${Date.now() - started} ms`);
  await shot("bild-infotafel-16x9.jpg");
  const tafel = await ev(`(() => { const c = document.querySelector('.dialog canvas'); return c.toDataURL('image/jpeg', 0.9).length; })()`);
  check("Infotafel ist exportierbar (Canvas nicht gesperrt)", tafel > 10_000, `${Math.round(tafel / 1024)} KB`);
  await ev(`[...document.querySelectorAll('.dialog input[type=radio]')].find((r) => r.value === '4:5').click()`);
  await wait("document.querySelector('.dialog canvas')?.width === 1080");
  await sleep(500);
  await shot("bild-infotafel-4x5.jpg");
  await button("Schließen");

  // Versionsvergleich
  const compare = await ev(`Boolean([...document.querySelectorAll("button")].find((b) => b.innerText.trim().startsWith("Vergleichen")))`);
  if (compare) {
    await button("Vergleichen");
    await sleep(4000);
    const info = await ev(`document.querySelector('.dialog .leise')?.innerText ?? document.querySelector('.dialog .erklaerung:last-of-type')?.innerText ?? ''`);
    check("Vergleich", true, info);
    await shot("bild-vergleich.jpg");
    await button("Schließen");
  } else {
    console.log("       Vergleich: Bild ohne Himmelskoordinaten");
  }

  // Galaxien-Tafel (braucht galaxien.db im Katalogordner, sonst bietet der Dialog das Laden an)
  const galaxies = await ev(`Boolean([...document.querySelectorAll("button")].find((b) => b.innerText.trim().startsWith("Galaxien")))`);
  if (galaxies) {
    started = Date.now();
    await button("Galaxien");
    await wait("document.querySelector('.dialog canvas:not([hidden])')?.width > 100 || document.querySelector('.dialog .haupt')?.innerText.includes('Katalog laden')", 60_000);
    await sleep(800);
    const info = await ev(`[...document.querySelectorAll('.dialog .zahl')].map((p) => p.innerText).join(' ')`);
    check("Galaxien-Tafel", true, `${info} (${Date.now() - started} ms)`);
    await shot("bild-galaxien-gesamt.jpg");
    await ev(`[...document.querySelectorAll('.dialog input[type=radio]')].find((r) => r.value === 'tafel')?.click()`);
    await sleep(600);
    await shot("bild-galaxien-tafel.jpg");
    const overview = await ev(`Boolean([...document.querySelectorAll('.dialog input[type=radio]')].find((r) => r.value === 'uebersicht'))`);
    if (overview) {
      await ev(`[...document.querySelectorAll('.dialog input[type=radio]')].find((r) => r.value === 'uebersicht').click()`);
      await sleep(600);
      await shot("bild-galaxien-uebersicht.jpg");
    }
    await button("Schließen");
  }

  // Objektnamen im Himmel
  await ev(`document.querySelector('.zurueck')?.click()`);
  await area("Himmel");
  await wait("document.querySelector('.himmel .kugel')?.dataset.fotosMs", 180_000);
  const was = await ev(`[...document.querySelectorAll('.schalter button')].find((b) => b.innerText.trim() === 'Objekte').classList.contains('an')`);
  if (!was) await ev(`[...document.querySelectorAll('.schalter button')].find((b) => b.innerText.trim() === 'Objekte').click()`);
  await ev(`(() => {
    const input = document.querySelector(".himmel .suche input");
    input.value = "Pelikan";
    input.dispatchEvent(new Event("input", { bubbles: true }));
  })()`);
  await wait("document.querySelectorAll('.himmel .treffer button').length > 0", 15_000);
  await ev(`document.querySelector(".himmel .treffer button").click()`);
  await sleep(8000);
  await shot("bild-himmel-objekte.jpg");
  // Schalter wieder wie vorher, die WebView merkt ihn sich im Profil des Nutzers.
  if (!was) await ev(`[...document.querySelectorAll('.schalter button')].find((b) => b.innerText.trim() === 'Objekte').click()`);
};
