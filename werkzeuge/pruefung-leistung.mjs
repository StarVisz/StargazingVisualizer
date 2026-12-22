// Misst, wo die App Zeit, Speicher und Rechenleistung braucht: Start, jeder Bereich, Projektseite, Bild, Leerlauf.
// Zum Vergleich vor und nach einer Änderung, jeweils mit derselben Kopie und ohne andere Last auf dem Rechner.
//
// Nur mit einer KOPIE des Index (index.db*, vorschau, himmel.db*), am besten mit STARGAZING_OFFLINE=1:
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-leistung.mjs --daten <Kopie> --exe <Prüf-Fassung>
//
// ERGEBNIS=<datei.json> speichert die Werte. TEIL=start,bereiche,projekt,leerlauf beschränkt den Lauf.
// PROJEKT="Herznebel" wählt das Projekt nach Anzeigenamen.

import { execFileSync } from "node:child_process";
import fs from "node:fs";

const PARTS = (process.env.TEIL ?? "start,bereiche,projekt,leerlauf").split(",");
/** Der Himmel bleibt nach dem ersten Öffnen neben den anderen Bereichen stehen, deshalb überall `.seite` davor. */
const AREAS = {
  himmel: "document.querySelector('.himmel .kugel')?.dataset.fotosMs",
  planung: "document.querySelector('.woche') && !document.querySelector('.laedt')",
  statistik: "document.querySelector('main > .seite .monate')",
  speicher: "document.querySelectorAll('main > .seite .foto').length > 10 && document.querySelector('main > .seite .schritt')",
  einstellungen: "document.querySelector('#einstellung-version')",
  bibliothek: "document.querySelectorAll('.karte').length > 0",
};

/** Alle Prozesse der App samt WebView: Rechenzeit in s und Speicher in MB, je Aufgabe. */
function processes(pid) {
  const script = `
    $all = Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,Name,CommandLine
    $app = $all | Where-Object ProcessId -eq ${pid}
    $wanted = @($app); $front = @($app.ProcessId)
    while ($front) { $next = @($all | Where-Object { $_.ParentProcessId -in $front -and $_.Name -eq 'msedgewebview2.exe' }); $wanted += $next; $front = @($next.ProcessId) }
    @($wanted | ForEach-Object {
      $p = Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue
      if ($p) {
        $type = if ($_.CommandLine -match '--type=([a-z-]+)') { $Matches[1] } elseif ($_.Name -like 'stargazing*') { 'app' } else { 'browser' }
        [pscustomobject]@{ type = $type; cpu = $p.TotalProcessorTime.TotalSeconds; mb = $p.PrivateMemorySize64 / 1MB; start = ([DateTimeOffset]$p.StartTime).ToUnixTimeMilliseconds() }
      }
    }) | ConvertTo-Json -Compress`;
  const list = JSON.parse(execFileSync("pwsh", ["-NoProfile", "-Command", script], { encoding: "utf8" }));
  const byType = {};
  for (const one of list) {
    const entry = (byType[one.type] ??= { cpu: 0, mb: 0, start: one.start });
    entry.cpu += one.cpu;
    entry.mb += one.mb;
  }
  return byType;
}
const memory = (list) => ({
  ...Object.fromEntries(Object.entries(list).map(([type, one]) => [type, Math.round(one.mb)])),
  gesamt: Math.round(Object.values(list).reduce((sum, one) => sum + one.mb, 0)),
});

const PROBE = `(() => {
  performance.setResourceTimingBufferSize(20000);
  window.__lang = [];
  new PerformanceObserver((list) => { for (const e of list.getEntries()) window.__lang.push([Math.round(e.startTime), Math.round(e.duration)]); }).observe({ type: "longtask", buffered: true });
})()`;

export default async ({ ev, wait, sleep, cmd, daten, pid }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie> benutzen");
  const result = {};
  const note = (key, value) => {
    result[key] = value;
    console.log(`${key}: ${typeof value === "string" ? value : JSON.stringify(value)}`);
  };
  /** Befehle an Rust und Dateien seit `from`, die langsamsten zuerst. */
  const requests = (from) =>
    ev(`(() => {
      const list = performance.getEntriesByType("resource").filter((e) => e.startTime >= ${from});
      const name = (e) => decodeURIComponent(new URL(e.name).pathname).split("/").pop() || e.name;
      const ipc = list.filter((e) => e.name.includes("ipc.localhost")).map((e) => [name(e), Math.round(e.duration), Math.round((e.decodedBodySize || e.transferSize) / 1024)]);
      const rest = list.filter((e) => !e.name.includes("ipc.localhost"));
      return { befehle: ipc.toSorted((a, b) => b[1] - a[1]).slice(0, 8), anzahl: ipc.length, dateien: rest.length, dateienMB: +(rest.reduce((s, e) => s + (e.decodedBodySize || 0), 0) / 1e6).toFixed(1) };
    })()`);
  const longTasks = (from) => ev(`(() => { const l = window.__lang.filter(([at]) => at >= ${from}); return { anzahl: l.length, summeMs: l.reduce((s, [, d]) => s + d, 0), laengsteMs: Math.max(0, ...l.map(([, d]) => d)) }; })()`);
  const now = () => ev("performance.now()");
  const settled = async (condition, limit = 60_000) => {
    const start = await now();
    // Im Fenster gewartet, nicht über die Fernsteuerung: genauer und ohne Pausen von 50 ms.
    const ms = await ev(`new Promise((resolve) => {
      const step = () => (${condition}) ? resolve(performance.now()) : performance.now() - ${start} > ${limit} ? resolve(null) : requestAnimationFrame(step);
      step();
    })`);
    return ms === null ? null : Math.round(ms - start);
  };

  await wait("document.querySelectorAll('.karte').length > 0", 60_000);
  if (PARTS.includes("start")) {
    const born = processes(pid).app.start;
    const cold = await ev(`(() => {
      const at = (t) => Math.round(performance.timeOrigin + t - ${born});
      const paint = performance.getEntriesByName("first-contentful-paint")[0];
      const call = (n) => performance.getEntriesByType("resource").find((e) => e.name.includes("ipc.localhost/" + n));
      const script = performance.getEntriesByType("resource").find((e) => e.initiatorType === "script");
      return { fensterinhalt: at(0), skript: script && at(script.responseEnd), ersterText: paint && at(paint.startTime), projekteDa: call("list_projects") && at(call("list_projects").responseEnd) };
    })()`);
    note("Kaltstart ab Prozessbeginn (ms)", cold);

    await cmd("Page.addScriptToEvaluateOnNewDocument", { source: PROBE });
    await cmd("Page.reload");
    await sleep(500);
    await wait("document.querySelectorAll('.karte').length > 0", 60_000);
    while (await ev(`window.__TAURI_INTERNALS__.invoke("scan_status").then((s) => s.running)`)) await sleep(200);
    await sleep(1500);
    note("Neu geladen: Befehle", await requests(0));
    note("Neu geladen: Rechenblöcke über 50 ms", await longTasks(0));
    note("Neu geladen: Skripte und DOM", await ev(`({ skriptMs: Math.round(performance.getEntriesByType("navigation")[0].domContentLoadedEventStart - performance.getEntriesByType("navigation")[0].responseEnd), knoten: document.querySelectorAll("*").length, ersterText: Math.round(performance.getEntriesByName("first-contentful-paint")[0]?.startTime ?? -1) })`));
    note("Speicher nach Start (MB)", memory(processes(pid)));
  } else {
    await ev(PROBE);
  }

  const open = async (area) => {
    const from = await now();
    await ev(`document.querySelector('nav [data-bereich="${area}"]').click()`);
    const ready = await settled(AREAS[area]);
    await sleep(2500);
    return { bereitMs: ready, blockiert: await longTasks(from), ...(await requests(from)) };
  };
  if (PARTS.includes("bereiche")) {
    for (const area of Object.keys(AREAS)) note(`${area}, erstes Öffnen`, await open(area));
    for (const area of Object.keys(AREAS)) {
      const again = await open(area);
      note(`${area}, noch einmal`, { bereitMs: again.bereitMs, blockiert: again.blockiert, befehle: again.befehle.slice(0, 3) });
    }
    note("Speicher nach allen Bereichen (MB)", memory(processes(pid)));
  }

  if (PARTS.includes("projekt")) {
    const name = process.env.PROJEKT ?? "Herznebel";
    await ev(`document.querySelector('nav [data-bereich="bibliothek"]').click()`);
    await wait("document.querySelectorAll('.karte').length > 0");
    for (const run of ["erstes Mal", "zweites Mal"]) {
      const from = await now();
      await ev(`[...document.querySelectorAll(".karte")].find((c) => c.querySelector("h3")?.innerText.trim() === ${JSON.stringify(name)}).click()`);
      const page = await settled("document.querySelector('aside h1')");
      const image = await settled("document.querySelector('.viewer')?.dataset.uebersichtMs");
      await sleep(2500);
      note(`Projekt ${name}, ${run}`, { seiteMs: page, bildMs: image, blockiert: await longTasks(from), ...(await requests(from)) });
      await ev(`document.querySelector('nav [data-bereich="bibliothek"]').click()`);
      await wait("document.querySelectorAll('.karte').length > 0");
      await sleep(800);
    }
    note("Speicher nach dem Projekt (MB)", memory(processes(pid)));
  }

  if (PARTS.includes("leerlauf")) {
    for (const area of ["himmel", "bibliothek", "planung"]) {
      await ev(`document.querySelector('nav [data-bereich="${area}"]').click()`);
      // Nach 10 s gibt der versteckte Himmel die vollen Auflösungen frei.
      await sleep(12_000);
      const before = processes(pid);
      const from = performance.now();
      await sleep(8000);
      const after = processes(pid);
      const seconds = (performance.now() - from) / 1000;
      const load = Object.fromEntries(Object.keys(after).map((type) => [type, +(((after[type].cpu - (before[type]?.cpu ?? 0)) / seconds) * 100).toFixed(1)]));
      note(`Leerlauf ${area} (Prozent eines Kerns)`, load);
      note(`Speicher im Leerlauf ${area} (MB)`, memory(after));
    }
  }
  if (process.env.ERGEBNIS) fs.writeFileSync(process.env.ERGEBNIS, JSON.stringify(result, null, 1));
};
