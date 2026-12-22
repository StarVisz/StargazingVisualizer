// Prüft anklickbare Namen im Himmel: Mauszeiger, Objektfenster für Sterne und Objekte, wann es zugeht, und dass die
// Karte eines Fotos daneben erreichbar bleibt. Alle Klicks laufen als echte Mausereignisse durch das Fenster.
//
// Nur mit einer KOPIE des Index (index.db* und vorschau\*-1600.jpg in einen eigenen Ordner kopieren):
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-himmelsobjekte.mjs --daten <Kopie> --bilder <Ordner> --exe <Prüf-Fassung>
//
// Mit WIKI=1 fragt der Lauf einmal die deutsche Wikipedia nach Wega (nur die Titel werden gesendet), sonst nie. Dafür
// darf die Kopie den Text noch nicht enthalten, also je Lauf eine frische nehmen.

import { wikipediaTitles } from "../src/lib/labels/wikipedia.ts";
import { center, fieldDeg } from "../src/lib/sky/wcs.ts";

const [WIDTH, HEIGHT] = [1480, 940];
/** So viele Fotos werden höchstens angeflogen, bis auf einem ein Name steht. */
const MAX_PHOTOS = 10;

export default async ({ ev, wait, shot, sleep, click, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Ordner mit Kopie von index.db> benutzen");
  await cmd("Emulation.setDeviceMetricsOverride", { width: WIDTH, height: HEIGHT, deviceScaleFactor: 1, mobile: false });

  const check = (name, good, detail = "") => {
    console.log(`${good ? "ok    " : "FEHLER"} ${name}${detail === "" ? "" : `: ${detail}`}`);
    if (!good) process.exitCode = 1;
  };
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const count = (selector) => ev(`document.querySelectorAll(${JSON.stringify(selector)}).length`);
  const area = () => ev(`document.querySelector('header nav [aria-current="page"]')?.dataset.bereich ?? ""`);

  // Lage im Himmelsfenster, wie in `data-namen`
  let box;
  const mouse = (type, x, y, pressed = false) =>
    cmd("Input.dispatchMouseEvent", {
      type, x: box.x + x, y: box.y + y, button: type === "mouseMoved" && !pressed ? "none" : "left",
      buttons: pressed ? 1 : 0, clickCount: type === "mouseMoved" ? 0 : 1,
    });
  const move = async (x, y) => {
    await mouse("mouseMoved", x, y);
    await sleep(120);
  };
  const tap = async (x, y) => {
    await move(x, y);
    await mouse("mousePressed", x, y, true);
    await mouse("mouseReleased", x, y);
    await sleep(250);
  };
  const escape = async () => {
    const key = { key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 };
    await cmd("Input.dispatchKeyEvent", { type: "keyDown", ...key });
    await cmd("Input.dispatchKeyEvent", { type: "keyUp", ...key });
    await sleep(150);
  };
  const cursor = () => ev(`getComputedStyle(document.querySelector(".himmelskugel")).cursor`);
  const names = async () => JSON.parse((await ev(`document.querySelector(".himmel .kugel").dataset.namen`)) ?? "[]");
  const named = async (name) => (await names()).find((entry) => entry.name === name);
  /** Offenes Objektfenster, `null` ohne. `textContent`, weil die Beschriftungen in Großbuchstaben gezeigt werden. */
  const panel = () =>
    ev(`(() => {
      const one = document.querySelector(".himmel .fenster");
      if (!one) return null;
      const facts = [...one.querySelectorAll("dl > div")].map((row) => [row.querySelector("dt").textContent, row.querySelector("dd").textContent]);
      return { title: one.querySelector("h2").textContent, facts: Object.fromEntries(facts) };
    })()`);
  const asked = () => ev("window.__wiki");
  const cards = () => count(".himmel .karte, .himmel .auswahl");
  const factsText = (facts) => Object.entries(facts).map((row) => row.join(" ")).join(", ");

  /** Punkt auf dem freien Himmel, weit weg von allen Namen und von Schaltern. `inside` grenzt die Stelle ein. */
  const freePoint = async (inside = () => true) => {
    const placed = await names();
    const points = [];
    for (let y = 80; y < box.height - 60; y += 15) {
      for (let x = 20; x < box.width - 20; x += 15) {
        const clear = placed.every((one) => Math.hypot(one.x - x, one.y - y) > 60 && (Math.abs(one.tx - x) > 170 || Math.abs(one.ty - y) > 45));
        if (clear && inside(x, y)) points.push([x, y]);
      }
    }
    return ev(`${JSON.stringify(points)}.find(([x, y]) => document.elementFromPoint(${box.x} + x, ${box.y} + y)?.classList.contains("himmelskugel")) ?? null`);
  };

  // Vorher gehört das Fenster noch keiner Seite, und der Zugriff auf den Speicher schlägt fehl.
  await wait("document.querySelectorAll('.karte').length > 0", 60_000);
  const keys = ["himmel", "himmel-ansicht"];
  const before = await ev(`${JSON.stringify(keys)}.map((key) => localStorage.getItem(key))`);
  /** Lädt die Oberfläche neu und öffnet den Himmel an dieser Stelle: Die gemerkte Ansicht liest er nur beim ersten Öffnen. */
  const open = async (view) => {
    await ev("location.reload()").catch(() => {});
    await sleep(700);
    await wait("document.querySelectorAll('.karte').length > 0", 60_000);
    while ((await invoke("scan_status")).running) await sleep(200);
    // Zeichnet jede Wikipedia-Abfrage samt Antwort auf. Befehle an Rust laufen durch `fetch`.
    await ev(`(() => {
      window.__wiki = [];
      const inner = window.fetch;
      window.fetch = async (...args) => {
        if (!String(args[0]?.url ?? args[0]).includes("wikipedia_summary")) return inner(...args);
        const entry = {};
        window.__wiki.push(entry);
        const answer = await inner(...args);
        Object.assign(entry, await answer.clone().json().catch(() => null));
        return answer;
      };
    })()`);
    const settings = { frames: true, figures: false, objects: true };
    await ev(`localStorage.setItem("himmel", ${JSON.stringify(JSON.stringify(settings))}); localStorage.setItem("himmel-ansicht", ${JSON.stringify(JSON.stringify(view))})`);
    await ev(`document.querySelector('nav [data-bereich="himmel"]').click()`);
    await wait("document.querySelector('.himmel .kugel')?.dataset.fotosMs", 180_000);
    box = await ev(`(() => { const r = document.querySelector(".himmel .kugel").getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; })()`);
    await wait(`(document.querySelector(".himmel .kugel").dataset.namen ?? "[]") !== "[]"`, 15_000).catch(() => {});
    await sleep(1500);
  };

  try {
    // ---- Stern ----
    await open({ ra: 279.2, dec: 38.8, fov: 12 });
    let vega = await named("Vega");
    check("Namen stehen am Himmel, auch Vega", Boolean(vega), (await names()).map((one) => one.name).join(", "));
    if (!vega) throw new Error("Ohne Vega geht es nicht weiter");

    await move(vega.tx, vega.ty);
    check("Über der Schrift zeigt die Maus einen Finger", (await cursor()) === "pointer", await cursor());
    const beside = await freePoint();
    await move(...beside);
    check("Daneben nicht", (await cursor()) === "grab", await cursor());

    await tap(vega.tx, vega.ty);
    let opened = await panel();
    check("Klick auf die Schrift öffnet das Fenster", opened?.title === "Vega", opened?.title);
    check("Helligkeit und Sternbild stehen da", Boolean(opened?.facts.Helligkeit) && opened?.facts.Sternbild === "Leier", factsText(opened?.facts ?? {}));
    await sleep(1500);
    check("Wikipedia wartet auf den Knopf", (await asked()).length === 0 && (await count(".fenster .text")) === 0 && (await ev(`document.querySelector(".fenster .wiki").innerText.includes("Wikipedia-Text laden")`)));
    const layout = await ev(`(() => {
      const [field, one, state] = [".himmel .suche .feld", ".himmel .fenster", ".himmel .stand"].map((selector) => document.querySelector(selector).getBoundingClientRect());
      return { left: one.left - field.left, gap: one.top - field.bottom, below: state.top - one.bottom };
    })()`);
    check("Fenster steht bündig unter dem Suchfeld", layout.left === 0 && layout.gap > 0 && layout.below >= 0, JSON.stringify(layout));

    if (process.env.WIKI) {
      await click(".fenster button", "Wikipedia-Text laden");
      await wait(`document.querySelector(".fenster .text, .fenster .fehler") || /Kein passender/.test(document.querySelector(".fenster").innerText)`, 20_000);
      const text = await ev(`document.querySelector(".fenster .text")?.textContent ?? document.querySelector(".fenster .wiki").innerText`);
      check("Wikipedia beschreibt den Stern", text.includes("Wega"), `${text.slice(0, 120)}…`);
      const calls = await asked();
      check("Der Text kam aus dem Netz, mit einer Abfrage", calls.length === 1 && calls[0]?.cached === false, JSON.stringify(calls.map((one) => one?.cached)));
      const link = await ev(`[...document.querySelectorAll(".fenster .wiki .link")].map((one) => one.textContent).join(" | ")`);
      check("Artikel und Lizenz sind verlinkt", link.includes("Wega") && link.includes("CC BY-SA 4.0"), link);
      await tap(vega.tx, vega.ty);
      check("Ein zweiter Klick auf denselben Namen behält den Text", (await count(".fenster .text")) === 1 && (await asked()).length === 1);
      const candidates = wikipediaTitles({ star: { name: "Vega", latinNames: ["Alpha Lyrae", "3 Lyrae"] } });
      check("Zweites Mal aus dem Index, ohne Netz", (await invoke("wikipedia_summary", { candidates }))?.cached === true, candidates.join(", "));
    }
    await shot("himmelsobjekte-1-stern.jpg");

    await escape();
    check("Esc schließt nur das Fenster", (await panel()) === null && (await area()) === "himmel" && (await count(".himmel")) === 1);

    // ---- Suche und Fenster ----
    await tap(vega.tx, vega.ty);
    const search = async (query) => {
      await ev(`(() => { const field = document.querySelector(".himmel .suche input"); field.focus(); field.select(); })()`);
      await cmd("Input.insertText", { text: query });
      await wait("document.querySelectorAll('.himmel .treffer button').length > 0", 15_000);
    };
    await search("Ringnebel");
    const above = await ev(`(() => {
      const r = document.querySelector(".himmel .treffer button").getBoundingClientRect();
      return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)?.closest(".treffer") !== null;
    })()`);
    check("Trefferliste liegt über dem Fenster", above && (await panel()) !== null);
    await escape();
    check("Esc im Suchfeld lässt das Fenster offen", (await count(".himmel .treffer")) === 0 && (await panel())?.title === "Vega");
    await ev("document.activeElement?.blur()");

    // ---- Ziehen und leerer Himmel ----
    const from = await freePoint((x) => x > 400 && x < box.width - 300);
    await move(...from);
    await mouse("mousePressed", ...from, true);
    for (let step = 1; step <= 10; step++) {
      await mouse("mouseMoved", from[0] + step * 12, from[1] + step * 3, true);
      await sleep(25);
    }
    const dragging = await cursor();
    await mouse("mouseReleased", from[0] + 120, from[1] + 30);
    await sleep(900);
    const moved = await named("Vega");
    if (moved && process.env.WIKI) {
      await click(".fenster button", "Wikipedia-Text laden");
      await wait(`document.querySelector(".fenster .text")`, 5000);
      await tap(moved.tx, moved.ty);
      check("Auch nach dem Ziehen behält ein Klick den Text", (await count(".fenster .text")) === 1);
    }
    check("Ziehen dreht den Himmel, das Fenster bleibt offen", Boolean(moved) && Math.abs(moved.x - vega.x) > 50 && (await panel())?.title === "Vega", `Vega bei ${vega.x} → ${moved?.x}`);
    check("Beim Ziehen greift die Maus", dragging === "grabbing", dragging);
    await tap(...(await freePoint()));
    check("Klick in den leeren Himmel schließt das Fenster", (await panel()) === null);

    // ---- Schalter „Objekte“ ----
    vega = await named("Vega");
    await tap(vega.tx, vega.ty);
    check("Nach dem Ziehen geht Vega wieder auf", (await panel())?.title === "Vega");
    await click(".himmel .schalter button", "Objekte");
    await wait(`document.querySelector(".himmel .kugel").dataset.namen === "[]"`, 5000);
    check("Schalter aus schließt das Fenster", (await panel()) === null);
    await tap(vega.tx, vega.ty);
    check("Unsichtbare Namen reagieren nicht", (await panel()) === null && (await cursor()) === "grab", await cursor());
    await click(".himmel .schalter button", "Objekte");
    await wait(`document.querySelector(".himmel .kugel").dataset.namen?.includes('"Vega"')`, 5000);

    // ---- Objekt ----
    await sleep(500);
    vega = await named("Vega");
    await tap(vega.tx, vega.ty);
    check("Wieder eingeschaltet reagiert Vega", (await panel())?.title === "Vega");
    await search("Ringnebel");
    await ev(`(() => {
      const hits = [...document.querySelectorAll(".himmel .treffer button")];
      (hits.find((hit) => hit.querySelector(".name").textContent === "Ringnebel") ?? hits[0]).click();
    })()`);
    await sleep(100);
    check("Ein Flug über die Suche schließt das Fenster", (await panel()) === null);
    await wait(`document.querySelector(".himmel .kugel").dataset.namen?.includes('"Ringnebel"')`, 15_000);
    // Der Kreis um das Suchziel leuchtet noch vier Sekunden.
    await sleep(4000);
    const ring = await named("Ringnebel");
    await tap(ring.x, ring.y);
    opened = await panel();
    check("Klick auf die Markierung öffnet das Objekt", opened?.title === "Ringnebel" && opened.facts.Sternbild === "Leier", factsText(opened?.facts ?? {}));
    await shot("himmelsobjekte-2-objekt.jpg");

    // ---- Eigenes Foto ----
    const photos = (await invoke("sky_photos"))
      .map(({ wcs }) => ({ size: fieldDeg(wcs), middle: center(wcs) }))
      .toSorted((a, b) => b.size[0] * b.size[1] - a.size[0] * a.size[1]);
    let tested = false;
    for (const { size, middle } of photos.slice(0, MAX_PHOTOS)) {
      const fov = Math.max(size[0], (size[1] * box.width) / box.height) * 1.3;
      // Ab 24° blenden die Namen aus.
      if (fov > 20) continue;
      await open({ ra: middle[0], dec: middle[1], fov });
      // Dieser Kreis liegt bei jeder Drehung ganz auf dem Foto.
      const radius = ((0.45 * Math.min(...size)) / fov) * box.width;
      const inside = (x, y) => Math.hypot(x - box.width / 2, y - box.height / 2) < radius;
      const name = (await names()).find((one) => inside(one.tx, one.ty));
      const free = await freePoint(inside);
      if (!name || !free) continue;
      tested = true;
      await tap(...free);
      check("Auf dem Foto neben den Namen öffnet sich seine Karte", (await cards()) === 1 && (await panel()) === null);
      await escape();
      await tap(name.tx, name.ty);
      check("Der Name über dem Foto öffnet das Objektfenster", (await panel())?.title === name.name && (await cards()) === 0, name.name);
      await shot("himmelsobjekte-3-foto.jpg");
      await tap(...free);
      check("Die Karte löst das Objektfenster ab", (await cards()) === 1 && (await panel()) === null);
      break;
    }
    check("Ein Foto mit Namen darauf gefunden", tested, `${photos.length} Fotos am Himmel`);
  } finally {
    await ev(`(${JSON.stringify(before)}).forEach((value, index) => {
      const key = ${JSON.stringify(keys)}[index];
      if (value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    })`);
  }
};
