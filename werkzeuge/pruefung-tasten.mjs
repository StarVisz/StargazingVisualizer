// Prüft Tastenkürzel samt Übersicht und die neuen Abschnitte der Einstellungen (Phase 9): Zielzeiten, Copyright,
// Himmelsspeicher, Lizenzen, Version.
//
// Nur mit einer KOPIE des Index, deren Orte vorher `orte-verschieben.py` verschoben hat:
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-tasten.mjs --daten <Kopie> --bilder <Ordner> --exe <Prüf-Fassung>
//
// Schreibt Zielzeiten, Namen und Speichergrenze in die Kopie. Mit STARGAZING_OFFLINE=1 fragt der Versionsknopf nicht
// wirklich bei GitHub nach, geprüft wird dann die Meldung ohne Netz.

import { caps, SHORTCUTS } from "../src/lib/tasten.ts";

export default async ({ ev, wait, shot, sleep, click, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie des Index>, dieser Lauf schreibt in den Index");
  await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, height: 940, deviceScaleFactor: 1, mobile: false });

  const check = (name, good, detail = "") => {
    console.log(`${good ? "ok    " : "FEHLER"} ${name}${detail === "" ? "" : `: ${detail}`}`);
    if (!good) process.exitCode = 1;
  };
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const text = (selector) => ev(`(document.querySelector(${JSON.stringify(selector)})?.innerText ?? "").replace(/\\s+/g, " ").trim()`);
  // Nah genug, dass eine Stufe wirklich das 1,5-Fache ist. Fast der ganze Himmel stieße beim Verkleinern an die Grenze.
  const view = await ev(`localStorage.getItem("himmel-ansicht")`);
  await ev(`localStorage.setItem("himmel-ansicht", JSON.stringify({ ra: 314, dec: 44, fov: 20 }))`);
  const count = (selector) => ev(`document.querySelectorAll(${JSON.stringify(selector)}).length`);
  const area = () => ev(`document.querySelector('header nav [aria-current="page"]')?.dataset.bereich ?? ""`);
  const focused = () => ev(`document.activeElement?.getAttribute("aria-label") ?? ""`);
  /** Wie eine echte Taste. `text` nur bei Zeichen, sonst tippte Strg+1 eine 1. */
  const press = async (key, { ctrl = false } = {}) => {
    const code = /^\d$/.test(key) ? key.charCodeAt(0) : { Escape: 27, Enter: 13, ArrowLeft: 37, ArrowRight: 39, ArrowUp: 38, ArrowDown: 40 }[key];
    const common = { key, modifiers: ctrl ? 2 : 0, windowsVirtualKeyCode: code ?? 0 };
    await cmd("Input.dispatchKeyEvent", { type: "keyDown", ...common, ...(key.length === 1 && !ctrl ? { text: key } : {}) });
    await cmd("Input.dispatchKeyEvent", { type: "keyUp", ...common });
    await sleep(120);
  };
  const fill = async (selector, value) => {
    await ev(`(() => { const field = document.querySelector(${JSON.stringify(selector)}); field.focus(); field.select(); })()`);
    await cmd("Input.insertText", { text: value });
    await press("Enter");
    await sleep(250);
  };

  await wait("document.querySelectorAll('.karte').length > 5", 120_000);
  await wait(`!document.querySelector(".stand")?.innerText.includes("werden gelesen")`, 120_000);
  // Angebote des Rundgangs lägen über der Seite.
  await sleep(500);

  // ---- Übersicht ----
  await press("?");
  await wait(`document.querySelector("#tasten-titel")`);
  const shown = await text(".gruppen");
  const entries = Object.values(SHORTCUTS).flatMap(({ keys }) => Object.values(keys));
  const missing = entries.filter((entry) => !shown.includes(entry.text));
  check("Übersicht nennt jede Taste", missing.length === 0 && (await count(".gruppen kbd")) === entries.flatMap(caps).length, `${entries.length} Einträge`);
  await sleep(250);
  await shot("tasten-1-uebersicht.jpg");
  await press("3", { ctrl: true });
  check("Offene Übersicht sperrt den Bereichswechsel", (await area()) === "bibliothek" && (await count("#tasten-titel")) === 1);
  await press("Escape");
  check("Esc schließt die Übersicht", (await count("#tasten-titel")) === 0);
  await press("?");
  await press("?");
  check("Zweites ? schließt sie auch", (await count("#tasten-titel")) === 0);

  // ---- Bereiche und Suche ----
  const areas = ["bibliothek", "himmel", "planung", "statistik", "speicher", "einstellungen"];
  const reached = [];
  for (const [index] of areas.entries()) {
    await press(String(index + 1), { ctrl: true });
    reached.push(await area());
  }
  check("Strg+1 bis 6 wechselt den Bereich", reached.join() === areas.join(), reached.join(" "));
  await press("/");
  await wait(`document.activeElement?.type === "search"`, 3000).catch(() => {});
  check("/ öffnet die Suche der Bibliothek", (await area()) === "bibliothek" && (await focused()) === "Suchen", await focused());
  await press("?");
  await press("/");
  check("Im Suchfeld wird getippt", (await count("#tasten-titel")) === 0 && (await ev("document.activeElement.value")) === "?/", await ev("document.activeElement.value"));
  await press("2", { ctrl: true });
  check("Strg+2 geht auch aus dem Suchfeld", (await area()) === "himmel");
  await press("1", { ctrl: true });
  await fill('input[aria-label="Suchen"]', " ");
  await ev(`(() => { const field = document.querySelector('input[aria-label="Suchen"]'); field.value = ""; field.dispatchEvent(new Event("input", { bubbles: true })); field.blur(); })()`);

  // ---- Himmel ----
  await press("2", { ctrl: true });
  await wait(`document.querySelector('input[aria-label="Am Himmel suchen"]')`);
  await sleep(1500);
  /** Die App merkt sich den Ausschnitt beim Zeichnen, höchstens alle zwei Sekunden. Ein Punkt weniger Breite zeichnet neu. */
  const fov = async () => {
    await sleep(2100);
    const size = { height: 940, deviceScaleFactor: 1, mobile: false };
    await cmd("Emulation.setDeviceMetricsOverride", { width: 1479, ...size });
    await sleep(300);
    const { fov: width } = JSON.parse(await ev(`localStorage.getItem("himmel-ansicht")`));
    await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, ...size });
    return width;
  };
  await press("+");
  const near = await fov();
  await press("-");
  await press("-");
  const far = await fov();
  check("+ und − zoomen im Himmel", near > 0 && Math.abs(far / near - 2.25) < 0.15, `${near.toFixed(2)}° → ${far.toFixed(2)}°`);
  await press("+");
  await press("/");
  check("/ springt in die Himmelssuche", (await area()) === "himmel" && (await focused()) === "Am Himmel suchen", await focused());
  await press("Escape");
  await press("Escape");

  // ---- Bild ----
  await press("1", { ctrl: true });
  await wait("document.querySelector('.karte')");
  await ev("document.querySelector('.karte').click()");
  await wait("document.querySelector('article canvas')");
  await sleep(1800);
  const scale = () => ev(`[...document.querySelectorAll("article button, article span")].map((one) => one.innerText.trim()).find((one) => /^\\d+([,.]\\d+)? ?%$/.test(one)) ?? ""`);
  const before = await scale();
  await press("+");
  await press("+");
  await sleep(500);
  const zoomed = await scale();
  await press("0");
  await sleep(500);
  check("+ und 0 im Bild", before !== "" && zoomed !== before && (await scale()) === before, `${before} → ${zoomed}`);
  await press("f");
  await sleep(300);
  check("F füllt das Fenster", (await count("article.gross")) === 1);
  await press("Escape");
  check("Esc verlässt nur das Vollbild", (await count("article.gross")) === 0 && (await count("article")) === 1);
  await ev(`document.querySelector(".hilfe .frage").click()`);
  await wait(`document.querySelector(".hilfe .menue")`);
  await press("Escape");
  check("Esc schließt nur das Hilfemenü", (await count(".hilfe .menue")) === 0 && (await count("article")) === 1);
  await press("Escape");
  check("Esc geht zurück zur Bibliothek", (await count("article")) === 0 && (await area()) === "bibliothek");

  // ---- Zielzeiten ----
  await press("6", { ctrl: true });
  await wait(`document.querySelector("#einstellung-zielzeiten input")`);
  const goal = (index) => ev(`document.querySelectorAll("#einstellung-zielzeiten input")[${index}].value`);
  check("Drei Vorgaben", (await count("#einstellung-zielzeiten input")) === 3, `${await goal(0)}, ${await goal(1)}, ${await goal(2)} h`);
  const goalsOf = (open) => open.projects.flatMap((one) => one.filters.map((entry) => ({ key: `${one.project}|${entry.filter}`, project: one.project, ...entry })));
  // Eine eigene Zielzeit in der Kopie, die genau der alten Vorgabe entspricht: Auch sie darf sich nicht ändern.
  const target = goalsOf(await invoke("plan_projects", { place: null, night: null })).find((entry) => entry.suggested && entry.goalSeconds === 28_800);
  await invoke("plan_set_goal", { project: target.project, filter: target.filter, seconds: 28_800 });
  const own = await invoke("plan_projects", { place: null, night: null });
  await fill("#einstellung-zielzeiten label:nth-of-type(3) input", "10,5");
  check("Vorgabe geändert", (await invoke("plan_goal_defaults")).faint === 37_800 && (await goal(2)) === "10,5", await goal(2));
  const next = goalsOf(await invoke("plan_projects", { place: null, night: null }));
  const old = new Map(goalsOf(own).map((entry) => [entry.key, entry]));
  const kept = next.filter((entry) => !entry.suggested);
  check("Eigene Zielzeiten bleiben", kept.some((entry) => entry.key === target.key) && kept.every((entry) => old.get(entry.key)?.goalSeconds === entry.goalSeconds), `${kept.length} eigene`);
  check("Vorschläge folgen der Vorgabe", next.some((entry) => entry.suggested && entry.goalSeconds === 37_800) && !next.some((entry) => entry.suggested && entry.goalSeconds === 28_800));
  await fill("#einstellung-zielzeiten label:nth-of-type(1) input", "acht");
  check("Unsinn wird abgelehnt und zurückgesetzt", (await goal(0)) === "1,5" && (await ev("document.body.innerText")).includes("Zahl in Stunden"));

  // Zwei Felder, bevor die erste Antwort da ist: Keine Änderung darf die andere mit alten Werten überschreiben.
  await ev(`(() => {
    const fields = document.querySelectorAll("#einstellung-zielzeiten input");
    for (const [index, value] of [[0, "2"], [1, "5"]]) { fields[index].value = value; fields[index].dispatchEvent(new Event("change", { bubbles: true })); }
  })()`);
  await sleep(500);
  const both = await invoke("plan_goal_defaults");
  check("Zwei schnelle Änderungen gelten beide", both.cluster === 7200 && both.bright === 18_000 && both.faint === 37_800, JSON.stringify(both));

  // ---- Copyright ----
  await ev(`(() => {
    const field = document.querySelector("#einstellung-copyright input");
    for (const value of ["Kurz da", ""]) {
      field.value = value;
      field.dispatchEvent(new Event("input", { bubbles: true }));
      field.dispatchEvent(new Event("change", { bubbles: true }));
    }
  })()`);
  await sleep(500);
  check("Sofort wieder geleerter Name kehrt nicht zurück", !(await invoke("author_name")));
  await fill("#einstellung-copyright input", "Testname Probe");
  check("Name steht im Index", (await invoke("author_name")) === "Testname Probe");

  // ---- Himmelsspeicher ----
  await wait(`document.querySelectorAll("#einstellung-himmel .wahl button").length === 4`);
  await click("#einstellung-himmel .wahl button", "5 GB");
  await wait(`document.querySelector("#einstellung-himmel .wahl .aktiv")?.innerText.includes("5 GB")`);
  check("Obergrenze gewählt", (await invoke("sky_store")).limitBytes === 5 * 1024 ** 3, await text("#einstellung-himmel .zahl"));
  await ev(`document.getElementById("einstellung-zielzeiten").scrollIntoView()`);
  await sleep(4500);
  await shot("tasten-2-einstellungen.jpg");

  // ---- Lizenzen und Version ----
  await click("button", "Lizenzen der Programmbibliotheken");
  await wait(`document.querySelectorAll(".liste li button").length > 100`);
  const libraries = await count(".liste li button");
  await fill('input[aria-label="Bibliotheken filtern"]', "tauri");
  const filtered = await count(".liste li button");
  check("Lizenzen lassen sich filtern", libraries > 300 && filtered > 0 && filtered < libraries, `${libraries}, davon ${filtered} mit „tauri“`);
  check("Lizenztext ist zu sehen und gehört zur Liste", (await text(".text pre")).length > 200 && (await text(".text h3")).includes("tauri"), await text(".text h3"));
  await shot("tasten-3-lizenzen.jpg");
  await fill('input[aria-label="Bibliotheken filtern"]', "seiza apache-2.0 and");
  check("Hinweis zu den Sternbildlinien steht bei seiza", (await text(".text")).includes("Marc van der Sluys"));
  await press("Escape");
  await press("Escape");
  check("Esc schließt die Lizenzen", (await count("#lizenzen-titel")) === 0 && (await area()) === "einstellungen");
  await ev(`document.getElementById("einstellung-version").scrollIntoView()`);
  const version = await invoke("app_version");
  check("Version steht da", (await text("#einstellung-version")).includes(version), version);
  if (process.env.STARGAZING_OFFLINE) {
    await click("#einstellung-version button", "Nach neuer Version suchen");
    await wait(`document.body.innerText.includes("Keine Verbindung zum Internet")`, 5000);
    check("Ohne Netz sagt der Knopf das", true);
  }
  await sleep(300);
  await shot("tasten-4-version.jpg");

  await click("#einstellung-zielzeiten button", "wiederherstellen");
  await sleep(250);
  check("Vorgaben der App wieder da", (await goal(2)) === "8");
  await invoke("plan_set_goal", { project: target.project, filter: target.filter, seconds: null });
  await ev(`((value) => value === null ? localStorage.removeItem("himmel-ansicht") : localStorage.setItem("himmel-ansicht", value))(${JSON.stringify(view)})`);
};
