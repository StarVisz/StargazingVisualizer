// Prüft das Observatorium im App-Fenster: Zeit bis alle Fotos stehen, Bildrate beim Zoomen und Ziehen, Pelikan
// mit DSS2-Himmel über die Suche, Popup und Sternbilder. Screenshots: himmel-*.jpg im Bilderordner des Werkzeugs.
//
// Nur mit einer KOPIE des Index (index.db* und den Ordner vorschau in einen eigenen Ordner kopieren):
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-himmel.mjs --daten $d
// Ohne Internet prüfen: denselben Ordner noch einmal mit $env:STARGAZING_OFFLINE = "1". Zu sehen sein müssen das
// Panorama und alles, was der erste Lauf besucht hat.

export default async (tools) => {
  const { ev, wait, sleep } = tools;
  if (!sleep) throw new Error("Werkzeug fehlt");
  await wait("document.querySelectorAll('.karte').length > 0", 60_000);
  // Ein Name in der Mitte des Pelikan-Fotos finge den Klick ab, der dessen Karte öffnen soll.
  const before = await ev(`localStorage.getItem("himmel")`);
  await ev(`localStorage.setItem("himmel", JSON.stringify({ ...JSON.parse(localStorage.getItem("himmel") ?? "{}"), objects: false }))`);
  try {
    await run(tools);
  } finally {
    await ev(before === null ? `localStorage.removeItem("himmel")` : `localStorage.setItem("himmel", ${JSON.stringify(before)})`);
  }
};

const run = async ({ ev, wait, shot, sleep }) => {
  const offline = Boolean(process.env.STARGAZING_OFFLINE);
  const clicked = Date.now();
  await ev(`[...document.querySelectorAll("nav button")].find((b) => b.innerText.trim() === "Himmel").click()`);
  await wait("document.querySelector('.himmel .kugel')?.dataset.fotosMs", 180_000);
  const loaded = await ev(`(() => {
    const host = document.querySelector('.himmel .kugel');
    return { ms: +host.dataset.fotosMs, fotos: +host.dataset.fotos };
  })()`);
  console.log(`Fotos eingeblendet: ${loaded.fotos} nach ${loaded.ms} ms (ab Klick ${Date.now() - clicked} ms)${offline ? ", ohne Internet" : ""}`);
  await sleep(3000);
  await shot(offline ? "himmel-weit-offline.jpg" : "himmel-weit.jpg");

  // Je Animationsbild ein Schritt: erst mit dem Mausrad zoomen, dann ziehen. Gemessen werden die Bildabstände.
  const rate = await ev(`(async () => {
    const canvas = document.querySelector(".himmel .himmelskugel");
    const r = canvas.getBoundingClientRect();
    const cx = r.x + r.width / 2, cy = r.y + r.height / 2;
    const gaps = [];
    let last = performance.now();
    const frame = () => new Promise((resolve) => requestAnimationFrame((t) => { gaps.push(t - last); last = t; resolve(); }));
    await frame();
    gaps.length = 0;
    for (let i = 0; i < 160; i++) {
      canvas.dispatchEvent(new WheelEvent("wheel", { deltaY: i < 80 ? -40 : 40, clientX: cx + 150 * Math.sin(i / 20), clientY: cy, bubbles: true, cancelable: true }));
      await frame();
    }
    const mouse = (type, x, y) => canvas.dispatchEvent(new PointerEvent(type, { pointerId: 1, clientX: x, clientY: y, button: 0, buttons: type === "pointerup" ? 0 : 1, bubbles: true, cancelable: true }));
    mouse("pointerdown", cx, cy);
    for (let i = 0; i < 160; i++) {
      mouse("pointermove", cx + 300 * Math.sin(i / 25), cy + 150 * Math.cos(i / 30));
      await frame();
    }
    mouse("pointerup", cx, cy);
    gaps.sort((a, b) => a - b);
    const mean = gaps.reduce((s, g) => s + g, 0) / gaps.length;
    return { frames: gaps.length, fps: 1000 / mean, median: gaps[gaps.length >> 1], p95: gaps[Math.floor(gaps.length * 0.95)], worst: gaps.at(-1) };
  })()`);
  console.log(`Bildrate: ${rate.fps.toFixed(1)} Bilder/s im Mittel über ${rate.frames} Bilder`);
  console.log(`  Abstand Median ${rate.median.toFixed(1)} ms, 95 % unter ${rate.p95.toFixed(1)} ms, längster ${rate.worst.toFixed(1)} ms`);

  // Pelikan über die Suche: Das eigene Foto steht vorn, der Flug lädt die volle Auflösung nach.
  await ev(`(() => {
    const input = document.querySelector(".himmel .suche input");
    input.value = "Pelikan";
    input.dispatchEvent(new Event("input", { bubbles: true }));
  })()`);
  await wait("document.querySelectorAll('.himmel .treffer button').length > 0", 15_000);
  const hits = await ev(`[...document.querySelectorAll(".himmel .treffer button")].map((b) => b.innerText.replace(/\\s+/g, " ").trim())`);
  console.log(`Suche „Pelikan“: ${hits.slice(0, 4).join(" | ")}`);
  await ev(`document.querySelector(".himmel .treffer button").click()`);
  await sleep(8000);
  await shot(offline ? "himmel-pelikan-offline.jpg" : "himmel-pelikan.jpg");

  // Klick in die Bildmitte trifft das Pelikan-Foto: Popup.
  await ev(`(() => {
    const canvas = document.querySelector(".himmel .himmelskugel");
    const r = canvas.getBoundingClientRect();
    const at = { clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, button: 0, bubbles: true, cancelable: true };
    canvas.dispatchEvent(new PointerEvent("pointerdown", { ...at, pointerId: 1, buttons: 1 }));
    canvas.dispatchEvent(new PointerEvent("pointerup", { ...at, pointerId: 1 }));
  })()`);
  await sleep(600);
  const popup = await ev(`document.querySelector(".himmel .karte h2")?.innerText ?? document.querySelector(".himmel .auswahl")?.innerText ?? "kein Popup"`);
  console.log(`Popup: ${popup.replace(/\s+/g, " ")}`);
  await shot(offline ? "himmel-popup-offline.jpg" : "himmel-popup.jpg");

  // Foto-Regler: Deckkraft, Aufhellen, Ausblenden und Zurückholen. Am Ende ist alles wieder wie vorher.
  const looks = () => ev(`localStorage.getItem("himmel-fotos") ?? "{}"`);
  const before = await looks();
  const press = (text) => ev(`[...document.querySelectorAll(".himmel .karte button, .himmel .schalter button")].find((b) => b.innerText.includes("${text}")).click()`);
  const opacity = (value) => ev(`(() => { const r = document.querySelector("#deckkraft"); r.value = "${value}"; r.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  const tapMiddle = () => ev(`(() => {
    const canvas = document.querySelector(".himmel .himmelskugel"), r = canvas.getBoundingClientRect();
    const at = { pointerId: 1, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, button: 0, bubbles: true, cancelable: true };
    canvas.dispatchEvent(new PointerEvent("pointerdown", { ...at, buttons: 1 }));
    canvas.dispatchEvent(new PointerEvent("pointerup", at));
  })()`);
  await opacity(40);
  await press("Aufhellen");
  await sleep(400);
  console.log(`Regler: ${await looks()}`);
  await shot("himmel-regler.jpg");
  await opacity(100);
  await press("Aufhellen");
  await press("Ausblenden");
  await sleep(400);
  await shot("himmel-ausgeblendet.jpg");
  await press("Ausgeblendete");
  await sleep(300);
  await tapMiddle();
  await wait(`[...document.querySelectorAll(".himmel .karte button")].some((b) => b.innerText.includes("Wieder einblenden"))`, 5_000);
  await press("Wieder einblenden");
  await sleep(300);
  console.log(`Foto-Regler zurückgestellt: ${(await looks()) === before ? "ja" : `NEIN, ${await looks()}`}`);

  // Der Grafiktreiber startet neu: Danach muss alles von selbst wiederkommen.
  await ev(`(() => {
    const lose = document.querySelector(".himmel .himmelskugel").getContext("webgl2").getExtension("WEBGL_lose_context");
    lose.loseContext();
    setTimeout(() => lose.restoreContext(), 300);
  })()`);
  await sleep(6000);
  await shot("himmel-treiber-neustart.jpg");

  // Weit hinaus mit Sternbildern
  await ev(`document.querySelector(".himmel .karte .schliessen")?.click()`);
  await ev(`[...document.querySelectorAll(".himmel .schalter button")].find((b) => b.innerText.includes("Sternbilder") && !b.classList.contains("an"))?.click()`);
  await ev(`(() => {
    const input = document.querySelector(".himmel .suche input");
    input.value = "Schwan";
    input.dispatchEvent(new Event("input", { bubbles: true }));
  })()`);
  await wait("[...document.querySelectorAll('.himmel .treffer button')].some((b) => b.innerText.includes('Sternbild'))", 15_000);
  await ev(`[...document.querySelectorAll(".himmel .treffer button")].find((b) => b.innerText.includes("Sternbild")).click()`);
  await sleep(4000);
  await shot(offline ? "himmel-sternbilder-offline.jpg" : "himmel-sternbilder.jpg");
  await ev(`[...document.querySelectorAll(".himmel .schalter button")].find((b) => b.innerText.includes("Sternbilder") && b.classList.contains("an"))?.click()`);

  // „Am Himmel zeigen“ auf der Projektseite des Herznebels
  await ev(`[...document.querySelectorAll("nav button")].find((b) => b.innerText.trim() === "Bibliothek").click()`);
  await wait("document.querySelectorAll('.karte').length > 0", 10_000);
  await ev(`[...document.querySelectorAll(".karte")].find((c) => c.querySelector("h3")?.innerText.trim() === "Herznebel")?.click()`);
  await wait("[...document.querySelectorAll('.knopf')].some((b) => b.innerText.includes('Am Himmel zeigen'))", 20_000);
  await ev(`[...document.querySelectorAll(".knopf")].find((b) => b.innerText.includes("Am Himmel zeigen")).click()`);
  await sleep(6000);
  const area = await ev(`document.querySelector("nav button.aktiv")?.innerText ?? ""`);
  console.log(`Am Himmel zeigen: Bereich „${area.trim()}“`);
  await shot(offline ? "himmel-herz-offline.jpg" : "himmel-herz.jpg");

  // Verlassen und zurück: Nach 10 s gibt der versteckte Himmel die vollen Auflösungen frei, danach kommen sie wieder.
  await ev(`[...document.querySelectorAll("nav button")].find((b) => b.innerText.trim() === "Statistik").click()`);
  await sleep(11_000);
  await ev(`[...document.querySelectorAll("nav button")].find((b) => b.innerText.trim() === "Himmel").click()`);
  await sleep(5000);
  await shot(offline ? "himmel-zurueck-offline.jpg" : "himmel-zurueck.jpg");

  const status = await ev(`window.__TAURI_INTERNALS__.invoke("sky_status")`);
  console.log(
    `Kachelspeicher: ${(status.storedBytes / 1e6).toFixed(1)} MB von ${(status.limitBytes / 1e9).toFixed(1)} GB, Milchstraße und Sterne ${status.dataReady ? "da" : "fehlen"}${status.downloading ? " (laden noch)" : ""}, ${status.offline ? "offline" : "online"}`,
  );
  const hint = await ev(`document.querySelector(".himmel .stand")?.innerText ?? ""`);
  if (hint.trim()) console.log(`Hinweis im Himmel: ${hint.replace(/\s+/g, " ").trim()}`);
};
