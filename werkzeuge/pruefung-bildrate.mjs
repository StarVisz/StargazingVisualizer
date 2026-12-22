// Misst die Bildrate des Viewers beim Verschieben und Zoomen, mit eingeschalteter Beschriftung.
//
// Nur mit einer KOPIE des Index benutzen:
//   node werkzeuge/app-fernsteuern.mjs werkzeuge/pruefung-bildrate.mjs --daten $d
//
// BILDRATE_PROJEKT="Herznebel" wählt das Projekt nach Anzeigenamen.

export default async ({ ev, wait, sleep }) => {
  if (!sleep) throw new Error("Werkzeug fehlt");
  const name = process.env.BILDRATE_PROJEKT ?? "Herznebel";
  await wait("document.querySelectorAll('.karte').length > 0", 30_000);
  await ev(`[...document.querySelectorAll(".karte")].find((c) => c.querySelector("h3")?.innerText.trim() === ${JSON.stringify(name)})?.click()`);
  await wait("document.querySelector('.viewer')?.dataset.uebersichtMs", 30_000);
  await ev(`window.dispatchEvent(new KeyboardEvent("keydown", { key: "f", bubbles: true }))`);
  await sleep(1500);

  // Je Animationsbild ein Schritt: erst zoomen, dann ziehen. Gemessen werden die Abstände der Animationsbilder.
  const result = await ev(`(async () => {
    const canvas = document.querySelector(".viewer canvas");
    const r = canvas.getBoundingClientRect();
    const cx = r.x + r.width / 2, cy = r.y + r.height / 2;
    const gaps = [];
    let last = performance.now();
    const frame = () => new Promise((resolve) => requestAnimationFrame((t) => { gaps.push(t - last); last = t; resolve(); }));
    await frame();
    gaps.length = 0;
    for (let i = 0; i < 180; i++) {
      canvas.dispatchEvent(new WheelEvent("wheel", { deltaY: i < 90 ? -12 : 12, clientX: cx + 200 * Math.sin(i / 20), clientY: cy, bubbles: true, cancelable: true }));
      await frame();
    }
    canvas.dispatchEvent(new PointerEvent("pointerdown", { clientX: cx, clientY: cy, button: 0, pointerId: 1, bubbles: true }));
    for (let i = 0; i < 180; i++) {
      canvas.dispatchEvent(new PointerEvent("pointermove", { clientX: cx + 300 * Math.sin(i / 25), clientY: cy + 150 * Math.cos(i / 30), pointerId: 1, bubbles: true }));
      await frame();
    }
    canvas.dispatchEvent(new PointerEvent("pointerup", { clientX: cx, clientY: cy, button: 0, pointerId: 1, bubbles: true }));
    gaps.sort((a, b) => a - b);
    const mean = gaps.reduce((s, g) => s + g, 0) / gaps.length;
    return { frames: gaps.length, fps: 1000 / mean, median: gaps[gaps.length >> 1], p95: gaps[Math.floor(gaps.length * 0.95)], worst: gaps.at(-1) };
  })()`);
  console.log(`${name}: ${result.frames} Bilder, ${result.fps.toFixed(1)} Bilder/s im Mittel`);
  console.log(`  Abstand Median ${result.median.toFixed(1)} ms, 95 % unter ${result.p95.toFixed(1)} ms, längster ${result.worst.toFixed(1)} ms`);
  const labels = await ev("document.querySelector('.schalter .stand')?.innerText ?? ''");
  console.log(`  Beschriftung am Ende: ${labels}`);
};
