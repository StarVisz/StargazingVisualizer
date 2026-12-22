// Klickt den Bereich „Planung“ (Phase 7) und seine Teile im Himmel durch: Nächte, Weiter belichten, Merkliste,
// Teleskop, Standorte und Karte in den Einstellungen, Horizont mit Zeitregler, Bildausschnitt. Schreibt Namen, Zielzeiten und Merkliste in den Index.
//
// Nur mit einer KOPIE des Index, und zwar einer mit verschobenen Aufnahmeorten:
//   python werkzeuge/orte-verschieben.py <Kopie>\index.db
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-planung.mjs --daten <Kopie> --bilder <Ordner> --exe <Prüf-Fassung>
//
// `WETTER=1` schaltet auch das Wetter ein. Dann geht der (erfundene) Ort an Open-Meteo.
// Mit `--kataloge <Kopie der Kataloge samt karte-deutschland.pmtiles aus pruefkarte-bauen.py>` prüft es auch die Karte.

export default async ({ ev, wait, shot, click, sleep, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie des Index>, dieser Lauf schreibt in den Index");
  await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, height: 940, deviceScaleFactor: 1, mobile: false });

  const check = (name, good, detail = "") => {
    console.log(`${good ? "ok    " : "FEHLER"} ${name}${detail === "" ? "" : `: ${detail}`}`);
    if (!good) process.exitCode = 1;
  };
  const invoke = (command, params = {}) =>
    ev(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(params)})`);
  const timed = async (command, params) => {
    const start = performance.now();
    const result = await invoke(command, params);
    return [result, Math.round(performance.now() - start)];
  };
  const text = (selector) => ev(`(document.querySelector(${JSON.stringify(selector)})?.innerText ?? "").replace(/\\s+/g, " ").trim()`);
  const count = (selector) => ev(`document.querySelectorAll(${JSON.stringify(selector)}).length`);
  const mouse = (type, x, y, buttons = type === "mouseReleased" ? 0 : 1) =>
    // Auch `button` setzt die gedrückte Taste: Eine Bewegung ohne Taste braucht deshalb "none".
    cmd("Input.dispatchMouseEvent", { type, x, y, button: type === "mouseMoved" && !buttons ? "none" : "left", buttons, clickCount: type === "mouseMoved" ? 0 : 1 });
  const type = async (selector, value) => {
    await ev(`(() => {
      const field = document.querySelector(${JSON.stringify(selector)});
      field.focus();
      field.value = ${JSON.stringify(value)};
      field.dispatchEvent(new Event("input", { bubbles: true }));
    })()`);
  };

  await wait("document.querySelectorAll('.karte').length > 5", 120_000);
  await wait(`!document.querySelector(".stand")?.innerText.includes("werden gelesen")`, 120_000);

  // Selbst gesetzte Standorte aus der Kopie nehmen, sonst träfe die Prüfung einen davon statt des neuen. Muss vor dem
  // ersten Öffnen der Planung geschehen, danach hat die Oberfläche die Liste.
  for (const place of await invoke("plan_places")) if (place.manual) await invoke("remove_place", { place: place.id });

  // ---- Befehle ----
  const [places] = await timed("plan_places");
  const main = places[0];
  check("Standorte aus den Aufnahmen", places.length >= 2 && main.isDefault, `${places.length}, Hauptstandort ${main.nights} Nächte`);
  const [tonight, tonightMs] = await timed("plan_tonight", { place: null, night: null });
  check("Heute unter einer Sekunde", tonightMs < 1000, `${tonightMs} ms, ${tonight.targets.length} Ziele`);
  const [open, openMs] = await timed("plan_projects", { place: null, night: null });
  check("Offene Projekte unter einer Sekunde", openMs < 1000, `${openMs} ms, ${open.projects.length} Projekte`);
  const week = await invoke("plan_week", { place: null });
  check("Sieben Nächte auch ohne Wetter", week.length === 7 && week[0].night === tonight.night.night, week.map((one) => one.night).join(" "));
  const [detail, detailMs] = await timed("plan_place", { place: main.id });
  check("Sichtfenster gelernt", detail.sectors.some(Boolean) && detail.tracks.length > 10, `${detailMs} ms, ${detail.sectors.filter(Boolean).length} von 36 Abschnitten`);
  const [year, yearMs] = await timed("plan_year", { place: null, ra: 83.822, dec: -5.391 });
  check("Jahreskurve", year.open.months.filter((hours) => hours !== null).length === 12, `${yearMs} ms`);
  const horizon = await invoke("plan_horizon", { place: null, unixMs: Math.round((tonight.night.fromMs + tonight.night.toMs) / 2) });
  const all = JSON.stringify([places, tonight, open, week, detail, year, horizon]);
  check("Kein Standort in den Antworten", !/latitude|longitude|breite|laenge/i.test(all));
  check("Kurven gleich lang", tonight.targets.every((one) => one.altitudes.length === tonight.moon.length), `${tonight.moon.length} Punkte`);
  const order = tonight.targets.map((one) => (one.certain ? 1000 : 0) + one.rating.total);
  check("Sichere zuerst, dann nach Wert", order.every((value, index) => index === 0 || value <= order[index - 1] + 1e-9));
  const overlap = tonight.targets.some((one) => one.sure.spans.some((a) => one.new.spans.some((b) => a.fromMs < b.toMs - 10_000 && b.fromMs < a.toMs - 10_000)));
  check("Sicher und neu überschneiden sich nie", !overlap);
  // Die Kopie übernimmt den Schalter des Nutzers. Geprüft wird, dass ausgeschaltet nichts hinausgeht.
  await invoke("plan_set_weather", { enabled: false });
  check("Wetter ist aus", (await invoke("plan_weather_enabled")) === false && (await invoke("plan_weather", { place: null })) === null);

  // ---- Nächte ----
  const start = performance.now();
  await click("nav button", "Planung");
  await wait(`document.querySelectorAll(".ziel").length > 5`);
  check("Planung steht schnell", performance.now() - start < 1500, `${Math.round(performance.now() - start)} ms`);
  await wait(`[...document.querySelectorAll(".liste .ziel")].slice(0, 6).every((row) => row.querySelector("img.da"))`, 45_000);
  await sleep(400);
  await shot("planung-1-naechte.jpg");
  check("Sieben Nächte in der Zeitleiste", (await count(".nacht")) === 7);
  check("Ohne Wetter bietet die Leiste es an", (await text(".einschalten")).includes("10 km gerundet"));
  check("Einzelheiten erst nach Klick", (await count("aside")) === 0);
  // Die Kurven darunter müssen an derselben Uhrzeit-Leiste hängen.
  const edges = await ev(`(() => {
    const strip = document.querySelector(".nacht svg").getBoundingClientRect();
    const row = document.querySelector(".ziel .bahn").getBoundingClientRect();
    return [strip.left - row.left, strip.right - row.right];
  })()`);
  check("Leiste und Ziele liegen übereinander", edges.every((gap) => Math.abs(gap) < 1), edges.map((gap) => gap.toFixed(1)).join(" / "));
  await ev(`document.querySelectorAll(".ziel")[2].click()`);
  await sleep(400);
  const name = (index) => ev(`document.querySelectorAll(".ziel .ziel-name")[${index}].innerText`);
  check("Klick öffnet die Tafel", (await text("aside h2")) === (await name(2)), await text("aside h2"));
  await cmd("Input.dispatchKeyEvent", { type: "keyDown", key: "ArrowDown", code: "ArrowDown" });
  await sleep(200);
  check("Pfeiltaste blättert", (await text("aside h2")) === (await name(3)));
  await shot("planung-2-tafel.jpg");
  await cmd("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape" });
  await sleep(200);
  check("Escape schließt die Tafel", (await count("aside")) === 0);
  const rows = await count(".ziel");
  await click(".kopf button", "Filtern und sortieren");
  await click(".filter button", "Nur Neues");
  await sleep(200);
  check("Nur Neues", (await count(".ziel")) < rows && (await count(".ziel .marke.dein")) === 0, `${await count(".ziel")} von ${rows}`);
  await click(".filter button", "Meine");
  await sleep(200);
  check("Meine", (await count(".ziel")) > 0 && (await count(".ziel .marke:not(.dein)")) === 0, `${await count(".ziel")}`);
  await shot("planung-3-filter.jpg");
  await click(".filter button", "Zurücksetzen");
  await sleep(200);
  check("Zurücksetzen", (await count(".ziel")) === rows);
  await click(".kopf button", "Filtern und sortieren");
  await ev(`document.querySelectorAll(".nacht")[1].click()`);
  await wait(`document.querySelector("h2").innerText.startsWith("Morgen Nacht")`);
  check("Andere Nacht", (await ev(`document.querySelectorAll(".nacht")[1].classList.contains("an")`)) === true, await text("h2"));
  const far = await ev(`(() => { const d = new Date(Date.now() + 40 * 864e5); return d.toISOString().slice(0, 10); })()`);
  await ev(`(() => { const f = document.querySelector(".datum input"); f.value = "${far}"; f.dispatchEvent(new Event("change", { bubbles: true })); })()`);
  await wait(`document.querySelectorAll(".nacht").length === 8`);
  check("Nacht weiter in der Zukunft", (await text("h2")).startsWith("Nacht zum"), await text("h2"));
  await ev(`document.querySelectorAll(".nacht")[0].click()`);
  await wait(`document.querySelector("h2").innerText.startsWith("Heute Nacht")`);
  await wait(`document.querySelectorAll(".nacht").length === 7`);

  // ---- Merken ----
  await ev(`document.querySelectorAll(".ziel")[0].click()`);
  await sleep(300);
  const wished = await text("aside h2");
  await click("aside button", "Merken");
  await wait(`[...document.querySelectorAll("aside button")].some((b) => b.innerText.includes("Gemerkt"))`);
  check("Ziel gemerkt", (await invoke("plan_wishes")).some((wish) => wish.title === wished), wished);

  // ---- Weiter belichten ----
  await click(".reiter button", "Weiter belichten");
  await wait(`document.querySelectorAll(".projekt").length > 0`);
  await wait(`[...document.querySelectorAll(".foto img")].every((i) => i.complete)`);
  await sleep(300);
  await shot("planung-4-weiter.jpg");
  check("Offene Projekte", (await count(".projekt")) === open.projects.length, await text("h1"));
  const goal = open.projects[0].filters[0];
  await ev(`document.querySelector(".zeit").click()`);
  await wait(`document.querySelector(".werte input")`);
  await type(".werte input", "9,5");
  await ev(`document.querySelector(".werte input").blur()`);
  await wait(`[...document.querySelectorAll(".zeit")].some((b) => b.innerText.includes("9,5 h"))`);
  const changed = (await invoke("plan_projects", { place: null, night: null })).projects.flatMap((one) => one.filters);
  check("Zielzeit geändert", changed.some((one) => one.goalSeconds === 34_200 && !one.suggested), `vorher ${goal.goalSeconds / 3600} h`);

  // ---- Standorte ----
  await click(".womit button", "Einrichten");
  await wait(`document.querySelector(".panorama svg .frei")`);
  await sleep(500);
  check("Einrichten führt zu den Standorten", await ev(`Math.abs(document.querySelector("#einstellung-standorte").getBoundingClientRect().top - 90) < 60`));
  await type(".rechts input", "Testgarten");
  await ev(`document.querySelector(".rechts input").blur()`);
  await wait(`document.querySelector(".karten h3").innerText === "Testgarten"`);
  check("Standort benannt", (await invoke("plan_places"))[0].name === "Testgarten");
  await shot("planung-5-standorte.jpg");
  const south = `[...document.querySelectorAll(".richtung")].find((b) => b.innerText.startsWith("Süden"))`;
  // Die Anzeige wechselt sofort, gespeichert ist es einen Augenblick später.
  const stored = async (choice) => {
    for (let i = 0; i < 100; i++) {
      if ((await invoke("plan_places"))[0].directions[4] === choice) return;
      await sleep(50);
    }
    throw new Error(`Richtung nicht gespeichert: ${choice}`);
  };
  await ev(`${south}.click()`);
  await stored("free");
  const free = await invoke("plan_tonight", { place: null, night: null });
  await ev(`${south}.click()`);
  await stored("blocked");
  const blocked = await invoke("plan_tonight", { place: null, night: null });
  const sure = (view) => view.targets.filter((one) => one.certain).length;
  check("Richtung frei und verdeckt wirkt", sure(free) > sure(tonight) && blocked.targets.length < free.targets.length, `sicher ${sure(tonight)} → ${sure(free)} → ${sure(blocked)}, Ziele ${tonight.targets.length} → ${free.targets.length} → ${blocked.targets.length}`);
  await ev(`${south}.click()`);
  await stored("learned");

  // Name tippen und sofort zwei Richtungen anklicken: Nichts davon darf das andere überschreiben.
  await type(".rechts input", "Balkon");
  await ev(`(() => {
    document.querySelector(".rechts input").blur();
    const find = (name) => [...document.querySelectorAll(".richtung")].find((b) => b.innerText.startsWith(name));
    find("Südosten").click();
    find("Süden").click();
  })()`);
  await sleep(1500);
  const [saved] = await invoke("plan_places");
  check("Schnelle Änderungen überschreiben sich nicht", saved.name === "Balkon" && saved.directions[3] === "free" && saved.directions[4] === "free", `${saved.name}, ${saved.directions.join(" ")}`);
  await invoke("plan_save_place", { place: saved.id, settings: { name: "Testgarten", roof: false, directions: saved.directions.map(() => "learned") } });
  await click("nav button", "Statistik");
  await click("nav button", "Einstellungen");
  await wait(`${south}?.classList.contains("learned")`);
  await ev(`[...document.querySelectorAll(".standorte > .schalter")].find((e) => e.innerText.includes("Dach")).querySelector("input").click()`);
  await wait(`document.querySelector(".kante.dach")`);
  for (let i = 0; i < 100 && !(await invoke("plan_places"))[0].roof; i++) await sleep(50);
  const roofed = await invoke("plan_tonight", { place: null, night: null });
  check("Dach begrenzt nach oben", roofed.targets.every((one) => !one.sure.best || one.sure.best.altitude <= 82), `höchster sicherer Stand ${Math.max(...roofed.targets.map((one) => one.sure.best?.altitude ?? 0)).toFixed(1)}°`);
  await sleep(300);
  await shot("planung-6-dach.jpg");

  // ---- Eigener Standort, Karte, Verbergen ----
  const before59 = await invoke("plan_places");
  await type(".neu input", "50 Nord");
  await cmd("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter" });
  await sleep(200);
  check("Unlesbare Koordinaten werden abgelehnt", (await text(".neu .rot")).startsWith("So nicht lesbar"));
  await type(".neu input", "Fuld");
  await wait(`document.querySelectorAll(".neu [role=option]").length > 0`);
  check("Ort wird vorgeschlagen", (await text(".neu [role=option]")).startsWith("Fulda"), (await text(".neu [role=option]")).replace(/\s+/g, " "));
  await cmd("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter" });
  await wait(`document.querySelectorAll(".karten .karte").length === ${before59.length + 1}`);
  const town = (await invoke("plan_places")).find((place) => place.manual);
  check("Standort heißt wie der Ort", town?.name === "Fulda");
  await invoke("remove_place", { place: town.id });
  // Die Oberfläche weiß davon nichts, erst die Planung liest die Standorte neu.
  await click("nav button", "Planung");
  await click("nav button", "Einstellungen");
  await wait(`document.querySelectorAll(".karten .karte").length === ${before59.length}`);
  await type(".neu input", "50.05, 10.1");
  await sleep(100);
  await click(".neu button", "Hier anlegen");
  await wait(`document.querySelectorAll(".karten .karte").length === ${before59.length + 1}`);
  const added = (await invoke("plan_places")).find((place) => place.manual);
  check("Eigener Standort angelegt", Boolean(added) && !added.name && added.frames === 0, `${added?.distanceKm.toFixed(1)} km entfernt`);
  const mapped = await invoke("map_status");
  if (mapped.info) {
    await wait(`document.querySelectorAll(".nadel").length === ${before59.length + 1}`);
    await sleep(1500);
    check("Karte gezeichnet", (await count(".maplibregl-canvas")) === 1 && (await count(".nadel.eigen")) === 1);
    await ev(`document.querySelector("#einstellung-standorte").scrollIntoView()`);
    await shot("planung-6b-karte.jpg");
    const spread = await ev(`(() => { const x = [...document.querySelectorAll(".nadel")].map((e) => e.getBoundingClientRect().left); return Math.max(...x) - Math.min(...x); })()`);
    check("Der Ausschnitt umfasst alle Standorte", spread > 150, `${Math.round(spread)} px breit`);
    await ev(`document.querySelectorAll(".karten .karte")[0].click()`);
    await sleep(1500);
    await shot("planung-6b-nah.jpg");
    // Namen tippen und das Feld nicht verlassen: Ein Klick auf eine andere Nadel nimmt ihm den Fokus nicht.
    await ev(`document.querySelector(".nadel.eigen").click()`);
    await wait(`document.querySelector(".rechts input")?.value === ""`);
    await ev(`document.querySelector(".rechts input").focus()`);
    await type(".rechts input", "Hochsitz");
    await ev(`document.querySelector(".nadel:not(.eigen)").click()`);
    await sleep(1200);
    check("Getippter Name übersteht den Klick auf eine andere Nadel", (await invoke("plan_places")).some((place) => place.id === added.id && place.name === "Hochsitz"));
    const moved = await invoke("move_place", { place: added.id, latitude: 50.06, longitude: 10.12 });
    check("Verschieben gibt eine neue Kennung", moved !== added.id);
    await invoke("remove_place", { place: moved });
  } else {
    console.log("Hinweis: keine Kartendatei im Katalogordner, die Karte bleibt ungeprüft");
    await invoke("remove_place", { place: added.id });
  }
  check("Gelernte Standorte lassen sich nicht löschen", (await invoke("remove_place", { place: main.id }).then(() => "gelöscht", (error) => error.message)).includes("Aufnahmen"));
  await click("nav button", "Statistik");
  await click("nav button", "Einstellungen");
  await ev(`[...document.querySelectorAll(".standorte > .schalter")].find((e) => e.innerText.includes("Orte verbergen")).querySelector("input").click()`);
  await sleep(500);
  check("Orte verborgen", (await count(".nadel")) === 0 && (await text(".karten")).includes("Standort 1") && !(await text(".standorte")).includes("Testgarten") && !(await ev(`[...document.querySelectorAll(".standorte input")].some((f) => f.value.includes("Testgarten"))`)));
  await ev(`[...document.querySelectorAll(".standorte > .schalter")].find((e) => e.innerText.includes("Orte verbergen")).querySelector("input").click()`);

  // Wetter in den Einstellungen: Der Schalter allein fragt niemanden, erst die Planung.
  await ev(`(() => { const original = window.fetch.bind(window); window.wetterfragen = 0; window.fetch = (url, options) => { if (String(url?.url ?? url).endsWith("/plan_weather")) window.wetterfragen += 1; return original(url, options); }; })()`);
  await ev(`document.querySelector("#einstellung-wetter input").click()`);
  await sleep(400);
  await click("nav button", "Statistik");
  await click("nav button", "Einstellungen");
  await sleep(600);
  check("Einstellungen fragen nie nach dem Wetter", (await ev("window.wetterfragen")) === 0 && (await invoke("plan_weather_enabled")) === true);
  await ev(`document.querySelector("#einstellung-wetter input").click()`);
  await sleep(300);
  check("Wetter wieder aus", (await invoke("plan_weather_enabled")) === false);

  // ---- Teleskope ----
  const view = await invoke("scopes");
  check("Neun Vorlagen, S30 Pro ist Vorgabe", view.all.length === 9 && view.active === "s30pro");
  await ev(`document.querySelector("#einstellung-teleskop").scrollIntoView()`);
  const pick = (scope) => ev(`[...document.querySelectorAll(".geraet .wahl-knopf")].find((b) => b.innerText.includes(${JSON.stringify(scope)})).click()`);
  await pick("Seestar S30 Pro");
  await sleep(300);
  await pick("DWARF 3");
  await sleep(300);
  await ev(`[...document.querySelectorAll(".geraet")].find((e) => e.innerText.includes("DWARF 3")).querySelector(".aktiv").click()`);
  await sleep(400);
  check("DWARF 3 ist aktiv", (await invoke("scopes")).active === "dwarf3", (await invoke("scopes")).own.join(" "));
  await shot("planung-6c-teleskop.jpg");
  const wide = await invoke("plan_tonight", { place: null, night: null });
  const fill = (list, code) => list.targets.find((one) => one.object.code === code)?.fill;
  const shared = tonight.targets.find((one) => one.fill && fill(wide, one.object.code));
  check("Anderes Teleskop, anderes Bildfeld", Math.abs(fill(wide, shared.object.code) - shared.fill) > 0.001, `${shared.object.code}: ${shared.fill.toFixed(2)} → ${fill(wide, shared.object.code).toFixed(2)}`);
  await click("nav button", "Planung");
  await click(".reiter button", "Nächte");
  await wait(`document.querySelectorAll(".naechte .ziel").length > 5`);
  await ev(`if (!document.querySelector("aside")) document.querySelectorAll(".ziel")[0].click()`);
  await sleep(2500);
  const across = await ev(`(() => { const r = document.querySelector("aside .bild").getBoundingClientRect(); return r.width / r.height; })()`);
  check("Zielbild im Querformat", across > 1.6, across.toFixed(2));
  await shot("planung-6d-dwarf.jpg");
  await invoke("set_scopes", { own: ["s30pro"], active: "s30pro" });
  await ev(`location.reload()`);
  await sleep(1500);
  await wait("document.querySelectorAll('.karte').length > 5", 60_000);

  if (process.env.WETTER) {
    await click("nav button", "Planung");
    await wait(`document.querySelector(".einschalten button")`);
    await click(".einschalten button", "Wetter einschalten");
    await wait(`document.querySelector(".wolke")`, 20_000);
    const forecast = await invoke("plan_weather", { place: null });
    check("Vorhersage geladen", forecast !== null && forecast.nights.length === 7, `${forecast?.forecast.hours.length} Stunden, ${forecast?.forecast.chances.length} mit Wahrscheinlichkeit`);
    check("Wahrscheinlichkeiten zwischen 0 und 1", forecast.forecast.chances.length > 150 && forecast.forecast.chances.every((hour) => hour.chance >= 0 && hour.chance <= 1));
    await sleep(500);
    await shot("planung-7-wetter.jpg");
    console.log("Nächte:", await ev(`[...document.querySelectorAll(".nacht .info")].map((e) => e.innerText.replace(/\\s+/g, " ")).join(" | ")`));
    await invoke("plan_set_weather", { enabled: false });
    check("Wieder aus, keine Anfrage", (await invoke("plan_weather", { place: null })) === null);
  }

  // ---- Himmel mit Horizont ----
  await click("nav button", "Himmel");
  await wait("document.querySelector('.himmel .kugel')?.dataset.fotosMs", 180_000);
  await click(".schalter button", "Horizont");
  await wait(`document.querySelector(".regler svg")`, 20_000);
  await sleep(3500);
  await shot("planung-8-horizont.jpg");
  const tilt = () => ev(`Math.abs(Number(document.querySelector(".himmel .kugel").dataset.schief ?? "999"))`);
  check("Zenit steht oben", (await tilt()) < 2, `${await tilt()}° Abweichung`);
  const clock = await text(".uhr");
  await ev(`(() => {
    const slider = document.querySelector(".regler input");
    slider.value = String(Number(slider.value) + 3 * 3_600_000);
    slider.dispatchEvent(new Event("input", { bubbles: true }));
  })()`);
  await sleep(2500);
  check("Zeitregler", (await text(".uhr")) !== clock, `${clock} → ${await text(".uhr")}`);
  check("Zenit steht auch später oben", (await tilt()) < 2, `${await tilt()}° Abweichung`);
  await shot("planung-9-spaeter.jpg");
  await click(".regler button", "Nacht abspielen");
  const rate = await ev(`new Promise((done) => {
    const gaps = []; let last = performance.now();
    const step = (t) => { gaps.push(t - last); last = t; gaps.length < 150 ? requestAnimationFrame(step) : done(1000 / (gaps.slice(5).reduce((a, b) => a + b, 0) / (gaps.length - 5))); };
    requestAnimationFrame(step);
  })`);
  check("Nacht abspielen läuft flüssig", rate > 45, `${rate.toFixed(0)} Bilder/s`);
  await ev(`[...document.querySelectorAll(".regler button")].find((b) => b.innerText.includes("Anhalten"))?.click()`);
  await click(".schalter button", "Horizont");
  await sleep(800);

  // ---- Alter Ausschnitt ohne Teleskop ----
  await invoke("plan_save_wish", { wish: { objectId: null, title: "Alter Plan", code: null, ra: 84, dec: 34, note: null, frame: { center: [84, 34], rotation: 10, columns: 1, rows: 2, overlap: 0.15 } } });
  await click("nav button", "Statistik");
  await click("nav button", "Planung");
  await click(".reiter button", "Merkliste");
  await wait(`[...document.querySelectorAll("article h3")].some((e) => e.innerText === "Alter Plan")`);
  await ev(`[...document.querySelectorAll("article")].find((e) => e.innerText.includes("Alter Plan")).querySelector(".knopf").click()`);
  await wait(`document.querySelectorAll(".himmel aside ol li").length === 2`);
  check("Alter Ausschnitt öffnet sich mit dem S30 Pro", (await text(".himmel aside .etikett")).toLowerCase().includes("seestar s30 pro") && (await count("#teleskop")) === 0);
  await ev(`document.querySelector('[aria-label="Ausschnitt schließen"]').click()`);
  await invoke("plan_remove_wish", { id: (await invoke("plan_wishes")).find((wish) => wish.title === "Alter Plan").id });

  // ---- Bildausschnitt ----
  await click("nav button", "Planung");
  await click(".reiter button", "Nächte");
  await wait(`document.querySelectorAll(".ziel").length > 0`);
  await ev(`document.querySelector("aside .zu")?.click()`);
  await sleep(200);
  await ev(`document.querySelectorAll(".ziel")[0].click()`);
  await sleep(200);
  await ev(`[...document.querySelectorAll("aside button")].find((b) => b.innerText.startsWith("Ausschnitt")).click()`);
  await wait(`document.querySelector(".himmel aside ol li")`);
  await sleep(4500);
  await ev(`document.querySelector('[aria-label="Mehr Felder quer"]').click()`);
  await sleep(900);
  await shot("planung-10-ausschnitt.jpg");
  const values = () => ev(`[...document.querySelectorAll(".himmel aside ol li .zahl")].map((e) => e.innerText.replace(/\\s+/g, " "))`);
  const before = await values();
  const box = await ev(`(() => { const r = document.querySelector(".himmel .kugel").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
  await mouse("mouseMoved", box.x + 8, box.y + 8, 0);
  await mouse("mousePressed", box.x + 8, box.y + 8);
  for (let step = 1; step <= 10; step++) await mouse("mouseMoved", box.x + 8 - step * 9, box.y + 8 + step * 5);
  await mouse("mouseReleased", box.x - 82, box.y + 58);
  await sleep(500);
  const after = await values();
  check("Rahmen mit der Maus verschoben", after.length === before.length && after[0] !== before[0], `${before[0]} → ${after[0]}`);
  // Loslassen außerhalb des Fensters: Die Maus kommt ohne gedrückte Taste zurück und darf nichts mehr bewegen.
  await mouse("mousePressed", box.x - 70, box.y + 62);
  await mouse("mouseMoved", box.x - 60, box.y + 66);
  await sleep(200);
  const held = await values();
  await mouse("mouseMoved", box.x + 200, box.y - 150, 0);
  await sleep(200);
  check("Rahmen klebt nicht an der Maus", (await values())[0] === held[0]);
  await mouse("mouseReleased", box.x + 200, box.y - 150);
  await ev(`(() => { const r = document.querySelector("#drehung"); r.value = "20"; r.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await sleep(500);
  check("Drehung", (await text(".drehwert")).startsWith("20,0° nach Osten"), await text(".drehwert"));
  await shot("planung-11-gedreht.jpg");
  await click(".himmel aside button", "Plan merken");
  await wait(`[...document.querySelectorAll(".hinweis")].some((e) => e.innerText.includes("Merkliste"))`);
  const wishes = await invoke("plan_wishes");
  check("Ausschnitt gemerkt", wishes.some((wish) => wish.frame && Math.abs(wish.frame.rotation - 20) < 0.01), `${wishes.length} Einträge`);
  await ev(`document.querySelector('[aria-label="Ausschnitt schließen"]').click()`);
  await click("nav button", "Planung");
  await click(".reiter button", "Merkliste");
  await wait(`document.querySelectorAll("article svg").length > 0`);
  // Notiz tippen und den Reiter wechseln, ohne das Feld zu verlassen
  await type("article textarea", "Neumond abwarten");
  await click(".reiter button", "Nächte");
  await sleep(600);
  check("Notiz der Merkliste bleibt", (await invoke("plan_wishes"))[0].note === "Neumond abwarten");
  await click(".reiter button", "Merkliste");
  await wait(`document.querySelector("article textarea")?.value === "Neumond abwarten"`);
  await sleep(1500);
  await shot("planung-12-merkliste.jpg");
  await click("article button", "Entfernen");
  await wait(`document.querySelectorAll("article").length === ${wishes.length - 1}`);
  check("Von der Merkliste entfernt", (await invoke("plan_wishes")).length === wishes.length - 1);
};
