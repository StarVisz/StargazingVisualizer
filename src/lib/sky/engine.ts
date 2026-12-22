// Himmelskugel des Observatoriums: eigener WebGL2-Renderer hinter einer schmalen Schnittstelle.
//
// Die Bildschleife gehört Sky.svelte: erst `step` (Bewegung), dann `render`, dann die eigene Zeichenfläche für Rahmen
// und Namen. So zeigen beide Flächen immer denselben Augenblick. Alle Daten kommen über himmel:// und vorschau://, die
// Oberfläche geht nie selbst ins Netz.

import { Camera, dot, fovOf, halfWidthOf, MIN_FOV, skyOf, vectorOf, type Vector } from "./camera";
import { largestMilkyWay, NotThere, type Missing } from "./nachladen";
import { SkyRenderer, type PhotoStyle } from "./renderer";
import { parseStars } from "./stars";
import type { Wcs } from "./wcs";

export type { PhotoStyle } from "./renderer";

const DATA = "http://himmel.localhost/daten";
/** Ab so vielen Pixeln gilt eine Mausbewegung als Ziehen */
const CLICK_SLOP = 4;

export interface View {
  ra: number;
  dec: number;
  /** Bildfeld waagrecht in Grad */
  fov: number;
}

export interface SkyEngine {
  /** Mitte des Ausschnitts (RA, Dec) in Grad */
  center(): [number, number];
  /** Bildfeld waagrecht in Grad. Über 180° schrumpft nur noch die Scheibe. */
  fov(): number;
  /** Zoomt um die Mitte, sanft wie das Mausrad. Über 1 heißt näher. */
  zoomBy(factor: number): void;
  /** Lage in CSS-Pixeln des Himmelsfensters, `null` auf der abgewandten Himmelsseite */
  toScreen(ra: number, dec: number): [number, number] | null;
  /** Himmelsposition unter einem Pixel, `null` neben der Himmelskugel */
  toSky(x: number, y: number): [number, number] | null;
  /** Verschiebt nur die Mitte, das Bildfeld bleibt */
  moveTo(ra: number, dec: number): void;
  /** Dreht die Ansicht so, dass ein Punkt mit diesem Positionswinkel (von Nord über Ost) oben steht. 0: Norden oben */
  setUp(positionAngle: number): void;
  jump(view: View): void;
  fly(view: View, seconds?: number): void;
  /** Führt laufende Flüge und Zoomschritte bis `now` weiter */
  step(now: number): void;
  /** Ein Flug oder ein Zoomschritt läuft noch */
  moving(): boolean;
  render(now: number): void;
  /** Gibt Kacheln frei, die gerade nicht im Ausschnitt liegen. Beim Verschieben kommen sie aus dem Speicher auf der Platte. */
  releaseHiddenTiles(): void;
  /** Holt Milchstraße und Sterne. Liefert, was fehlt und warum, leer wenn alles da ist. */
  loadData(): Promise<Missing[]>;
  /**
   * Blendet ein Foto ein und wartet, bis es im Grafikspeicher liegt. `wcs` gilt für die volle Bildgröße, die Vorschau
   * füllt sie ganz. `area` ist das Bildfeld in Quadratgrad: Kleinere Fotos liegen immer über größeren.
   */
  addPhoto(name: string, source: string | ImageBitmap, wcs: Wcs, area: number, style: PhotoStyle): Promise<void>;
  /** Holt und entpackt ein Foto für `addPhoto`. Wer es nicht einblendet, muss es schließen. */
  fetchPhoto(url: string): Promise<ImageBitmap>;
  removePhoto(name: string): void;
  stylePhoto(name: string, style: PhotoStyle): void;
  /** Es gibt etwas Neues zu zeigen: Der Blick hat sich bewegt oder eine Ebene hat sich geändert. */
  onWake(handler: () => void): void;
  /** Klick ohne Ziehen */
  onClick(handler: (ra: number, dec: number, x: number, y: number) => void): void;
  /** Der Grafiktreiber hat alles verworfen (Neustart des Treibers, Ruhezustand): Fotos müssen neu eingeblendet werden. */
  onRestored(handler: () => void): void;
  close(): void;
}

interface Flight {
  from: Vector;
  axis: Vector;
  angle: number;
  zoomFrom: number;
  zoomTo: number;
  /** So weit zoomt ein langer Flug zwischendurch hinaus (Logarithmus), damit man den Weg sieht */
  lift: number;
  start: number;
  duration: number;
  target: View;
}

/** Bild aus einer Antwort, außerhalb des Hauptthreads dekodiert */
async function picture(url: string, options?: ImageBitmapOptions): Promise<ImageBitmap> {
  const response = await fetch(url);
  if (response.status === 404) throw new NotThere(await response.text());
  if (!response.ok) throw new Error(`${response.status} ${await response.text()}`);
  return createImageBitmap(await response.blob(), options);
}

const fetchPhoto = (url: string) => picture(url, { premultiplyAlpha: "premultiply" });

export function createSky(container: HTMLElement, view: View): SkyEngine {
  const camera = new Camera(view.ra, view.dec, view.fov);
  const canvas = document.createElement("canvas");
  canvas.className = "himmelskugel";
  canvas.style.cssText = "position:absolute;inset:0;width:100%;height:100%;display:block;touch-action:none;cursor:grab";
  container.append(canvas);
  let wake: () => void = () => {};
  let renderer = new SkyRenderer(canvas, () => wake());
  const stopListening = new AbortController();
  const { signal } = stopListening;

  const measure = () => {
    // Versteckt hat der Himmel keine Größe. Dann bleibt alles, wie es war, sonst ginge der Zoom verloren.
    if (!container.clientWidth || !container.clientHeight) return;
    camera.resize(container.clientWidth, container.clientHeight);
    renderer.invalidate();
  };
  const observer = new ResizeObserver(measure);
  observer.observe(container);
  measure();

  let flight: Flight | null = null;
  /** Ziel des Mausrads als Logarithmus der Bildbreite und der Punkt, der dabei stehen bleibt */
  let zoom: { target: number; place: Vector | null; x: number; y: number } | null = null;
  let lastStep = performance.now();
  let clicked: (ra: number, dec: number, x: number, y: number) => void = () => {};
  let restored: () => void = () => {};

  // Maus und Finger. Zwei Finger zoomen um ihre Mitte.
  const pointers = new Map<number, { x: number; y: number }>();
  let press: { x: number; y: number; moved: boolean } | null = null;
  let held: Vector | null = null;
  let spread = 0;

  const position = (event: MouseEvent) => {
    const box = canvas.getBoundingClientRect();
    return { x: event.clientX - box.left, y: event.clientY - box.top };
  };
  const middle = () => {
    const all = [...pointers.values()];
    const sum = all.reduce((a, b) => ({ x: a.x + b.x, y: a.y + b.y }), { x: 0, y: 0 });
    return { x: sum.x / all.length, y: sum.y / all.length };
  };
  const distance = () => {
    const [a, b] = [...pointers.values()];
    return a && b ? Math.hypot(a.x - b.x, a.y - b.y) : 0;
  };
  const regrip = () => {
    if (!pointers.size) {
      held = null;
      return;
    }
    const { x, y } = middle();
    held = camera.direction(x, y, true);
    spread = distance();
  };

  canvas.addEventListener(
    "pointerdown",
    (event) => {
      if (event.button !== 0) return;
      // Nachgestellte Ereignisse der Prüfskripte gehören zu keinem echten Zeiger.
      if (event.isTrusted) canvas.setPointerCapture(event.pointerId);
      const at = position(event);
      pointers.set(event.pointerId, at);
      press = pointers.size === 1 ? { ...at, moved: false } : null;
      flight = null;
      zoom = null;
      canvas.style.cursor = "grabbing";
      regrip();
      wake();
    },
    { signal },
  );
  canvas.addEventListener(
    "pointermove",
    (event) => {
      if (!pointers.has(event.pointerId)) return;
      pointers.set(event.pointerId, position(event));
      const { x, y } = middle();
      if (press && !press.moved && Math.hypot(x - press.x, y - press.y) < CLICK_SLOP) return;
      if (press) press.moved = true;
      const now = distance();
      if (spread > 0 && now > 0) camera.zoomTo((camera.halfWidth * spread) / now);
      spread = now;
      if (held) camera.hold(held, x, y);
      wake();
    },
    { signal },
  );
  const lift = (event: PointerEvent) => {
    if (!pointers.delete(event.pointerId)) return;
    if (!pointers.size) canvas.style.cursor = "grab";
    regrip();
    const click = press;
    if (pointers.size || !click) return;
    press = null;
    if (click.moved || event.type !== "pointerup") return;
    const place = camera.direction(click.x, click.y);
    if (place) clicked(...skyOf(place), click.x, click.y);
  };
  canvas.addEventListener("pointerup", lift, { signal });
  canvas.addEventListener("pointercancel", lift, { signal });
  /** Ändert die Bildbreite um `step` (Logarithmus), der Punkt unter (x, y) bleibt stehen. */
  const zoomTowards = (step: number, x: number, y: number) => {
    flight = null;
    // Nach einer Pause der Bildschleife zählte sonst die ganze Pause als erster Schritt, der Zoom machte einen Satz.
    if (!zoom) lastStep = Math.max(lastStep, performance.now() - 16);
    const target = (zoom?.target ?? Math.log(camera.halfWidth)) + step;
    zoom = {
      target: Math.max(Math.log(halfWidthOf(MIN_FOV)), Math.min(Math.log(halfWidthOf(260)), target)),
      // Neben der Kugel gibt es keinen Punkt, der stehen bleiben könnte.
      place: camera.direction(x, y),
      x,
      y,
    };
    wake();
  };
  canvas.addEventListener(
    "wheel",
    (event) => {
      event.preventDefault();
      const { x, y } = position(event);
      // Je nach Gerät zählt das Rad in Pixeln, Zeilen oder Seiten.
      const pixels = event.deltaY * (event.deltaMode === 1 ? 32 : event.deltaMode === 2 ? 400 : 1);
      zoomTowards(Math.max(-1, Math.min(1, pixels * 0.0022)), x, y);
    },
    { signal, passive: false },
  );
  let losses = 0;
  canvas.addEventListener(
    "webglcontextlost",
    (event) => {
      event.preventDefault();
      losses += 1;
    },
    { signal },
  );
  canvas.addEventListener(
    "webglcontextrestored",
    () => {
      renderer.forget();
      renderer = new SkyRenderer(canvas, () => wake());
      wake();
      restored();
    },
    { signal },
  );

  return {
    center: () => [camera.ra, camera.dec],
    fov: () => camera.fov,
    toScreen: (ra, dec) => camera.project(vectorOf(ra, dec)),
    toSky(x, y) {
      const place = camera.direction(x, y);
      return place && skyOf(place);
    },
    moveTo(ra, dec) {
      flight = null;
      zoom = null;
      camera.moveTo(ra, dec);
      wake();
    },
    setUp(positionAngle) {
      camera.setUp(positionAngle);
      wake();
    },
    zoomBy: (factor) => zoomTowards(-Math.log(factor), canvas.clientWidth / 2, canvas.clientHeight / 2),
    jump(target) {
      flight = null;
      zoom = null;
      camera.moveTo(target.ra, target.dec);
      camera.zoomTo(halfWidthOf(target.fov));
      wake();
    },
    fly(target, seconds = 1.4) {
      zoom = null;
      const from = camera.forward;
      const to = vectorOf(target.ra, target.dec);
      const normal: Vector = [from[1] * to[2] - from[2] * to[1], from[2] * to[0] - from[0] * to[2], from[0] * to[1] - from[1] * to[0]];
      const sine = Math.hypot(...normal);
      const angle = Math.atan2(sine, dot(from, to));
      // Gleiche oder gegenüberliegende Stelle: Jede Achse senkrecht zum Blick führt hin.
      const axis: Vector = sine < 1e-9 ? camera.top : [normal[0] / sine, normal[1] / sine, normal[2] / sine];
      const [zoomFrom, zoomTo] = [Math.log(camera.halfWidth), Math.log(halfWidthOf(target.fov))];
      const overview = Math.log(Math.min(1, Math.sin(Math.min(angle, Math.PI / 2)) * 0.8 + 1e-6));
      flight = {
        from,
        axis,
        angle,
        zoomFrom,
        zoomTo,
        lift: Math.max(0, overview - Math.max(zoomFrom, zoomTo)),
        start: performance.now(),
        duration: Math.max(1, seconds * 1000),
        target,
      };
      wake();
    },
    moving: () => flight !== null || zoom !== null,
    step(now) {
      const elapsed = Math.min(100, now - lastStep);
      lastStep = now;
      if (flight) {
        const t = Math.min(1, Math.max(0, (now - flight.start) / flight.duration));
        const eased = t * t * t * (t * (6 * t - 15) + 10);
        if (t >= 1) {
          camera.moveTo(flight.target.ra, flight.target.dec);
          camera.zoomTo(halfWidthOf(flight.target.fov));
          flight = null;
          return;
        }
        const { from, axis, angle } = flight;
        const [cos, sin] = [Math.cos(angle * eased), Math.sin(angle * eased)];
        const side: Vector = [axis[1] * from[2] - axis[2] * from[1], axis[2] * from[0] - axis[0] * from[2], axis[0] * from[1] - axis[1] * from[0]];
        camera.moveTo(...skyOf([from[0] * cos + side[0] * sin, from[1] * cos + side[1] * sin, from[2] * cos + side[2] * sin]));
        camera.zoomTo(Math.exp(flight.zoomFrom + (flight.zoomTo - flight.zoomFrom) * eased + flight.lift * 4 * eased * (1 - eased)));
      } else if (zoom) {
        const current = Math.log(camera.halfWidth);
        const rest = zoom.target - current;
        const done = Math.abs(rest) < 1e-4;
        camera.zoomTo(Math.exp(done ? zoom.target : current + rest * (1 - Math.exp(-elapsed / 70))));
        if (zoom.place && fovOf(camera.halfWidth) < 175) camera.hold(zoom.place, zoom.x, zoom.y);
        // Am Anschlag ändert sich nichts mehr.
        if (done || Math.abs(Math.log(camera.halfWidth) - current) < 1e-9) zoom = null;
      }
    },
    render: (now) => renderer.draw(camera, devicePixelRatio, now),
    releaseHiddenTiles: () => renderer.releaseHiddenTiles(camera, devicePixelRatio),
    async loadData() {
      const missing: Missing[] = [];
      const target = renderer;
      const attempt = async (what: string, work: () => Promise<void>) => {
        try {
          await work();
        } catch (error) {
          missing.push({ what, reason: error instanceof Error ? error.message : String(error) });
          console.error(`${what}:`, error);
        }
      };
      await Promise.all([
        attempt("Milchstraße", () =>
          // Hat der Grafiktreiber schon zweimal alles verworfen, ist sein Speicher wohl zu klein für das große Bild.
          largestMilkyWay(losses > 1 ? 4096 : target.maxTextureSize, async (query) => {
            const image = await picture(`${DATA}/milchstrasse-8k.jpg${query}`);
            try {
              target.setMilkyWay(image);
            } finally {
              image.close();
            }
          }),
        ),
        attempt("Sterne", async () => {
          const response = await fetch(`${DATA}/sterne.bin`);
          if (!response.ok) throw new Error(`${response.status} ${await response.text()}`);
          target.setStars(parseStars(await response.arrayBuffer()));
        }),
      ]);
      return missing;
    },
    fetchPhoto,
    async addPhoto(name, source, wcs, area, style) {
      const image = typeof source === "string" ? await fetchPhoto(source) : source;
      renderer.addPhoto(name, image, wcs, area, style);
      image.close();
    },
    removePhoto: (name) => renderer.removePhoto(name),
    stylePhoto: (name, style) => renderer.stylePhoto(name, style),
    onWake(handler) {
      wake = handler;
    },
    onClick(handler) {
      clicked = handler;
    },
    onRestored(handler) {
      restored = handler;
    },
    close() {
      stopListening.abort();
      observer.disconnect();
      renderer.close();
      canvas.remove();
    },
  };
}
