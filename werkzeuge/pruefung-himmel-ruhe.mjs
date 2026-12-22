// Prüft, dass der Himmel im Stillstand kein Bild zeichnet und bei jedem Anlass sofort aufwacht (`FrameLoop`).
// Ein vergessener Weckruf fiele sonst kaum auf: Nach spätestens einer Sekunde zeichnet der Himmel ohnehin nach. Diesen
// Sekundentakt schaltet das Skript deshalb ab.
//
// Nur mit einer KOPIE des Index (index.db* und vorschau\*himmel1*), deren Orte `orte-verschieben.py` verschoben hat:
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-himmel-ruhe.mjs --daten <Kopie> --bilder <Ordner> --exe <Prüf-Fassung>

import { createHash } from "node:crypto";

export default async ({ ev, wait, shot, sleep, click, cmd, daten }) => {
  if (!daten) throw new Error("Nur mit --daten <Kopie> benutzen");
  const check = (name, good, detail = "") => {
    console.log(`${good ? "ok    " : "FEHLER"} ${name}${detail === "" ? "" : `: ${detail}`}`);
    if (!good) process.exitCode = 1;
  };
  await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, height: 940, deviceScaleFactor: 1, mobile: false });
  await wait("document.querySelectorAll('.karte').length > 0", 60_000);
  const keys = ["himmel", "himmel-ansicht", "himmel-fotos"];
  const before = await ev(`${JSON.stringify(keys)}.map((key) => localStorage.getItem(key))`);
  const at = (x, y) => ev(`(() => { const r = document.querySelector(".himmel .kugel").getBoundingClientRect(); return { x: r.x + r.width * ${x}, y: r.y + r.height * ${y} }; })()`);
  const mouse = (type, { x, y }, buttons = 0, extra = {}) =>
    cmd("Input.dispatchMouseEvent", { type, x, y, button: buttons || type === "mouseReleased" ? "left" : "none", buttons, clickCount: type === "mouseMoved" || type === "mouseWheel" ? 0 : 1, ...extra });
  /** Himmel ohne Suche, Schalter und Zeitregler */
  const capture = async () =>
    (await cmd("Page.captureScreenshot", { format: "png", clip: { x: 380, y: 130, width: 900, height: 560, scale: 1 } })).result.data;
  const picture = async () => createHash("sha1").update(await capture()).digest("hex");
  /** Bilder, die die Seite in dieser Zeit anfordert */
  const frames = (ms) =>
    ev(`(async () => {
      const real = window.requestAnimationFrame;
      let count = 0;
      window.requestAnimationFrame = (run) => (count++, real.call(window, run));
      await new Promise((done) => setTimeout(done, ${ms}));
      window.requestAnimationFrame = real;
      return count;
    })()`);
  /** Größe der Zeichenfläche. Sie ändert sich nur, wenn der Himmel wirklich neu zeichnet, das Bild schon durchs Layout. */
  const size = () => ev(`(({ width, height }) => width + "x" + height)(document.querySelector(".himmel .himmelskugel"))`);
  /** Schläft der Himmel wirklich, dann Anlass: Danach muss etwas anderes zu sehen sein. */
  const wakes = async (name, act, { pause = 300, look = picture } = {}) => {
    await sleep(1600);
    const still = await look();
    const rest = await frames(700);
    await act();
    await sleep(pause);
    const after = await look();
    check(name, after !== still && rest === 0, look === size ? `${still} → ${after}` : rest ? `${rest} Bilder im Schlaf` : "");
  };
  const key = async (value, code) => {
    for (const type of ["keyDown", "keyUp"]) await cmd("Input.dispatchKeyEvent", { type, key: value, code, text: type === "keyDown" && value.length === 1 ? value : undefined });
  };

  try {
    // Ohne Sekundentakt, und die Kacheln werden nicht erst nach drei Minuten im Hintergrund freigegeben.
    await ev(`(() => {
      const [every, once] = [window.setInterval, window.setTimeout];
      window.setInterval = (run, ms, ...rest) => every(run, ms === 1000 ? 3_600_000 : ms, ...rest);
      window.setTimeout = (run, ms, ...rest) => once(run, ms === 180_000 ? 1500 : ms, ...rest);
    })()`);
    await ev(`localStorage.setItem("himmel", JSON.stringify({ frames: true, figures: false, objects: false })); localStorage.setItem("himmel-ansicht", JSON.stringify({ ra: 314, dec: 44, fov: 30 }))`);
    await ev(`document.querySelector('nav [data-bereich="himmel"]').click()`);
    await wait("document.querySelector('.himmel .kugel')?.dataset.fotosMs", 120_000);
    console.log(`Alle Fotos nach ${await ev("document.querySelector('.himmel .kugel').dataset.fotosMs")} ms`);
    await sleep(4000);
    const middle = await at(0.5, 0.5);
    await mouse("mouseMoved", middle);

    await wakes("Mausrad", () => mouse("mouseWheel", middle, 0, { deltaX: 0, deltaY: -240 }));
    await wakes("Ziehen", async () => {
      await mouse("mousePressed", middle, 1);
      for (let step = 1; step <= 6; step++) await mouse("mouseMoved", { x: middle.x + step * 15, y: middle.y + step * 6 }, 1);
      await mouse("mouseReleased", { x: middle.x + 90, y: middle.y + 36 });
    });
    await wakes("Taste −", () => key("-", "Minus"));
    await wakes("Schalter Rahmen", () => click(".himmel .schalter button", "Rahmen"));
    await wakes("Schalter Sternbilder", () => click(".himmel .schalter button", "Sternbilder"));
    await click(".himmel .schalter button", "Sternbilder");
    await wakes("Schalter Objekte", () => click(".himmel .schalter button", "Objekte"), { pause: 900 });
    await click(".himmel .schalter button", "Objekte");
    await wakes("Schalter Horizont", () => click(".himmel .schalter button", "Horizont"), { pause: 900 });
    await sleep(1500);
    await wakes("Nacht abspielen", () => click(".himmel .zeit button", "Nacht abspielen"));
    await ev(`[...document.querySelectorAll(".himmel .zeit button")].find((b) => b.innerText.includes("Anhalten"))?.click()`);
    await click(".himmel .schalter button", "Horizont");

    const find = async (query) => {
      await ev(`(() => { const field = document.querySelector(".himmel .suche input"); field.focus(); field.select(); })()`);
      await cmd("Input.insertText", { text: query });
      await wait("document.querySelectorAll('.himmel .treffer button').length > 0", 15_000);
    };
    await find("Pelikan");
    await wakes("Flug über die Suche", () => ev(`document.querySelector(".himmel .treffer button").click()`));
    await sleep(5000);
    await mouse("mousePressed", middle, 1);
    await mouse("mouseReleased", middle);
    await wait("document.querySelector('#deckkraft')", 5000);
    const opacity = (value) => ev(`(() => { const r = document.querySelector("#deckkraft"); r.value = "${value}"; r.dispatchEvent(new Event("input", { bubbles: true })); })()`);
    const old = await ev("document.querySelector('#deckkraft').value");
    await wakes("Deckkraft eines Fotos", () => opacity(30));
    await opacity(old);
    await shot("himmel-ruhe.jpg");
    await key("Escape", "Escape");

    // Versteckt und zurück
    await ev(`document.querySelector('nav [data-bereich="bibliothek"]').click()`);
    await sleep(1200);
    check("Versteckt zeichnet der Himmel gar nicht", (await frames(1500)) === 0);
    await ev(`document.querySelector('nav [data-bereich="himmel"]').click()`);
    await wakes("Nach der Rückkehr reagiert das Mausrad", () => mouse("mouseWheel", middle, 0, { deltaX: 0, deltaY: 240 }));
    await wakes("Fenstergröße", () => cmd("Emulation.setDeviceMetricsOverride", { width: 1300, height: 900, deviceScaleFactor: 1, mobile: false }), { look: size });
    await wakes("Andere Skalierung", async () => {
      await cmd("Emulation.setDeviceMetricsOverride", { width: 1300, height: 900, deviceScaleFactor: 1.5, mobile: false });
      // Die nachgestellte Skalierung meldet der Browser der Seite erst mit der nächsten Aufnahme, einen Monitorwechsel sofort.
      await capture();
    }, { look: size });

    // Kacheln freigegeben, während das Fenster kleiner war: Bei der Rückkehr muss alles wieder da sein.
    await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, height: 940, deviceScaleFactor: 1, mobile: false });
    await mouse("mouseWheel", middle, 0, { deltaX: 0, deltaY: -900 });
    await sleep(5000);
    const complete = await capture();
    await ev(`document.querySelector('nav [data-bereich="bibliothek"]').click()`);
    await cmd("Emulation.setDeviceMetricsOverride", { width: 700, height: 500, deviceScaleFactor: 1, mobile: false });
    await sleep(2500);
    await cmd("Emulation.setDeviceMetricsOverride", { width: 1480, height: 940, deviceScaleFactor: 1, mobile: false });
    await sleep(300);
    await ev(`document.querySelector('nav [data-bereich="himmel"]').click()`);
    await sleep(4000);
    const back = await capture();
    await shot("himmel-ruhe-rueckkehr.jpg");
    check("Nach langer Pause mit kleinerem Fenster ist der Himmel vollständig", back === complete, `${Math.round(complete.length / 1024)} → ${Math.round(back.length / 1024)} KB`);

    // Grafiktreiber verwirft alles
    await sleep(1500);
    // Ein schwarzes Bild packt PNG auf fast nichts zusammen, die Dateigröße verrät also, ob der Himmel wieder da ist.
    const full = (await capture()).length;
    await ev(`(async () => {
      const tool = document.querySelector(".himmel .himmelskugel").getContext("webgl2").getExtension("WEBGL_lose_context");
      tool.loseContext();
      await new Promise((done) => setTimeout(done, 500));
      tool.restoreContext();
    })()`);
    await sleep(4000);
    const again = (await capture()).length;
    check("Nach einem Neustart des Grafiktreibers steht der Himmel wieder da", again > full * 0.8, `${Math.round(full / 1024)} → ${Math.round(again / 1024)} KB`);
    await shot("himmel-ruhe-treiber.jpg");
  } finally {
    // Versteckt zeichnet der Himmel nicht mehr und überschreibt den gemerkten Ausschnitt nicht.
    await ev(`document.querySelector('nav [data-bereich="bibliothek"]').click()`);
    await ev(`(${JSON.stringify(before)}).forEach((value, index) => {
      const key = ${JSON.stringify(keys)}[index];
      if (value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    })`);
  }
};
