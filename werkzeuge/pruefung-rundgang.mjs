// Klickt Ersteinrichtung und alle Führungen durch und prüft, dass jede Stelle gefunden, umrandet und nicht verdeckt wird.
//
// Frische Installation (leerer Ordner):
//   TEIL=neu node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-rundgang.mjs --daten <leerer Ordner> --bilder <Ordner> --exe <Prüf-Fassung>
// Mit Projekten (Kopie des Index mit verschobenen Orten, siehe pruefung-planung.mjs):
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-rundgang.mjs --daten <Kopie> --bilder <Ordner> --exe <Prüf-Fassung>
//
// Löscht, was sich die WebView zum Rundgang gemerkt hat. Deshalb nur mit der Prüf-Fassung, die ihr eigenes Profil hat.

export default async ({ ev, wait, shot, click, sleep, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten, dieser Lauf legt Angaben an");
  const fresh = process.env.TEIL === "neu";
  const size = { width: 1480, height: 940 };
  await cmd("Emulation.setDeviceMetricsOverride", { ...size, deviceScaleFactor: 1, mobile: false });

  const check = (name, good, detail = "") => {
    console.log(`${good ? "ok    " : "FEHLER"} ${name}${detail === "" ? "" : `: ${detail}`}`);
    if (!good) process.exitCode = 1;
  };
  const invoke = (command, params = {}) => ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const text = (selector) => ev(`(document.querySelector(${JSON.stringify(selector)})?.innerText ?? "").replace(/\\s+/g, " ").trim()`);
  const count = (selector) => ev(`document.querySelectorAll(${JSON.stringify(selector)}).length`);
  const key = async (name) => {
    await cmd("Input.dispatchKeyEvent", { type: "keyDown", key: name, code: name });
    await cmd("Input.dispatchKeyEvent", { type: "keyUp", key: name, code: name });
  };
  const type = (selector, value) =>
    ev(`(() => { const f = document.querySelector(${JSON.stringify(selector)}); f.value = ${JSON.stringify(value)}; f.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  const restart = async () => {
    await ev(`localStorage.removeItem("rundgang")`);
    await ev(`location.reload()`);
    await sleep(1200);
    await wait(`document.querySelector("header nav button")`, 30_000);
  };

  /** Geht eine Führung mit der Pfeiltaste durch. Jeder Schritt: Fenster ganz im Bild und nicht über der Stelle. */
  const walk = async (id, expected) => {
    const titles = [];
    for (let i = 0; i < 12; i++) {
      await sleep(550);
      const state = await ev(`(() => {
        const bubble = document.querySelector(".blase");
        if (!bubble) return null;
        const box = (e) => { const r = e.getBoundingClientRect(); return { left: r.left, top: r.top, right: r.right, bottom: r.bottom }; };
        const ring = document.querySelector(".ring");
        return { title: bubble.querySelector("h2").innerText, inside: bubble.classList.contains("innen"), bubble: box(bubble), ring: ring && box(ring) };
      })()`);
      if (!state) break;
      const { bubble, ring } = state;
      const whole = bubble.left >= 0 && bubble.top >= 0 && bubble.right <= size.width && bubble.bottom <= size.height;
      const free = !ring || state.inside || bubble.left >= ring.right || bubble.right <= ring.left || bubble.top >= ring.bottom || bubble.bottom <= ring.top;
      if (!whole || !free) check(`${id}: „${state.title}“ gut platziert`, false, JSON.stringify(state));
      titles.push(state.title);
      await shot(`rundgang-${id}-${titles.length}.jpg`);
      await key("ArrowRight");
    }
    check(`Führung „${id}“`, titles.length === expected && new Set(titles).size === titles.length, `${titles.length} Schritte: ${titles.join(", ")}`);
    check(`„${id}“ endet sauber`, (await count(".blase")) === 0 && (await count(".ring")) === 0);
  };

  await wait(`document.querySelector("header nav button")`, 30_000);
  if (fresh) {
    await restart();
    await wait(`document.querySelector(".einrichtung")`);
    check("Ohne Ordner beginnt die Ersteinrichtung", (await text(".einrichtung h1")).startsWith("Willkommen"));
    check("Keine Ordner sind vorgegeben", (await invoke("get_roots")).length === 0);
    await shot("rundgang-einrichtung-1.jpg");
    await click(".einrichtung button", "Los geht’s");
    await wait(`document.querySelectorAll(".geraet").length === 9`);
    await click(".geraet button", "DWARF 3");
    await wait(`document.querySelector(".geraet.an")`);
    const { own, active } = await invoke("scopes");
    check("Teleskop gewählt", own.join() === "dwarf3" && active === "dwarf3", own.join());
    await shot("rundgang-einrichtung-2.jpg");
    await click(".einrichtung button", "Weiter");
    await shot("rundgang-einrichtung-3.jpg");
    await click(".einrichtung button", "Weiter");
    await sleep(200);
    check("DWARF: Der Ort wird verlangt", (await text(".einrichtung .inhalt")).includes("speichern den Aufnahmeort nicht"));
    await type(".einrichtung input.feld", "irgendwo");
    await click(".einrichtung button", "Weiter");
    await wait(`document.querySelector(".einrichtung .rot")`);
    check("Unbekannter Ort hält auf", (await text(".einrichtung .rot")).startsWith("Diesen Ort kennt die App nicht"));
    await type(".einrichtung input.feld", "50 Nord");
    await click(".einrichtung button", "Weiter");
    await wait(`document.querySelector(".einrichtung .rot")`);
    check("Unlesbare Koordinaten halten auf", (await text(".einrichtung .rot")).startsWith("So nicht lesbar"));
    await type(".einrichtung input.feld", "50,0 10,0");
    await click(".einrichtung button", "Weiter");
    await wait(`document.querySelector(".einrichtung h1").innerText.includes("klare Nächte")`);
    check("Standort angelegt", (await invoke("plan_places")).length === 1);
    check("Wetter ist aus, bis man es will", (await invoke("plan_weather_enabled")) === false);
    await click(".einrichtung button", "Zurück");
    await click(".einrichtung button", "Weiter");
    await sleep(300);
    check("Zurück und weiter legt keinen zweiten Standort an", (await invoke("plan_places")).length === 1);
    await click(".einrichtung button", "Weiter");
    await shot("rundgang-einrichtung-6.jpg");
    await click(".einrichtung button", "Rundgang starten");
    await walk("haupt", 7);
    await click("header nav button", "Bibliothek");
    await click(".hilfe .angebot button", "Zeigen");
    await walk("bibliothek", 3);
    await ev(`location.reload()`);
    await sleep(1500);
    await wait(`document.querySelector("header nav button")`);
    check("Beim nächsten Start kommt keine Ersteinrichtung mehr", (await count(".einrichtung")) === 0);
    return;
  }

  await wait("document.querySelectorAll('.karte').length > 5", 60_000);
  await restart();
  await wait(`[...document.querySelectorAll(".hinweis")].some((e) => e.innerText.includes("Rundgang"))`);
  check("Wer Projekte hat, bekommt den Rundgang nur angeboten", (await count(".einrichtung")) === 0 && (await count(".blase")) === 0);
  check("Vor dem Hauptrundgang keine weiteren Angebote", (await count(".angebot")) === 0);
  await click(".hinweis button", "Rundgang starten");
  await walk("haupt", 7);

  const areas = [["Bibliothek", "bibliothek", 4], ["Himmel", "himmel", 4], ["Planung", "planung", 5], ["Statistik", "statistik", 2], ["Speicher", "speicher", 4], ["Einstellungen", "einstellungen", 4]];
  for (const [button, id, steps] of areas) {
    await click("header nav button", button);
    await wait(`document.querySelector(".angebot")`);
    if (id === "planung") await wait(`document.querySelectorAll(".ziel").length > 5`);
    if (id === "statistik") await wait(`document.querySelector(".monate")`);
    if (id === "speicher") await wait(`document.querySelector(".uebersicht .laufwerke")`);
    await click(".angebot button", "Zeigen");
    await walk(id, steps);
  }
  await click("header nav button", "Bibliothek");
  await sleep(300);
  check("Gezeigte Führungen werden nicht noch einmal angeboten", (await count(".angebot")) === 0);
  await ev(`document.querySelector(".wand .karte").click()`);
  await wait(`document.querySelector("article .buehne .bild")`);
  await click(".angebot button", "Zeigen");
  await walk("projekt", 4);

  // Escape beendet nur den Rundgang, nicht auch die Ansicht darunter.
  await ev(`document.querySelector(".hilfe .frage").click()`);
  await click(".menue button", "erklären");
  await wait(`document.querySelector(".blase")`);
  await key("Escape");
  await sleep(200);
  check("Escape beendet nur den Rundgang", (await count(".blase")) === 0 && (await count("article .buehne")) === 1);
};
