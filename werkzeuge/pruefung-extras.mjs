// Prüft die Daten-Extras aus Phase 5 im App-Fenster: Mond und Dunkelheit in der Statistik, Mond und Höhe auf der
// Projektseite, Nachtgrafik, Qualitätsmessung der Einzelbilder, AstroBin-Tabelle und Duplikate.
// Screenshots: extras-*.jpg im Bilderordner des Werkzeugs.
//
// Nur mit einer KOPIE des Index (index.db* und den Ordner vorschau in einen eigenen Ordner kopieren):
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-extras.mjs --daten $d
// Die Messung liest echte Einzelaufnahmen (nur lesend) und schreibt ihre Werte in die Kopie.
// PROJEKT=<Ordnername> wählt das Projekt (Vorgabe: das mit den wenigsten Einzelaufnahmen auf einer SSD ab 30 Stück).
// VERGLEICHEN=1 vergleicht zusätzlich die Inhalte gleich großer Bilder (liest mehrere GB).

export default async ({ ev, wait, shot, sleep, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie des Index> benutzen");
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const check = (what, ok, detail = "") => {
    console.log(`${ok ? "ok    " : "FEHLER"} ${what}${detail ? `: ${detail}` : ""}`);
    if (!ok) process.exitCode = 1;
  };
  const area = (label) =>
    ev(`[...document.querySelectorAll("nav button")].find((b) => b.innerText.trim() === ${JSON.stringify(label)}).click()`);

  await wait("document.querySelectorAll('.karte').length > 0", 60_000);
  while ((await invoke("scan_status")).running) await sleep(100);

  // Statistik
  let started = Date.now();
  const stats = await invoke("get_statistics");
  check("Statistik mit Mond und Dunkelheit", stats.sky.moonUp.length === 4, `${Date.now() - started} ms`);
  const placed = stats.sky.moonDown.seconds + stats.sky.moonUp.reduce((sum, e) => sum + e.seconds, 0);
  check(
    "Belichtung eingeordnet",
    Math.abs(placed + stats.sky.unknown.seconds - stats.exposure.seconds) < 1,
    `${(placed / 3600).toFixed(1)} h eingeordnet, ${(stats.sky.unknown.seconds / 3600).toFixed(1)} h ohne Ort`,
  );
  check("Mond je Nacht", stats.byNight.every((night) => night.moon !== null));
  check("Kein Aufnahmeort in der Statistik", !/latitude|longitude|sitelat|sitelong/i.test(JSON.stringify(stats)));
  await area("Statistik");
  await wait("[...document.querySelectorAll('h2')].some((h) => h.innerText.includes('Mond und Dunkelheit'))");
  await ev(`[...document.querySelectorAll('h2')].find((h) => h.innerText.includes('Mond und Dunkelheit')).scrollIntoView()`);
  await sleep(400);
  await shot("extras-statistik-mond.jpg");

  // Projekt wählen
  const projects = await invoke("list_projects");
  const wanted = process.env.PROJEKT;
  const candidates = projects
    .filter((p) => (wanted ? p.name === wanted : p.exposure.count >= 30 && (p.lights === "local" || p.lights === "both")))
    .sort((a, b) => a.exposure.count - b.exposure.count);
  const project = candidates[0];
  if (!project) throw new Error(`Kein passendes Projekt${wanted ? ` „${wanted}“` : ""}`);
  console.log(`Projekt: ${project.name} (${project.exposure.count} Einzelaufnahmen)`);

  const detail = await invoke("get_project", { id: project.id });
  const withSky = detail.sessions.filter((row) => row.sky);
  check("Mond und Höhe je Nacht", withSky.length === detail.sessions.length, `${withSky.length}/${detail.sessions.length}`);
  for (const row of detail.sessions.slice(0, 4)) {
    const sky = row.sky;
    console.log(
      `       ${row.night} ${row.filter}: Mond ${Math.round(sky.moonIllumination * 100)} %, Abstand ${Math.round(sky.moonSeparation)}°, über Horizont ${sky.moonUp === null ? "?" : Math.round(sky.moonUp * 100) + " %"}, Höhe ${sky.altitudeMin?.toFixed(1)}–${sky.altitudeMax?.toFixed(1)}°, Nacht ${sky.dark === null ? "?" : Math.round(sky.dark * 100) + " %"}`,
    );
  }

  await area("Bibliothek");
  const card = `[...document.querySelectorAll('.karte')].find((c) => c.title === ${JSON.stringify(project.name)})`;
  await wait(card);
  await ev(`${card}.click()`);
  await wait("document.querySelector('tr.nacht')");
  await sleep(800);
  await ev(`document.querySelector('aside').scrollTop = document.querySelector('aside h2:nth-of-type(2)')?.offsetTop - 40 || 600`);
  await sleep(300);
  await shot("extras-projekt-naechte.jpg");

  // Nachtgrafik
  started = Date.now();
  const chart = await invoke("night_chart", { projectId: project.id, night: detail.sessions[0].night });
  check(
    "Nachtgrafik",
    chart.curve.length > 50 && chart.frames.length > 0 && chart.twilight !== null,
    `${chart.curve.length} Punkte, ${chart.frames.length} Aufnahmen, ${Date.now() - started} ms`,
  );
  check("Kein Aufnahmeort in der Nachtgrafik", !/latitude|longitude/i.test(JSON.stringify(chart)));

  // Qualität messen
  started = Date.now();
  const total = await invoke("quality_start", { projectId: project.id });
  console.log(`       Messung gestartet: ${total} Aufnahmen`);
  if (total > 0) {
    await wait("!document.querySelector('.messung')", 30 * 60_000);
    while (await invoke("quality_status")) await sleep(200);
  }
  const seconds = (Date.now() - started) / 1000;
  const quality = await invoke("project_quality", { projectId: project.id });
  const measured = quality.filter((light) => light.quality);
  check("Alle erreichbaren gemessen", measured.length + quality.filter((l) => l.error || !l.reachable).length === quality.length, `${measured.length}/${quality.length} in ${seconds.toFixed(1)} s (${(total / seconds).toFixed(1)} je s)`);
  const errors = quality.filter((light) => light.error);
  if (errors.length) console.log(`       Fehler: ${errors[0].fileName}: ${errors[0].error}`);
  const median = (values) => values.toSorted((a, b) => a - b)[values.length >> 1];
  const fwhm = measured.map((l) => l.quality.fwhm * (l.quality.pixelScale ?? 1)).filter(Number.isFinite);
  const stars = measured.map((l) => l.quality.stars);
  const trails = measured.filter((l) => l.quality.trails.length);
  console.log(
    `       FWHM im Mittel ${median(fwhm)?.toFixed(2)}″, Sterne im Mittel ${median(stars)}, Spuren in ${trails.length} Aufnahmen`,
  );
  for (const light of trails.slice(0, 5)) console.log(`       Spur: ${light.fileName} ${JSON.stringify(light.quality.trails)}`);

  await sleep(1000);
  await ev(`document.querySelector('aside').scrollTop = 0`);
  await ev(`[...document.querySelectorAll('aside h2')].find((h) => h.innerText.includes('Einzelbilder')).scrollIntoView()`);
  await sleep(500);
  await shot("extras-projekt-einzelbilder.jpg");

  // Nachtgrafik im Fenster: die Nacht mit den meisten auffälligen Aufnahmen, sonst die neueste
  const odd = await ev(`document.querySelector('.auffaellig button')?.innerText ?? ""`);
  if (odd) await ev(`document.querySelector('.auffaellig button').click()`);
  else await ev(`document.querySelector('tr.nacht').click()`);
  await wait("document.querySelector('.kurve')", 20_000);
  await sleep(800);
  await shot("extras-nacht.jpg");
  await ev(`document.querySelector('.dialog').scrollTop = 10000`);
  await sleep(300);
  await shot("extras-nacht-einzelbilder.jpg");
  await ev(`document.querySelector('[aria-label="Schließen"]').click()`);

  // AstroBin
  await ev(`[...document.querySelectorAll('button')].find((b) => b.innerText.includes('AstroBin-Tabelle')).click()`);
  await wait("document.querySelector('pre.code')");
  const csv = await ev(`document.querySelector('pre.code').innerText`);
  check("AstroBin-Kopfzeile", csv.startsWith("date,filter,number,duration,binning,gain,"), csv.split("\n")[0]);
  check("AstroBin ohne Ort", !/lat|long|site/i.test(csv));
  console.log(csv.split("\n").slice(0, 4).map((line) => `       ${line}`).join("\n"));
  await sleep(300);
  await shot("extras-astrobin.jpg");
  await ev(`[...document.querySelectorAll('button')].find((b) => b.innerText.trim() === 'Schließen').click()`);

  // Duplikate
  await ev(`document.querySelector('.zurueck')?.click()`);
  await area("Speicher");
  await ev(`[...document.querySelectorAll('.reiter button')].find((b) => b.innerText.trim() === 'Duplikate').click()`);
  const groups = await invoke("duplicate_lights");
  check("Doppelte Einzelaufnahmen", groups.length > 0, groups.map((g) => `${g.files} in ${g.folders.map((f) => f.path).join(" + ")}`).join("; "));
  await wait("document.querySelector('main li .ordner')");
  await sleep(400);
  await shot("extras-duplikate.jpg");
  if (process.env.VERGLEICHEN) {
    started = Date.now();
    const report = await invoke("identical_images");
    console.log(
      `       Bilder verglichen: ${report.compared}, ${(report.bytesRead / 1e9).toFixed(1)} GB in ${((Date.now() - started) / 1000).toFixed(1)} s, Gruppen: ${report.groups.length}`,
    );
    for (const group of report.groups) console.log(`       gleich: ${group.files.map((f) => f.path).join(" = ")}`);
  }
};
