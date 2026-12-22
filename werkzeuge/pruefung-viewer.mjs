// Öffnet echte Bilder im Viewer, misst die Ladezeiten und macht Screenshots.
//
// Läuft mit einer KOPIE des Index, damit Vorschauen und Helligkeitswerte nicht im Index des Nutzers landen.
// Die Bilder selbst werden nur gelesen.
//
//   $d = "$env:TEMP\stargazing-viewer"; New-Item -ItemType Directory -Force $d
//   Copy-Item "$env:LOCALAPPDATA\StargazingVisualizer\index.db" $d
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-viewer.mjs --daten $d
//
// Optional: VIEWER_PROJEKTE="Herznebel,Rosettennebel" wählt die Projekte nach Anzeigenamen.

export default async ({ ev, wait, shot, sleep, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Ordner mit Kopie von index.db> benutzen");
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const key = (name) =>
    ev(`window.dispatchEvent(new KeyboardEvent("keydown", { key: ${JSON.stringify(name)}, bubbles: true }))`);
  /** Wartet im Fenster, bis der Viewer nichts mehr lädt, und liefert die Zeit ab jetzt. */
  const settle = (startedBefore = 0) =>
    ev(`(async () => {
      const t0 = performance.now() - ${startedBefore};
      const viewer = () => document.querySelector(".viewer");
      const until = (test, ms) => new Promise((resolve) => {
        const end = performance.now() + ms;
        const step = () => (test() || performance.now() > end ? resolve() : requestAnimationFrame(step));
        step();
      });
      await until(() => viewer()?.dataset.laedt === "true", 400);
      await until(() => viewer()?.dataset.laedt === "false", 20000);
      return Math.round(performance.now() - t0);
    })()`);

  await wait("document.querySelectorAll('.karte').length > 0", 30_000);
  while ((await invoke("scan_status")).running) await sleep(200);
  const wanted = (process.env.VIEWER_PROJEKTE ?? "Herznebel,Rosettennebel,Andromedagalaxie").split(",");

  for (const name of wanted) {
    const opened = await ev(`(() => {
      const card = [...document.querySelectorAll(".karte")].find((c) => c.querySelector("h3")?.innerText.trim() === ${JSON.stringify(name)});
      if (!card) return false;
      card.click();
      return true;
    })()`);
    if (!opened) {
      console.log(`FEHLER Projekt nicht gefunden: ${name}`);
      process.exitCode = 1;
      continue;
    }
    await wait("document.querySelector('.viewer')?.dataset.uebersichtMs", 30_000);
    const overview = await ev("Number(document.querySelector('.viewer').dataset.uebersichtMs)");
    const file = await ev("document.querySelector('.datei')?.innerText");
    console.log(`${name}: ${file}`);
    console.log(`  Übersicht nach ${overview} ms`);
    await sleep(300);
    const slug = name.toLowerCase().replace(/[^a-z]/g, "");
    await shot(`viewer-${slug}-1-ohne-stretch.jpg`);

    await wait("!document.querySelector('.werkzeuge button')?.disabled", 15_000);
    await key("a");
    await sleep(400);
    await shot(`viewer-${slug}-2-autostretch.jpg`);

    const t0 = await ev("performance.now()");
    await key("1");
    const full = await settle(Math.round((await ev("performance.now()")) - t0));
    console.log(`  100 % mit voller Auflösung nach ${full} ms`);
    await sleep(300);
    await shot(`viewer-${slug}-3-hundert-prozent.jpg`);

    await key("0");
    await key("a");
    await ev("document.querySelector('button.zurueck').click()");
    await wait("document.querySelectorAll('.karte').length > 0");
  }
};
