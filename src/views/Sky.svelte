<script lang="ts">
  // Observatorium: frei drehbare Himmelskugel mit den Hauptbildern aller Projekte an ihrer echten Stelle.
  // Der Renderer (lib/sky/engine.ts) zeichnet Himmel und Fotos, diese Komponente legt Rahmen, Namen und Sternbilder auf
  // eine eigene Fläche darüber. Beide laufen in einer Bildschleife und zeigen so immer denselben Augenblick.

  import { onMount, untrack } from "svelte";
  import {
    constellationFigures,
    downloadSkyData,
    planHorizon,
    planPlace,
    prepareSkyImage,
    previewUrl,
    skyImageUrl,
    skyField,
    skyPhotos,
    skySearch,
    skyStatus,
    type SearchHit,
    type SkyLevel,
    type SkyPhoto,
    type SkyStatus,
  } from "../lib/api";
  import ObjectPanel from "../components/ObjectPanel.svelte";
  import Ausschnitt from "../components/planung/Ausschnitt.svelte";
  import Zeitregler from "../components/planung/Zeitregler.svelte";
  import { app, title } from "../lib/app.svelte";
  import { dialogOpen } from "../lib/dialog";
  import { duration, integer, longDate, megabytes } from "../lib/format";
  import { drawPlacements, loadLabelFonts, measureLabel } from "../lib/labels/draw";
  import { type DrawnLabel, type Frame, labelAt, type LabelItem, type TextSize, placeLabels as placeObjects } from "../lib/labels/engine";
  import { type LabelText, objectText, type Prepared, starText } from "../lib/labels/prepare";
  import { labelSettings } from "../lib/labels/settings.svelte";
  import { drawHorizon, drawPlan, handlePoint, levelAngle, type SkyCanvas } from "../lib/planung/himmel";
  import { frameAt, toHorizontal, toSky, type HorizonFrame } from "../lib/planung/horizont";
  import { plan } from "../lib/planung/planung.svelte";
  import { dragged, insidePlan, positionAngle, type FramePlan } from "../lib/planung/rahmen";
  import type { PlaceDetail } from "../lib/planung/types";
  import { FrameLoop } from "../lib/sky/bildschleife";
  import { missingText, Retry, type Missing } from "../lib/sky/nachladen";
  import { createSky, type SkyEngine, type View } from "../lib/sky/engine";
  import { changeLook, MIN_OPACITY, PLAIN, readLooks, styleOf, writeLooks, type PhotoLook } from "../lib/sky/fotostil";
  import {
    chooseFull,
    frameOpacity,
    greatCircle,
    matchRank,
    photosAt,
    placeLabels,
    type LabelRequest,
    type LevelInput,
  } from "../lib/sky/observatory";
  import { center as centerOf, fieldDeg, footprint, separationDeg, type Sky, type Wcs } from "../lib/sky/wcs";
  import { actionOf, typing } from "../lib/tasten";
  import { scopes } from "../lib/teleskope.svelte";
  import type { Project } from "../lib/types";

  let { active }: { active: boolean } = $props();

  interface Box {
    left: number;
    top: number;
    right: number;
    bottom: number;
  }

  /** Ein Foto am Himmel samt Ladezustand. Wird nur in der Bildschleife gelesen, deshalb kein `$state`. */
  interface Photo {
    data: SkyPhoto;
    wcs: Wcs;
    small: SkyLevel;
    full: SkyLevel;
    center: Sky;
    /** Halbe Diagonale in Grad, zum schnellen Aussortieren */
    radius: number;
    outline: Sky[];
    /** Bildfeld in Quadratgrad: Kleinere Fotos liegen über größeren. */
    area: number;
    /** Ebene im Renderer, die gerade zu sehen ist, `null` solange nichts geladen ist */
    layer: string | null;
    level: "klein" | "lädt" | "voll" | "zurück" | "fehlt";
    /** Rahmen am Bildschirm im letzten Bild, `null` außerhalb */
    screen: Box | null;
    /** Ersetzt oder entfernt: Laufende Ladevorgänge blenden dann nichts mehr ein. */
    stale: boolean;
  }

  interface Figure {
    german: string;
    center: Sky;
    radius: number;
    paths: Sky[][];
    labels: Sky[];
  }

  type Hit = { kind: "foto"; photo: Photo; label: string; detail: string } | { kind: "himmel"; hit: SearchHit };

  const VIEW_KEY = "himmel-ansicht";
  const SETTINGS_KEY = "himmel";
  const LOOKS_KEY = "himmel-fotos";
  const START: View = { ra: 305, dec: 40, fov: 70 };
  const SMALL_PARALLEL = 4;
  /** So lange nach dem Verstecken gibt der Himmel frei, was die Rückkehr nicht verzögert */
  const RELEASE_FULL_MS = 10_000;
  const RELEASE_TILES_MS = 180_000;
  const GOLD = "210, 174, 109";
  const CREAM = "236, 230, 218";

  let host: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let engine: SkyEngine | null = null;
  let photos: Photo[] = [];
  let figures: Figure[] = [];
  let lastSignature = "";
  /** Rahmen und Namen neu zeichnen. Nur über `redraw` setzen, sonst schläft die Bildschleife weiter. */
  let dirty = true;
  const loop = new FrameLoop(frame);
  /** Volle Auflösung wird erst geladen, wenn der Ausschnitt kurz stillsteht: Ein großes Bild an die Grafikkarte zu
   *  geben, ruckelt sonst mitten in der Bewegung. */
  let lastMove = 0;
  let levelsDirty = true;
  let lastViewSave = 0;
  let lastRevision = -1;
  let destroyed = false;
  /** Kurzes Aufleuchten eines Rahmens oder Ziels nach der Suche */
  let highlight: { key: number | null; sky: Sky | null; label: string; until: number } | null = null;
  /** Zuletzt gewählte Fotos für volle Auflösung */
  let wantedFull = new Set<number>();
  /** Volle Auflösungen laden nacheinander: Jede braucht beim Dekodieren kurz bis zu 1 GB Arbeitsspeicher. */
  let upgrades: Promise<void> = Promise.resolve();
  let projectsById = new Map<number, Project>();
  const textWidths = new Map<string, number>();
  /** Läuft gerade ein Abgleich, wartet „Am Himmel zeigen“ auf ihn. */
  let reconciled: Promise<void> = Promise.resolve();
  let hideTimer: ReturnType<typeof setTimeout> | undefined;
  let tileTimer: ReturnType<typeof setTimeout> | undefined;

  let phase = $state<"laden" | "bereit" | "fehler">("laden");
  let problem = $state<string | null>(null);
  let loaded = $state(0);
  let total = $state(0);
  let failed = $state(0);
  let status = $state.raw<SkyStatus | null>(null);
  /** Milchstraße oder Sterne, die sich nicht zeigen lassen */
  let missing = $state.raw<Missing[]>([]);
  const dataRetry = new Retry();
  /** Für diese Dateien hat der Himmel das Öffnen schon versucht, noch einmal hilft erst nach neuem Laden. */
  let opened = false;
  /** Dateien, die da sind und sich nicht öffnen lassen, rechnet die App einmal von selbst nach. */
  let checked = false;
  let dataTurn = 0;
  let lastData = 0;
  let looks = $state.raw(readLooks(localStorage.getItem(LOOKS_KEY)));
  /** Ausgeblendete Fotos blass zeigen, um sie zurückzuholen */
  let showHidden = $state(false);
  const hiddenCount = $derived(app.projects.filter((project) => looks.get(project.id)?.hidden).length);
  let credit = $state("");
  /** Horizont, Sichtfenster und Zeitregler. Wird nicht gemerkt: Der Himmel öffnet sich immer mit Norden oben. */
  let showHorizon = $state(false);
  let time = $state(0);
  /** Lage des Horizonts in der Mitte der Nacht, daraus folgt jede andere Uhrzeit. */
  let baseFrame: HorizonFrame | null = null;
  let horizon: HorizonFrame | null = null;
  let spot = $state.raw<PlaceDetail | null>(null);
  let lastUp = 0;
  let horizonTurn = 0;
  /** Gerade eingeschaltet: Der Blick soll den Horizont auch zeigen. */
  let lookForHorizon = false;
  /** Was die Maus gerade mit dem Rahmen tut */
  let grip: ({ kind: "ziehen"; from: Sky } | { kind: "drehen" }) & { before: FramePlan } | null = null;
  let over = $state<"rahmen" | "griff" | null>(null);
  let showFrames = $state(true);
  let showFigures = $state(false);
  /** Objektnamen aus dem Katalog, nur unter 30° Bildfeld. */
  let showObjects = $state(false);
  /** Objekte und Sterne der letzten Feldabfrage. Lage und Größe trägt jedes Bild neu ein. */
  let objectItems: Prepared[] = [];
  let objectFieldKey = "";
  let previousObjects = new Map<string, number>();
  const objectSizes = new Map<string, TextSize>();
  /** Über diesem Bildfeld keine Objektnamen, darunter blenden sie auf 6° Breite ein. */
  const OBJECT_FOV = 30;
  /** Namen, wie sie im letzten Bild standen, `null` ohne. Nur was zu sehen ist, lässt sich anklicken. */
  let drawnNames: { entries: DrawnLabel[]; frame: Frame } | null = null;
  /** Über einem Foto gilt nur die Markierung selbst, sonst käme man unter großen Objekten nicht mehr an seine Karte. */
  const REACH_ON_PHOTO = 12;
  /** Angeklicktes Objekt oder Stern, nie zugleich mit `popup` oder `choice` */
  let panel = $state.raw<Prepared | null>(null);
  /** Die Maus steht über einem Namen, der sich anklicken lässt. */
  let pointing = $state(false);
  let popup = $state.raw<{ photo: Photo; x: number; y: number } | null>(null);
  let choice = $state.raw<{ photos: Photo[]; x: number; y: number } | null>(null);
  let query = $state("");
  let hits = $state.raw<Hit[]>([]);
  let selected = $state(0);
  let searchTimer: ReturnType<typeof setTimeout> | undefined;

  loadSettings();

  onMount(() => {
    if (showObjects) prepareFonts();
    void start();
    const statusTimer = setInterval(() => void refreshStatus(), 15_000);
    return () => {
      destroyed = true;
      clearInterval(statusTimer);
      clearTimeout(hideTimer);
      clearTimeout(tileTimer);
      loop.stop();
      saveView(true);
      engine?.close();
    };
  });

  // Andere Bildschirmskalierung, etwa auf einem zweiten Monitor. Die Abfrage gilt nur für den Wert, mit dem sie entstand.
  $effect(() => {
    let scale: MediaQueryList;
    const watch = () => {
      scale = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
      scale.addEventListener("change", changed, { once: true });
    };
    const changed = () => {
      redraw();
      watch();
    };
    watch();
    return () => scale.removeEventListener("change", changed);
  });

  // Milchstraße und Sterne sind gerade fertig geladen worden.
  $effect(() => {
    const revision = app.skyDataRevision;
    if (revision !== lastData) untrack(() => void loadData().then(refreshStatus));
  });

  // Nach jedem Einlesen: neue oder geänderte Hauptbilder einblenden, verschwundene entfernen.
  $effect(() => {
    const revision = app.revision;
    if (phase !== "bereit") return;
    untrack(() => {
      if (revision !== lastRevision) void reconcile();
    });
  });

  // „Am Himmel zeigen“ von der Projektseite. Ein Einlesen kann gerade neue Fotos bringen (etwa nach dem Plate
  // Solving), deshalb erst den Abgleich abwarten.
  $effect(() => {
    const target = app.skyTarget;
    if (!target || phase !== "bereit") return;
    untrack(() => {
      app.skyTarget = null;
      if (!("projectId" in target)) {
        flyToPlace(target);
        return;
      }
      void (async () => {
        await (app.revision !== lastRevision ? reconcile() : reconciled);
        const photo = photos.find((one) => one.data.projectId === target.projectId);
        if (photo) {
          flyToPhoto(photo);
        } else {
          app.say("Dieses Projekt hat kein Bild mit Himmelskoordinaten. Auf der Projektseite lassen sie sich bestimmen.");
        }
      })();
    });
  });

  $effect(() => {
    if (app.framing) panel = null;
    redraw();
  });

  // Andere Nacht, anderer Standort oder neue Angaben dazu: Horizont neu holen.
  $effect(() => {
    const tonight = plan.tonight;
    if (!active || !showHorizon || !tonight) return;
    untrack(() => void loadHorizon());
  });

  // Ohne Rahmen oder im versteckten Himmel hält die Maus nichts mehr fest.
  $effect(() => {
    if (active && app.framing) return;
    grip = null;
    over = null;
  });

  $effect(() => {
    projectsById = new Map(app.projects.map((project) => [project.id, project]));
    redraw();
  });

  // Versteckt behält der Himmel seine Ebenen, damit die Rückkehr sofort geht, zeichnet aber kein Bild mehr. Volle
  // Auflösungen geben nach kurzer Zeit den Grafikspeicher frei, Kacheln außerhalb des Ausschnitts nach einigen Minuten.
  $effect(() => {
    clearTimeout(hideTimer);
    clearTimeout(tileTimer);
    if (active) {
      dirty = true;
      loop.start();
      untrack(() => void refreshStatus());
    } else {
      loop.stop();
      hideTimer = setTimeout(releaseFull, RELEASE_FULL_MS);
      tileTimer = setTimeout(() => engine?.releaseHiddenTiles(), RELEASE_TILES_MS);
    }
  });

  function redraw() {
    dirty = true;
    loop.wake();
  }

  async function start() {
    const started = performance.now();
    try {
      engine = createSky(host, startView());
    } catch (error) {
      phase = "fehler";
      problem = `Der Himmel lässt sich nicht anzeigen: ${String(error)}`;
      return;
    }
    engine.onClick(clicked);
    engine.onRestored(() => void rebuild());
    engine.onWake(() => loop.wake());
    loop.wake();
    void loadData();
    void refreshStatus();
    void loadFigures();

    lastRevision = app.revision;
    photos = toPhotos((await app.attempt(skyPhotos)) ?? []);
    total = photos.length;
    await showInOrder(photos);
    host.dataset.fotosMs = String(Math.round(performance.now() - started));
    host.dataset.fotos = String(loaded);
    if (failed) app.say(`${failed} von ${total} Fotos ließen sich nicht einblenden.`);
    phase = "bereit";
    redraw();
  }

  async function loadData() {
    lastData = app.skyDataRevision;
    // Verwirft der Grafiktreiber alles, läuft ein zweites Laden an, während das erste noch scheitert.
    const mine = ++dataTurn;
    const ready = (await app.attempt(skyStatus))?.dataReady ?? false;
    const result = (await engine?.loadData()) ?? [];
    if (mine !== dataTurn) return;
    missing = result;
    opened = ready;
    if (missing.length && ready && !checked) {
      checked = true;
      void download(true);
    }
    host.dataset.daten = missing.length ? "fehlt" : "da";
    redraw();
  }

  /** Der Grafiktreiber hat alles verworfen: Daten und Fotos kommen neu. */
  async function rebuild() {
    for (const photo of photos) {
      photo.layer = null;
      photo.level = "klein";
    }
    loaded = 0;
    void loadData();
    await showInOrder(photos);
  }

  const lookOf = (photo: Photo): PhotoLook => looks.get(photo.data.projectId) ?? PLAIN;
  const shown = (photo: Photo) => showHidden || !lookOf(photo).hidden;

  function restyle() {
    for (const photo of photos) if (photo.layer) engine?.stylePhoto(photo.layer, styleOf(lookOf(photo), showHidden));
    redraw();
  }

  function setLook(photo: Photo, change: Partial<PhotoLook>) {
    looks = changeLook(looks, photo.data.projectId, change);
    localStorage.setItem(LOOKS_KEY, writeLooks(looks));
    if (!looks.values().some((look) => look.hidden)) showHidden = false;
    if (change.hidden) closePopup();
    restyle();
  }

  function toggleHidden() {
    showHidden = !showHidden;
    closePopup();
    restyle();
  }

  /** Blendet eine Stufe ein, immer mit den gemerkten Einstellungen des Fotos. */
  async function addLayer(photo: Photo, name: string, size: number, image?: ImageBitmap) {
    await engine!.addPhoto(name, image ?? skyImageUrl(photo.data, size), photo.wcs, photo.area, styleOf(lookOf(photo), showHidden));
    // Der Regler kann sich während des Ladens bewegt haben.
    engine!.stylePhoto(name, styleOf(lookOf(photo), showHidden));
  }

  function startView(): View {
    const wanted = app.skyTarget;
    if (wanted && !("projectId" in wanted)) return wanted;
    const target = wanted && app.projects.find((project) => project.id === wanted.projectId);
    if (target?.center) return { ra: target.center[0], dec: target.center[1], fov: 12 };
    try {
      const stored = JSON.parse(localStorage.getItem(VIEW_KEY) ?? "null") as View | null;
      if (stored && [stored.ra, stored.dec, stored.fov].every(Number.isFinite)) return stored;
    } catch {
      // Kaputter Eintrag: Standardansicht
    }
    return START;
  }

  function saveView(force = false) {
    if (!engine || (!force && performance.now() - lastViewSave < 2000)) return;
    lastViewSave = performance.now();
    const [ra, dec] = engine.center();
    localStorage.setItem(VIEW_KEY, JSON.stringify({ ra, dec, fov: engine.fov() }));
  }

  function loadSettings() {
    try {
      const stored = JSON.parse(localStorage.getItem(SETTINGS_KEY) ?? "null") as {
        frames?: boolean;
        figures?: boolean;
        objects?: boolean;
      } | null;
      showFrames = stored?.frames ?? true;
      showFigures = stored?.figures ?? false;
      showObjects = stored?.objects ?? false;
    } catch {
      // Standard
    }
  }

  function toggle(which: "frames" | "figures" | "objects") {
    if (which === "frames") showFrames = !showFrames;
    else if (which === "figures") showFigures = !showFigures;
    else {
      showObjects = !showObjects;
      objectFieldKey = "";
      if (showObjects) {
        prepareFonts();
      } else {
        panel = null;
        drawnNames = null;
      }
    }
    localStorage.setItem(
      SETTINGS_KEY,
      JSON.stringify({ frames: showFrames, figures: showFigures, objects: showObjects }),
    );
    redraw();
  }

  function flyToPlace(target: { ra: number; dec: number; fov: number; label: string }) {
    engine?.fly(target);
    highlight = target.label ? { key: null, sky: [target.ra, target.dec], label: target.label, until: performance.now() + 4500 } : null;
    panel = null;
    closePopup();
  }

  // Horizont und Zeitregler

  async function toggleHorizon() {
    showHorizon = !showHorizon;
    redraw();
    // Beim nächsten Einschalten kann es eine andere Nacht oder ein anderer Standort sein.
    horizon = null;
    lookForHorizon = showHorizon;
    if (!showHorizon) return;
    if (!plan.tonight) await plan.load();
    if (!plan.tonight) {
      showHorizon = false;
      app.say(plan.problem ?? "Der Horizont lässt sich gerade nicht berechnen.");
    }
  }

  async function loadHorizon() {
    const tonight = plan.tonight;
    if (!tonight) return;
    const turn = ++horizonTurn;
    const { night } = tonight;
    const middle = Math.round((night.fromMs + night.toMs) / 2);
    const result = await app.attempt(() => Promise.all([planHorizon(tonight.place.id, middle), planPlace(tonight.place.id)]));
    if (turn !== horizonTurn || !result || destroyed || !showHorizon) return;
    [baseFrame, spot] = result;
    const now = Date.now();
    const keep = time >= tonight.fromMs && time <= tonight.toMs;
    if (!keep) time = now > tonight.fromMs && now < tonight.toMs ? now : night.fromMs;
    horizon = frameAt(baseFrame, time);
    lookUp();
    redraw();
  }

  /**
   * Zoomt so weit hinaus, dass der Horizont ins Bild kommt, und behält dabei die Richtung. Liegt die Stelle gerade unter
   * dem Boden, geht der Blick zur Mitte des bekannten Himmels, ohne Aufnahmen nach Süden.
   */
  function lookUp() {
    if (!lookForHorizon || !engine || !horizon || app.framing) return;
    lookForHorizon = false;
    const { altitude, azimuth } = toHorizontal(horizon, engine.center());
    const seen = spot?.sectors.flatMap((sector, index) => (sector ? [(index + 0.5) * 10 * (Math.PI / 180)] : [])) ?? [];
    const toward = seen.length
      ? Math.atan2(seen.reduce((sum, one) => sum + Math.sin(one), 0), seen.reduce((sum, one) => sum + Math.cos(one), 0)) * (180 / Math.PI)
      : 180;
    // So tief, dass die Horizontlinie samt Himmelsrichtungen über dem Zeitregler steht.
    const [ra, dec] = toSky(horizon, altitude > 0 ? azimuth : toward, 16);
    engine.fly({ ra, dec, fov: 110 });
  }

  /** Neue Uhrzeit: Der Blick bleibt in derselben Richtung, der Himmel zieht darüber. Beim Planen bleibt das Ziel stehen. */
  function setTime(unixMs: number) {
    if (!baseFrame || !engine) return;
    const before = horizon;
    time = unixMs;
    horizon = frameAt(baseFrame, unixMs);
    if (before && !app.framing) {
      const { azimuth, altitude } = toHorizontal(before, engine.center());
      engine.moveTo(...toSky(horizon, azimuth, altitude));
    }
    redraw();
  }

  /** Mit Horizont steht der Zenit oben, sonst Norden. */
  function keepLevel(center: Sky) {
    const wanted = showHorizon && horizon && !app.framing ? levelAngle(center, horizon) : 0;
    if (wanted === null || Math.abs(wanted - lastUp) < 0.01) return;
    lastUp = wanted;
    engine!.setUp(wanted);
    // Für das Prüfskript: Wie weit der Zenit von „genau oben“ abweicht, in Grad
    const ahead = horizon && engine!.toScreen(...toSky(horizon, toHorizontal(horizon, center).azimuth, toHorizontal(horizon, center).altitude + 2));
    const middle = engine!.toScreen(...center);
    host.dataset.schief = ahead && middle ? String(Math.round(Math.atan2(ahead[0] - middle[0], middle[1] - ahead[1]) * (1800 / Math.PI)) / 10) : "";
  }

  // Bildausschnitt

  function startFraming() {
    if (!engine) return;
    if (app.framing) {
      app.framing = null;
      return;
    }
    const center = engine.center();
    const frame: FramePlan = { center, rotation: 0, columns: 1, rows: 1, overlap: 0.15, scope: scopes.active.id };
    app.framing = { wishId: null, objectId: null, title: "Eigene Stelle", code: null, plan: frame };
    if (engine.fov() > 25) engine.fly({ ra: center[0], dec: center[1], fov: 10 });
  }

  function centerFraming() {
    const framing = app.framing;
    if (framing) engine?.moveTo(...framing.plan.center);
  }

  const changePlan = (changes: Partial<FramePlan>) => {
    if (app.framing) app.framing = { ...app.framing, plan: { ...app.framing.plan, ...changes } };
  };

  function mouseAt(event: MouseEvent): { x: number; y: number; sky: Sky | null } {
    const box = host.getBoundingClientRect();
    const [x, y] = [event.clientX - box.left, event.clientY - box.top];
    return { x, y, sky: engine?.toSky(x, y) ?? null };
  }

  function hit(event: MouseEvent): "rahmen" | "griff" | null {
    const framing = app.framing;
    if (!framing || !engine) return null;
    const { x, y, sky } = mouseAt(event);
    const point = handlePoint(engine, framing.plan, scopes.ofPlan(framing.plan).field)?.handle;
    if (point && Math.hypot(point[0] - x, point[1] - y) < 16) return "griff";
    return sky && insidePlan(framing.plan, scopes.ofPlan(framing.plan).field, sky) ? "rahmen" : null;
  }

  /** Vor dem Renderer: Was den Rahmen trifft, bewegt ihn und nicht den Himmel. */
  function grab(event: MouseEvent) {
    pointing = false;
    const what = event.button === 0 ? hit(event) : null;
    const { sky } = mouseAt(event);
    if (!what || !sky || !app.framing) return;
    event.stopPropagation();
    event.preventDefault();
    const before = app.framing.plan;
    grip = what === "griff" ? { kind: "drehen", before } : { kind: "ziehen", from: sky, before };
    redraw();
  }

  function dragFrame(event: MouseEvent) {
    if (!app.framing || !active) return;
    // Außerhalb des Fensters losgelassen: Davon erfährt die Seite erst, wenn die Maus zurückkommt.
    if (grip && !(event.buttons & 1)) release();
    if (!grip) {
      if (event.target instanceof Node && host.contains(event.target)) over = event.buttons ? null : hit(event);
      return;
    }
    const { sky } = mouseAt(event);
    if (!sky) return;
    if (grip.kind === "ziehen") {
      changePlan({ center: dragged(grip.before.center, grip.from, sky) });
      return;
    }
    const angle = positionAngle(app.framing.plan.center, sky);
    // Rastet an den vier Hauptrichtungen ein.
    const nearest = Math.round(angle / 90) * 90;
    changePlan({ rotation: (Math.abs(angle - nearest) < 2 ? nearest : angle) % 360 });
  }

  function release() {
    if (!grip) return;
    grip = null;
    redraw();
  }

  /** Vor den Schriften gemessene Namen wären zu schmal oder zu breit, auch zum Anklicken. */
  function prepareFonts() {
    void loadLabelFonts().then(() => {
      objectSizes.clear();
      redraw();
    });
  }

  /** Feldabfrage für den Ausschnitt, nur nach Stillstand: Sie dauert einige Millisekunden. */
  async function refreshObjects(ra: number, dec: number, fov: number, width: number, height: number) {
    if (!showObjects || fov > OBJECT_FOV) return;
    // Etwas größer als die Ansicht, damit Namen beim Verschieben nicht sofort fehlen.
    const key = `${ra.toFixed(4)} ${dec.toFixed(4)} ${fov.toFixed(4)} ${width} ${height}`;
    if (key === objectFieldKey) return;
    objectFieldKey = key;
    const field = await skyField(ra, dec, Math.min(OBJECT_FOV, fov * 1.4), width * 1.4, height * 1.4).catch(() => null);
    if (key !== objectFieldKey) return;
    const item = (text: LabelText): Prepared => ({ ...text, x: 0, y: 0, size: null, shapes: [], contour: false });
    objectItems = field ? [...field.objects.map(objectText), ...field.stars.map(starText)].map(item) : [];
    redraw();
  }

  /** Namen aus dem Katalog an ihrer Stelle am Bildschirm, ohne Fotonamen zu überdecken. */
  function drawObjects(context: CanvasRenderingContext2D, fov: number, width: number, height: number, taken: Box[]) {
    drawnNames = null;
    if (!showObjects || !objectItems.length || fov > OBJECT_FOV || !engine) return;
    const alpha = Math.min(1, (OBJECT_FOV - fov) / 6);
    const degPerPixel = fov / width;
    // Der Boden unter dem Horizont deckt alles zu.
    const ground = showHorizon ? horizon : null;
    const items: Prepared[] = [];
    for (const item of objectItems) {
      const { source } = item;
      const { ra, dec } = "object" in source ? source.object : source.star;
      const point = engine.toScreen(ra, dec);
      if (!point || (ground && toHorizontal(ground, [ra, dec]).altitude < 0)) continue;
      item.x = point[0];
      item.y = point[1];
      if ("object" in source && source.object.sizeArcmin) item.size = source.object.sizeArcmin[0] / 60 / degPerPixel;
      items.push(item);
    }
    const frame: Frame = { zoom: 1, x: 0, y: 0, width, height, imageWidth: width, imageHeight: height, degPerPixel };
    const measure = (item: LabelItem, prominent: boolean) => {
      const key = `${item.id}|${prominent}`;
      let size = objectSizes.get(key);
      if (!size) {
        size = measureLabel(item, prominent);
        objectSizes.set(key, size);
      }
      return size;
    };
    const { placements } = placeObjects(items, frame, previousObjects, new Set(labelSettings.hidden), measure);
    // Oben liegen Suche und Schalter; dazu höchstens 16 Namen, die Fotos sollen im Vordergrund bleiben.
    const blocked = [...taken, { left: 0, top: 0, right: width, bottom: 64 }];
    const free = placements
      .filter(({ box }) =>
        blocked.every((other) => box[2] <= other.left || box[0] >= other.right || box[3] <= other.top || box[1] >= other.bottom),
      )
      .slice(0, 16);
    previousObjects = new Map(free.map((placement) => [placement.item.id, placement.anchor]));
    const entries = free.map((placement): DrawnLabel => {
      const { sx, sy, box } = placement;
      return { placement, offset: [box[0] - sx, box[1] - sy, box[2] - sx, box[3] - sy], alpha };
    });
    drawPlacements(context, frame, entries);
    drawnNames = { entries, frame };
  }

  /** Für Prüfskripte: wo Markierungen und Schrift gerade stehen. */
  function publishNames() {
    const middle = (from: number, to: number) => Math.round((from + to) / 2);
    host.dataset.namen = JSON.stringify(
      (drawnNames?.entries ?? []).map(({ placement: { item, sx, sy, box } }) => ({
        name: item.name, x: Math.round(sx), y: Math.round(sy), tx: middle(box[0], box[2]), ty: middle(box[1], box[3]),
      })),
    );
  }

  const photosHere = (ra: number, dec: number) => photosAt(photos.filter((photo) => photo.layer && shown(photo)), ra, dec);

  /** Name oder Markierung unter einem Punkt des Himmelsfensters. */
  function nameAt(x: number, y: number, sky: Sky | null): Prepared | null {
    if (!drawnNames) return null;
    // Schrift kann unter den Horizont ragen, dort deckt der Boden sie zu.
    if (sky && showHorizon && horizon && toHorizontal(horizon, sky).altitude < 0) return null;
    const { entries, frame } = drawnNames;
    let found = labelAt(entries, frame, x, y);
    if (found && sky && photosHere(...sky).length) found = labelAt(entries, frame, x, y, REACH_ON_PHOTO);
    return found as Prepared | null;
  }

  function hover(event: PointerEvent) {
    if (event.buttons || app.framing || !drawnNames) {
      pointing = false;
      return;
    }
    const { x, y, sky } = mouseAt(event);
    pointing = nameAt(x, y, sky) !== null;
  }

  function toPhotos(list: SkyPhoto[]): Photo[] {
    return list.map(toPhoto).filter((photo) => photo !== null);
  }

  function toPhoto(data: SkyPhoto): Photo | null {
    const [small, full] = [data.levels[0], data.levels.at(-1)];
    if (!small || !full) return null;
    const [width, height] = fieldDeg(data.wcs);
    return {
      data,
      wcs: data.wcs,
      small,
      full,
      center: centerOf(data.wcs),
      radius: Math.hypot(width, height) / 2,
      outline: footprint(data.wcs, 4),
      area: width * height,
      layer: null,
      level: "klein",
      screen: null,
      stale: false,
    };
  }

  function sameWcs(a: Wcs, b: Wcs): boolean {
    return (
      a.width === b.width &&
      a.height === b.height &&
      [...a.crval, ...a.crpix, ...a.cd.flat()].every((value, index) => value === [...b.crval, ...b.crpix, ...b.cd.flat()][index])
    );
  }

  /** Eigener Name je Fassung eines Fotos: Ein ersetztes Hauptbild kann nie die Ebene des neuen treffen. */
  const layerName = (photo: Photo, full: boolean) =>
    `foto-${photo.data.projectId}-${photo.data.imageId}-${photo.data.version}${full ? "-voll" : ""}`;

  /**
   * Blendet Fotos ein. Vorschauen entstehen und entpacken sich zu mehreren, eingeblendet wird der Größe nach,
   * damit nichts Großes über schon Sichtbarem auftaucht. Die Reihenfolge stellt `addPhoto` ohnehin sicher.
   */
  async function showInOrder(list: Photo[]) {
    const sorted = list.toSorted((a, b) => b.area - a.area);
    const prepared: Promise<ImageBitmap | { problem: unknown }>[] = [];
    const prepare = (index: number) => {
      const photo = sorted[index];
      if (!photo || prepared[index]) return;
      const { data, small } = photo;
      prepared[index] = prepareSkyImage(data.imageId, data.version, small.size)
        .then(() => engine!.fetchPhoto(skyImageUrl(data, small.size)))
        .catch((problem: unknown) => ({ problem }));
    };
    const discard = (image: ImageBitmap | { problem: unknown }) => {
      if (image instanceof ImageBitmap) image.close();
    };
    for (const [index, photo] of sorted.entries()) {
      if (destroyed) {
        for (const waiting of prepared.slice(index)) void waiting.then(discard);
        return;
      }
      for (let ahead = index; ahead < index + SMALL_PARALLEL; ahead++) prepare(ahead);
      const image = await prepared[index]!;
      if (photo.stale || !engine) {
        discard(image);
        continue;
      }
      try {
        if (!(image instanceof ImageBitmap)) throw image.problem;
        const name = layerName(photo, false);
        await addLayer(photo, name, photo.small.size, image);
        if (photo.stale) {
          engine.removePhoto(name);
          continue;
        }
        photo.layer = name;
        loaded += 1;
      } catch (error) {
        failed += 1;
        console.error(`Foto ${photo.data.projectId}:`, error);
      }
      redraw();
    }
  }

  /**
   * Lädt die volle Auflösung und entfernt danach die kleine Stufe, damit kein Loch entsteht. Läuft nacheinander
   * (`upgrades`) und prüft nach jedem Warten, ob das Foto noch gewünscht und noch aktuell ist.
   */
  async function upgrade(photo: Photo) {
    const key = photo.data.projectId;
    const stillWanted = () => !photo.stale && !destroyed && wantedFull.has(key) && engine !== null;
    if (!stillWanted()) {
      if (photo.level === "lädt") photo.level = "klein";
      return;
    }
    try {
      await prepareSkyImage(photo.data.imageId, photo.data.version, photo.full.size);
      if (!stillWanted()) {
        if (photo.level === "lädt") photo.level = "klein";
        return;
      }
      const name = layerName(photo, true);
      await addLayer(photo, name, photo.full.size);
      if (photo.stale) {
        engine!.removePhoto(name);
        return;
      }
      if (photo.layer) engine!.removePhoto(photo.layer);
      photo.layer = name;
      photo.level = "voll";
      // Der Himmel wurde während des Ladens versteckt, `releaseFull` ist schon vorbei.
      if (!active && !wantedFull.has(key)) void downgrade(photo);
    } catch (error) {
      // Etwa, weil das Laufwerk mit dem Original fehlt: Die kleine Stufe bleibt, bis zum nächsten Einlesen kein Versuch.
      photo.level = "fehlt";
      console.error(`Volle Auflösung für ${photo.data.projectId}:`, error);
    }
    // Während des Ladens kann sich der Ausschnitt geändert haben: Stufen danach neu prüfen.
    redraw();
  }

  async function downgrade(photo: Photo) {
    photo.level = "zurück";
    try {
      const name = layerName(photo, false);
      await addLayer(photo, name, photo.small.size);
      if (photo.stale) {
        engine!.removePhoto(name);
        return;
      }
      if (photo.layer && photo.layer !== name) engine!.removePhoto(photo.layer);
      photo.layer = name;
      photo.level = "klein";
    } catch (error) {
      // Die volle Stufe bleibt dann stehen, ohne weitere Versuche im Takt der Bildschleife.
      photo.level = "fehlt";
      console.error(`Kleine Stufe für ${photo.data.projectId}:`, error);
    }
    redraw();
  }

  /** Gibt den Grafikspeicher der vollen Auflösungen frei, wenn der Himmel versteckt ist. */
  function releaseFull() {
    if (active || destroyed) return;
    wantedFull = new Set();
    for (const photo of photos) if (photo.level === "voll") void downgrade(photo);
  }

  let reconciling = false;
  let reconcileAgain = false;

  /** Läuft nie doppelt: Kommt während eines Abgleichs ein weiteres Einlesen dazu, folgt danach genau ein weiterer. */
  function reconcile(): Promise<void> {
    if (reconciling) {
      reconcileAgain = true;
      return reconciled;
    }
    reconciling = true;
    reconciled = (async () => {
      try {
        do {
          reconcileAgain = false;
          await reconcileOnce();
        } while (reconcileAgain && !destroyed);
      } finally {
        reconciling = false;
      }
    })();
    return reconciled;
  }

  async function reconcileOnce() {
    lastRevision = app.revision;
    const fresh = await app.attempt(skyPhotos);
    if (!fresh || !engine || destroyed) return;
    const byProject = new Map(fresh.map((data) => [data.projectId, data]));
    // Geänderte und verschwundene Fotos verlassen den Himmel, auch wenn nur die Lösung neu ist (Plate Solving).
    for (const photo of photos) {
      const now = byProject.get(photo.data.projectId);
      const current =
        now && now.imageId === photo.data.imageId && now.version === photo.data.version && sameWcs(now.wcs, photo.wcs);
      if (current) continue;
      photo.stale = true;
      if (photo.layer) engine.removePhoto(photo.layer);
      photo.layer = null;
      if (popup?.photo === photo) popup = null;
      if (choice?.photos.includes(photo)) choice = null;
    }
    const kept = new Map(photos.filter((photo) => !photo.stale).map((photo) => [photo.data.projectId, photo]));
    const next: Photo[] = [];
    const retry: Photo[] = [];
    for (const data of fresh) {
      const old = kept.get(data.projectId);
      const photo = old ?? toPhoto(data);
      if (!photo) continue;
      next.push(photo);
      if (!photo.layer) retry.push(photo);
      // Ein Laufwerk kann wieder da sein: neuer Versuch für die volle Auflösung.
      else if (photo.level === "fehlt") photo.level = photo.layer.endsWith("-voll") ? "voll" : "klein";
    }
    photos = next;
    total = photos.length;
    loaded = photos.filter((photo) => photo.layer).length;
    failed = 0;
    await showInOrder(retry);
    if (failed) app.say(`${failed} Fotos ließen sich nicht einblenden.`);
    redraw();
  }

  async function refreshStatus() {
    if (!active) return;
    const result = await app.attempt(skyStatus);
    if (!result) return;
    status = result;
    if (result.dataReady) {
      // Die Dateien kamen auf anderem Weg, etwa von Hand in den Ordner gelegt.
      if (missing.length && !opened) void loadData();
      // Eine beschädigte Datei sollte ersetzt werden, und das Laden ist gescheitert.
      else if (missing.length && app.skyProblem !== null && !result.downloading && dataRetry.due(performance.now())) await download(true);
    } else if (!result.downloading && dataRetry.due(performance.now())) {
      await download();
    }
  }

  async function download(check = false) {
    dataRetry.started(performance.now());
    app.skyLoading = true;
    if (!(await app.attempt(() => downloadSkyData(check)))) app.skyLoading = false;
  }

  /** Auf Klick: Sind die Dateien da, rechnet die App sie nach und lädt beschädigte neu, danach öffnet der Himmel sie noch einmal. */
  function reload() {
    dataRetry.reset();
    void download(true);
  }

  function backOnline() {
    dataRetry.reset();
    void refreshStatus();
  }

  async function loadFigures() {
    const result = await app.attempt(constellationFigures);
    if (!result) return;
    credit = result.credit;
    figures = result.figures.map((figure) => {
      const paths = figure.lines.map(([a, b]) => greatCircle(a, b, 2));
      const labels = figure.labels;
      const center = labels[0] ?? paths[0]?.[0] ?? [0, 0];
      const radius = Math.max(0, ...paths.flat().map((point) => separationDeg(center, point)));
      return { german: figure.german, center, radius, paths, labels };
    });
    redraw();
  }

  /**
   * Ein Bild. `true` heißt: Es folgt gleich noch eins, auch ohne neuen Anlass. Alles andere weckt die Schleife selbst,
   * über `redraw` (Rahmen und Namen) oder `engine.onWake` (Blick, Fotos, Kacheln, Einblenden).
   */
  function frame(now: number): boolean {
    if (!engine) return false;
    engine.step(now);
    const [ra, dec] = engine.center();
    const fov = engine.fov();
    const width = host.clientWidth;
    const height = host.clientHeight;
    const signature = `${ra.toFixed(7)} ${dec.toFixed(7)} ${fov.toFixed(7)} ${width} ${height}`;
    const glowing = highlight !== null && now < highlight.until;
    // Ein abgelaufenes Aufleuchten braucht noch ein Bild ohne sich, sonst bliebe es stehen.
    const expired = highlight !== null && !glowing;
    const moved = signature !== lastSignature;
    if (moved || dirty || glowing || expired) {
      if (expired) highlight = null;
      if (moved || dirty) levelsDirty = true;
      lastSignature = signature;
      dirty = false;
      keepLevel([ra, dec]);
      draw([ra, dec], fov, width, height);
    }
    engine.render(now);
    if (moved) {
      lastMove = now;
      saveView();
      if (popup || choice) {
        popup = null;
        choice = null;
      }
      // Der Name ist unter der Maus weggewandert, erst ihre nächste Bewegung prüft neu.
      if (pointing) pointing = false;
    }
    if (levelsDirty && now - lastMove > 350) {
      levelsDirty = false;
      updateLevels();
      publishNames();
      void refreshObjects(ra, dec, fov, width, height);
    }
    return dirty || levelsDirty || highlight !== null || engine.moving();
  }

  function draw(center: Sky, fov: number, width: number, height: number) {
    const ratio = devicePixelRatio;
    if (canvas.width !== Math.round(width * ratio) || canvas.height !== Math.round(height * ratio)) {
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
    }
    const context = canvas.getContext("2d")!;
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    context.clearRect(0, 0, width, height);
    // In der Kugelprojektion ist höchstens die halbe Himmelskugel zu sehen.
    const reach = Math.min(fov * 0.9, 92);
    drawSurroundings(context, center, width, height);
    const names = showFigures ? drawFigureLines(context, center, reach) : [];
    const taken = drawFrames(context, center, reach, width, height);
    drawObjects(context, fov, width, height, taken);
    if (names.length) drawFigureNames(context, names, taken, fov);
    const view: SkyCanvas = { context, toScreen: (ra, dec) => engine!.toScreen(ra, dec), width, height };
    if (showHorizon && horizon) drawHorizon(view, horizon, spot?.sectors ?? [], spot?.card.roof ?? false);
    if (app.framing) drawPlan(view, app.framing.plan, scopes.ofPlan(app.framing.plan).field, grip !== null);
    drawHighlight(context);
  }

  /**
   * Ganz hinausgezoomt steht die Himmelskugel als Scheibe im Bild. Sie bekommt einen feinen goldenen Rand, und was
   * Sterne und Fotos am Rand überstehen, verschwindet im Nachtblau daneben.
   */
  function drawSurroundings(context: CanvasRenderingContext2D, [ra, dec]: Sky, width: number, height: number) {
    const distance = 89.5;
    const edge = engine!.toScreen(ra, dec >= distance - 90 ? dec - distance : dec + distance);
    if (!edge) return;
    const [cx, cy] = [width / 2, height / 2];
    const radius = Math.hypot(edge[0] - cx, edge[1] - cy) / Math.sin(distance * (Math.PI / 180));
    if (radius >= Math.hypot(width, height) / 2) return;
    context.fillStyle = "rgb(8, 10, 17)";
    context.beginPath();
    context.rect(0, 0, width, height);
    context.arc(cx, cy, radius, 0, Math.PI * 2);
    context.fill("evenodd");
    context.lineWidth = 1;
    context.strokeStyle = `rgba(${GOLD}, 0.35)`;
    context.beginPath();
    context.arc(cx, cy, radius, 0, Math.PI * 2);
    context.stroke();
  }

  function project(points: Sky[]): ([number, number] | null)[] {
    return points.map(([ra, dec]) => engine!.toScreen(ra, dec));
  }

  function strokePath(context: CanvasRenderingContext2D, points: ([number, number] | null)[], closed: boolean) {
    context.beginPath();
    tracePath(context, points, closed);
    context.stroke();
  }

  /** Hängt einen Linienzug an den aktuellen Pfad an. Punkte auf der abgewandten Seite unterbrechen ihn. */
  function tracePath(context: CanvasRenderingContext2D, points: ([number, number] | null)[], closed: boolean) {
    let drawing = false;
    for (const point of points) {
      if (!point) {
        drawing = false;
        continue;
      }
      if (drawing) context.lineTo(point[0], point[1]);
      else context.moveTo(point[0], point[1]);
      drawing = true;
    }
    if (closed && points.every(Boolean)) context.closePath();
  }

  /** Zeichnet die Linien und liefert die Namen mit ihrer Lage am Bildschirm. */
  function drawFigureLines(context: CanvasRenderingContext2D, center: Sky, reach: number) {
    // Kräftig genug für die helle Milchstraße, ein dunkler Schatten trennt die Linien vom Sternengewimmel.
    context.lineWidth = 1.3;
    context.strokeStyle = `rgba(${GOLD}, 0.6)`;
    context.shadowColor = "rgba(0, 0, 0, 0.7)";
    context.shadowBlur = 3;
    const names: { text: string; x: number; y: number }[] = [];
    context.beginPath();
    for (const figure of figures) {
      if (separationDeg(center, figure.center) > reach + figure.radius) continue;
      for (const path of figure.paths) tracePath(context, project(path), false);
      for (const [ra, dec] of figure.labels) {
        const point = engine!.toScreen(ra, dec);
        if (point) names.push({ text: figure.german, x: point[0], y: point[1] });
      }
    }
    context.stroke();
    context.shadowBlur = 0;
    return names;
  }

  /** Sternbildnamen, wo kein Fotoname steht. Weit draußen helfen sie, nah dran stören sie. */
  function drawFigureNames(context: CanvasRenderingContext2D, names: { text: string; x: number; y: number }[], taken: Box[], fov: number) {
    const alpha = Math.min(0.9, Math.max(0, (fov - 4) / 16));
    if (alpha <= 0.02) return;
    context.font = `italic 500 15px "Source Serif 4 Variable", Georgia, serif`;
    context.textBaseline = "middle";
    context.fillStyle = `rgba(${GOLD}, ${alpha})`;
    context.shadowColor = "rgba(0, 0, 0, 0.7)";
    context.shadowBlur = 3;
    for (const { text, x, y } of names) {
      const width = textWidth(context, text);
      const box = { left: x - width / 2 - 4, top: y - 10, right: x + width / 2 + 4, bottom: y + 10 };
      const free = taken.every((other) => box.right <= other.left || box.left >= other.right || box.bottom <= other.top || box.top >= other.bottom);
      if (free) context.fillText(text, x - width / 2, y);
    }
    context.shadowBlur = 0;
  }

  function projectOf(photo: Photo): Project | undefined {
    return projectsById.get(photo.data.projectId);
  }

  /** Textbreite, einmal je Schrift und Text gemessen */
  function textWidth(context: CanvasRenderingContext2D, text: string): number {
    const key = `${context.font}|${text}`;
    let width = textWidths.get(key);
    if (width === undefined) {
      width = context.measureText(text).width;
      textWidths.set(key, width);
    }
    return width;
  }

  function nameOf(photo: Photo): string {
    const project = projectOf(photo);
    return project ? title(project).name : "Foto";
  }

  /** Zeichnet Rahmen und Namen der Fotos und liefert die Flächen der gesetzten Namen. */
  function drawFrames(context: CanvasRenderingContext2D, center: Sky, reach: number, width: number, height: number): Box[] {
    const requests: (LabelRequest & { alpha: number })[] = [];
    context.font = `500 13px "Source Serif 4 Variable", Georgia, serif`;
    for (const photo of photos) {
      photo.screen = null;
      if (!photo.layer || !shown(photo) || separationDeg(center, photo.center) > reach + photo.radius) continue;
      const points = project(photo.outline);
      const seen = points.filter((point): point is [number, number] => point !== null);
      if (seen.length < 3) continue;
      const box = {
        left: Math.min(...seen.map((point) => point[0])),
        top: Math.min(...seen.map((point) => point[1])),
        right: Math.max(...seen.map((point) => point[0])),
        bottom: Math.max(...seen.map((point) => point[1])),
      };
      if (box.right < 0 || box.bottom < 0 || box.left > width || box.top > height) continue;
      photo.screen = box;
      const chosen = popup?.photo === photo || choice?.photos.includes(photo);
      const alpha = chosen ? 1 : showFrames ? frameOpacity(Math.max(box.right - box.left, box.bottom - box.top)) : 0;
      if (alpha <= 0.01) continue;
      context.lineWidth = chosen ? 2 : 1.4;
      context.strokeStyle = `rgba(${GOLD}, ${alpha * 0.9})`;
      strokePath(context, points, true);
      if (showFrames && alpha > 0.05) {
        const text = nameOf(photo);
        requests.push({ key: photo.data.projectId, text, width: textWidth(context, text), height: 15, box, alpha });
      }
    }
    // Große Fotos zuerst: Ihre Namen sind am leichtesten zuzuordnen.
    requests.sort((a, b) => b.box.right - b.box.left - (a.box.right - a.box.left));
    const byKey = new Map(requests.map((request) => [request.key, request]));
    context.textBaseline = "top";
    context.shadowColor = "rgba(0, 0, 0, 0.85)";
    context.shadowBlur = 4;
    const taken: Box[] = [];
    for (const label of placeLabels(requests, width, height)) {
      const request = byKey.get(label.key);
      context.fillStyle = `rgba(${CREAM}, ${(request?.alpha ?? 1) * 0.92})`;
      context.fillText(label.text, label.x, label.y);
      taken.push({ left: label.x, top: label.y, right: label.x + (request?.width ?? 0), bottom: label.y + 15 });
    }
    context.shadowBlur = 0;
    return taken;
  }

  function drawHighlight(context: CanvasRenderingContext2D) {
    if (!highlight || performance.now() >= highlight.until) return;
    const fade = Math.min(1, (highlight.until - performance.now()) / 800);
    if (highlight.key !== null) {
      const photo = photos.find((one) => one.data.projectId === highlight!.key);
      if (photo) {
        context.lineWidth = 2.5;
        context.strokeStyle = `rgba(${GOLD}, ${fade})`;
        strokePath(context, project(photo.outline), true);
      }
    }
    if (highlight.sky) {
      const point = engine!.toScreen(...highlight.sky);
      if (!point) return;
      context.lineWidth = 1.5;
      context.strokeStyle = `rgba(${GOLD}, ${fade})`;
      context.beginPath();
      context.arc(point[0], point[1], 18, 0, Math.PI * 2);
      context.stroke();
      context.font = `500 14px "Source Serif 4 Variable", Georgia, serif`;
      context.fillStyle = `rgba(${CREAM}, ${fade})`;
      context.textBaseline = "middle";
      context.fillText(highlight.label, point[0] + 26, point[1]);
    }
  }

  function updateLevels() {
    if (!engine) return;
    const inputs: LevelInput[] = [];
    for (const photo of photos) {
      const { small, full } = photo;
      // Ist das Bild schon klein, gibt es keine größere Stufe.
      if (!photo.layer || photo.level === "fehlt" || (full.width === small.width && full.height === small.height)) continue;
      const box = photo.screen;
      inputs.push({
        key: photo.data.projectId,
        visible: box !== null,
        screenSize: box ? Math.max(box.right - box.left, box.bottom - box.top) * devicePixelRatio : 0,
        smallSize: Math.max(small.width, small.height),
        full: photo.level === "voll" || photo.level === "lädt",
      });
    }
    wantedFull = chooseFull(inputs);
    for (const photo of photos) {
      const wanted = wantedFull.has(photo.data.projectId);
      if (wanted && photo.level === "klein") {
        photo.level = "lädt";
        upgrades = upgrades.then(() => upgrade(photo));
      }
      if (!wanted && photo.level === "voll") void downgrade(photo);
    }
  }

  function clicked(ra: number, dec: number, x: number, y: number) {
    hits = [];
    // Beim Planen liegt der Rahmen meist auf eigenen Fotos, ihre Karte wäre nur im Weg.
    if (app.framing) return;
    const name = nameAt(x, y, [ra, dec]);
    // Dasselbe Objekt noch einmal: Der geladene Wikipedia-Text bleibt stehen.
    if (name?.id !== panel?.id) panel = name;
    const found = name ? [] : photosHere(ra, dec);
    const [first] = found;
    popup = found.length === 1 && first ? { photo: first, x, y } : null;
    choice = found.length > 1 ? { photos: found, x, y } : null;
    redraw();
  }

  function viewOf(photo: Photo): View {
    const [width, height] = fieldDeg(photo.wcs);
    const aspect = host.clientWidth / Math.max(1, host.clientHeight);
    return { ra: photo.center[0], dec: photo.center[1], fov: Math.max(width, height * aspect) * 1.25 };
  }

  function flyToPhoto(photo: Photo) {
    engine?.fly(viewOf(photo));
    highlight = { key: photo.data.projectId, sky: null, label: "", until: performance.now() + 3200 };
    panel = null;
    popup = null;
    choice = null;
  }

  // Suche

  function typed() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => void search(), 120);
  }

  async function search() {
    const wanted = query.trim();
    if (!wanted) {
      hits = [];
      return;
    }
    const own: Hit[] = photos
      .map((photo) => {
        const project = projectOf(photo);
        const object = project?.object;
        const fields = [project ? title(project).name : null, project?.name, project?.objectCode, object?.code, object?.name, ...(object?.aliases ?? [])];
        return { photo, project, rank: matchRank(fields, wanted) };
      })
      .filter((entry) => entry.rank !== null)
      .sort((a, b) => a.rank! - b.rank!)
      .slice(0, 5)
      .map(({ photo, project }) => ({
        kind: "foto" as const,
        photo,
        label: nameOf(photo),
        detail: project ? `Eigenes Foto · ${title(project).kind}` : "Eigenes Foto",
      }));
    const sky = (await app.attempt(() => skySearch(wanted, 8))) ?? [];
    if (query.trim() !== wanted) return;
    hits = [...own, ...sky.map((hit) => ({ kind: "himmel" as const, hit }))];
    selected = 0;
  }

  function go(entry: Hit) {
    panel = null;
    if (entry.kind === "foto") {
      flyToPhoto(entry.photo);
    } else {
      const { ra, dec, fovDeg, label } = entry.hit;
      engine?.fly({ ra, dec, fov: fovDeg });
      highlight = { key: null, sky: [ra, dec], label, until: performance.now() + 4000 };
    }
    query = "";
    hits = [];
  }

  function searchKey(event: KeyboardEvent) {
    const entry = hits[selected];
    if (event.key === "ArrowDown" && hits.length) {
      selected = (selected + 1) % hits.length;
      event.preventDefault();
    } else if (event.key === "ArrowUp" && hits.length) {
      selected = (selected - 1 + hits.length) % hits.length;
      event.preventDefault();
    } else if (event.key === "Enter" && entry) {
      go(entry);
    } else if (event.key === "Escape") {
      query = "";
      hits = [];
    }
  }

  let searchField: HTMLInputElement;

  $effect(() => {
    if (!active || !app.searching) return;
    app.searching = false;
    searchField.focus();
    searchField.select();
  });

  function windowKey(event: KeyboardEvent) {
    if (!active) return;
    const zoom = actionOf("himmel", event);
    if (zoom && !typing(event) && !dialogOpen()) {
      event.preventDefault();
      engine?.zoomBy(zoom === "naeher" ? 1.5 : 1 / 1.5);
    }
    // In einem Eingabefeld meint Escape das Feld.
    if (event.key !== "Escape" || typing(event) || dialogOpen()) return;
    if (panel) {
      panel = null;
      return;
    }
    if (grip) {
      changePlan(grip.before);
      release();
      return;
    }
    if (app.framing && !popup && !choice) app.framing = null;
    closePopup();
  }

  /** Popup und Auswahl schließen. Der hervorgehobene Rahmen verschwindet erst mit dem nächsten Bild. */
  function closePopup() {
    popup = null;
    choice = null;
    redraw();
  }

  function pick(photo: Photo) {
    if (choice) popup = { photo, x: choice.x, y: choice.y };
    choice = null;
    redraw();
  }

  // Anzeige im Popup

  const degrees = (value: number) => `${value.toFixed(value < 1 ? 2 : 1).replace(".", ",")}°`;

  function facts(photo: Photo): [string, string][] {
    const project = projectOf(photo);
    const rows: [string, string][] = [];
    if (!project) return rows;
    if (project.exposure.seconds > 0) rows.push(["Belichtung", duration(project.exposure.seconds)]);
    if (project.nights === 1 && project.firstNight) rows.push(["Nacht", longDate(project.firstNight)]);
    if (project.nights > 1) rows.push(["Nächte", integer(project.nights)]);
    const [width, height] = fieldDeg(photo.wcs);
    rows.push(["Bildfeld", `${degrees(width)} × ${degrees(height)}`]);
    return rows;
  }

  function place(x: number, y: number, width: number, height: number) {
    const left = Math.max(12, Math.min(x + 16, host.clientWidth - width - 12));
    const top = Math.max(12, Math.min(y - 40, host.clientHeight - height - 12));
    return `left: ${left}px; top: ${top}px`;
  }
</script>

<svelte:window onkeydown={windowKey} onresize={redraw} onpointermove={dragFrame} onpointerup={release} onpointercancel={release} onblur={release} ononline={backOnline} />

<section class="himmel" class:planung={app.framing !== null} aria-label="Himmel">
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="kugel"
    class:greifen={over !== null}
    class:zeigen={pointing}
    bind:this={host}
    onpointerdowncapture={grab}
    onpointermove={hover}
    onpointerup={hover}
    onpointerleave={() => (pointing = false)}
  ></div>
  <canvas class="ueberlagerung" bind:this={canvas}></canvas>

  <!-- Steht vor der Suche, damit deren Trefferliste darüber liegt. -->
  {#if panel}<ObjectPanel item={panel} onclose={() => (panel = null)} />{/if}

  <div class="suche">
    <input
      class="feld"
      type="search"
      placeholder="Foto, Objekt, Stern oder Sternbild suchen"
      aria-label="Am Himmel suchen"
      title="Suchen (/)"
      bind:this={searchField}
      bind:value={query}
      oninput={typed}
      onkeydown={searchKey}
    />
    {#if hits.length}
      <ul class="treffer" role="listbox">
        {#each hits as entry, index (index)}
          <li role="option" aria-selected={index === selected}>
            <button class:gewaehlt={index === selected} onclick={() => go(entry)} onmouseenter={() => (selected = index)}>
              {#if entry.kind === "foto"}
                <span class="name">{entry.label}</span>
                <span class="leise">{entry.detail}</span>
              {:else}
                <span class="name">{entry.hit.label}</span>
                <span class="leise">{entry.hit.detail}</span>
              {/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>

  <div class="schalter">
    <button class:an={showFrames} onclick={() => toggle("frames")} title="Goldene Rahmen und Namen der Fotos">Rahmen</button>
    <button class:an={showFigures} onclick={() => toggle("figures")} title="Linien und Namen der Sternbilder">Sternbilder</button>
    <button class:an={showObjects} onclick={() => toggle("objects")} title="Namen von Nebeln, Galaxien und Sternen aus dem Katalog, unter 30° Bildfeld. Ein Klick auf einen Namen zeigt Angaben und den Wikipedia-Text.">
      Objekte
    </button>
    <button class:an={showHorizon} onclick={() => void toggleHorizon()} title="Horizont deines Standorts und Uhrzeit, der Himmel dreht sich mit">Horizont</button>
    <button class:an={app.framing !== null} onclick={startFraming} data-tour="ausschnitt" title={`Bildausschnitt für ${scopes.active.name} planen, auch als Mosaik`}>Ausschnitt</button>
    {#if hiddenCount}
      <button class:an={showHidden} onclick={toggleHidden} title="Ausgeblendete Fotos blass zeigen. Ein Klick auf eines holt es zurück.">
        Ausgeblendete ({hiddenCount})
      </button>
    {/if}
  </div>

  {#if showHorizon && plan.tonight && spot}
    <div class="zeit"><Zeitregler tonight={plan.tonight} {time} {active} onchange={setTime} /></div>
  {/if}
  {#if app.framing}<Ausschnitt framing={app.framing} oncenter={centerFraming} />{/if}

  {#if popup}
    {@const photo = popup.photo}
    {@const project = projectOf(photo)}
    {@const look = looks.get(photo.data.projectId) ?? PLAIN}
    <aside class="karte" style={place(popup.x, popup.y, 300, 430)}>
      <button class="schliessen" aria-label="Schließen" onclick={closePopup}>×</button>
      {#if project?.mainImage}<img src={previewUrl(project.mainImage, 720)} alt="" />{/if}
      {#if project}
        {@const text = title(project)}
        <p class="art">{text.kind}</p>
        <h2>{text.name}</h2>
        {#if text.code}<p class="code">{text.code}</p>{/if}
      {/if}
      <dl>
        {#each facts(popup.photo) as [label, value] (label)}
          <div><dt class="etikett">{label}</dt><dd class="zahl">{value}</dd></div>
        {/each}
      </dl>
      {#if look.hidden}
        <button class="knopf zurueck" onclick={() => setLook(photo, { hidden: false })}>Wieder einblenden</button>
      {:else}
        <div class="aussehen">
          <label for="deckkraft">Deckkraft</label>
          <input
            id="deckkraft"
            type="range"
            min={MIN_OPACITY * 100}
            max="100"
            step="5"
            value={Math.round(look.opacity * 100)}
            oninput={(event) => setLook(photo, { opacity: Number(event.currentTarget.value) / 100 })}
          />
          <span class="zahl">{Math.round(look.opacity * 100)} %</span>
        </div>
        <div class="aussehen">
          <button
            class:an={look.lighten}
            aria-pressed={look.lighten}
            onclick={() => setLook(photo, { lighten: !look.lighten })}
            title="Zeigt nur, was heller ist als der Himmel dahinter: Dunkler Bildhintergrund verschwindet"
          >
            Aufhellen
          </button>
          <button onclick={() => setLook(photo, { hidden: true })} title="Über den Schalter oben rechts kommt es zurück">Ausblenden</button>
        </div>
      {/if}
      <div class="knoepfe">
        <button class="knopf" onclick={() => app.openProject(photo.data.projectId)}>Projekt öffnen</button>
        <button class="knopf" onclick={() => flyToPhoto(photo)}>Heranfliegen</button>
      </div>
    </aside>
  {/if}

  {#if choice}
    <aside class="auswahl" style={place(choice.x, choice.y, 280, Math.min(56 * choice.photos.length + 44, 470))}>
      <p class="etikett">Hier liegen {choice.photos.length} Fotos</p>
      <ul>
        {#each choice.photos as photo (photo.data.projectId)}
          {@const project = projectOf(photo)}
          <li>
            <button onclick={() => pick(photo)}>
              {#if project?.mainImage}<img src={previewUrl(project.mainImage, 320)} alt="" />{/if}
              <span>{nameOf(photo)}</span>
            </button>
          </li>
        {/each}
      </ul>
    </aside>
  {/if}

  <div class="stand" role="status">
    {#if phase === "fehler"}
      <span class="warnung">{problem}</span>
    {:else if phase === "laden"}
      <span>Fotos werden eingeblendet: {loaded} von {total || "…"}</span>
    {/if}
    {#if missing.length}
      {#if app.skyProgress}
        <span>Milchstraße und Sterne werden geladen: {megabytes(app.skyProgress.done)} von {megabytes(app.skyProgress.total)}</span>
      {:else if status && !app.skyLoading}
        <span class="warnung">
          {missingText(missing, status.dataReady, app.skyProblem)}
          <button class="erneut" onclick={reload}>Erneut laden</button>
        </span>
      {/if}
    {/if}
    {#if status?.offline}
      <span class="warnung">Ohne Internet: Den Fotohimmel gibt es nur in schon besuchten Gegenden.</span>
    {/if}
  </div>

  <p class="quellen">
    Milchstraße: NASA/Goddard SVS · Sterne: ESA/Gaia/DPAC · Fotohimmel: DSS2, STScI/NASA, CDS
    {#if showFigures && credit}<br />Sternbildlinien: Marc van der Sluys, CC BY 4.0{/if}
  </p>
</section>

<style>
  .himmel {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: var(--nacht);
    /* Das Objektfenster steht unter dem Suchfeld und lässt unten die Statuszeile frei. */
    --fenster-oben: 56px;
    --fenster-links: 14px;
    --fenster-unten: 56px;
  }

  .himmel:has(.zeit) {
    --fenster-unten: 150px;
  }

  .kugel,
  .ueberlagerung {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .ueberlagerung {
    pointer-events: none;
  }

  .kugel.greifen :global(canvas) {
    cursor: grab !important;
  }

  .kugel.zeigen :global(canvas) {
    cursor: pointer !important;
  }

  .zeit {
    position: absolute;
    inset: auto 24px 40px;
    display: flex;
    justify-content: center;
    pointer-events: none;
  }

  .zeit > :global(*) {
    pointer-events: auto;
  }

  /* Rechts liegt die Tafel mit den Werten. */
  .planung .schalter {
    right: 374px;
  }

  .planung .zeit {
    right: 384px;
  }

  .planung .quellen {
    right: 374px;
  }

  .suche {
    position: absolute;
    top: 14px;
    left: 14px;
    width: 340px;
  }

  .suche .feld {
    width: 100%;
    background: rgb(8 10 17 / 82%);
    backdrop-filter: blur(6px);
  }

  .treffer {
    margin-top: 6px;
    padding: 4px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    background: rgb(14 17 25 / 96%);
    box-shadow: 0 12px 40px rgb(0 0 0 / 50%);
  }

  .treffer button {
    display: flex;
    flex-direction: column;
    width: 100%;
    padding: 6px 10px;
    border-radius: 4px;
    text-align: left;
  }

  .treffer button.gewaehlt {
    background: rgb(210 174 109 / 14%);
  }

  .treffer .name {
    font-family: var(--serif);
    font-size: 15px;
  }

  .leise {
    color: var(--grau);
    font-size: 12px;
  }

  .schalter {
    position: absolute;
    top: 14px;
    right: 14px;
    display: flex;
    gap: 6px;
  }

  .schalter button {
    height: 30px;
    padding: 0 12px;
    border: 1px solid var(--linie-hell);
    border-radius: 5px;
    background: rgb(8 10 17 / 78%);
    font-size: 12.5px;
    opacity: 0.8;
  }

  .schalter button:hover,
  .schalter button.an {
    opacity: 1;
  }

  .schalter button.an {
    border-color: var(--gold);
    background: rgb(210 174 109 / 18%);
    color: var(--gold);
  }

  .karte,
  .auswahl {
    position: absolute;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: rgb(14 17 25 / 95%);
    box-shadow: 0 16px 48px rgb(0 0 0 / 55%);
  }

  .karte {
    width: 300px;
    padding: 0 0 14px;
    overflow: hidden;
  }

  .karte img {
    display: block;
    width: 100%;
    height: 150px;
    object-fit: cover;
    margin-bottom: 12px;
  }

  .karte > :not(img, .schliessen) {
    margin-left: 16px;
    margin-right: 16px;
  }

  .karte h2 {
    font: 400 22px/1.2 var(--serif);
    margin-top: 2px;
  }

  .karte dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 14px;
    margin-top: 12px;
  }

  .karte dl div {
    display: contents;
  }

  .karte dd {
    margin: 0;
  }

  .aussehen {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 12px;
    color: var(--grau);
    font-size: 12.5px;
  }

  .aussehen + .aussehen {
    margin-top: 8px;
  }

  .aussehen input {
    flex: 1;
    min-width: 0;
    accent-color: var(--gold);
  }

  .aussehen .zahl {
    width: 42px;
    text-align: right;
  }

  .aussehen button {
    flex: 1;
    height: 28px;
    border: 1px solid var(--linie-hell);
    border-radius: 5px;
    color: var(--creme);
  }

  .aussehen button.an {
    border-color: var(--gold);
    background: rgb(210 174 109 / 18%);
    color: var(--gold);
  }

  .zurueck {
    margin-top: 14px;
  }

  .knoepfe {
    display: flex;
    gap: 8px;
    margin-top: 14px;
  }

  .schliessen {
    position: absolute;
    top: 6px;
    right: 8px;
    width: 26px;
    height: 26px;
    border-radius: 13px;
    background: rgb(8 10 17 / 70%);
    color: var(--creme);
    font-size: 17px;
    line-height: 1;
  }

  .auswahl {
    width: 280px;
    padding: 12px;
  }

  .auswahl ul {
    max-height: min(60vh, 420px);
    margin-top: 8px;
    overflow-y: auto;
  }

  .auswahl button {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 4px;
    border-radius: 5px;
    text-align: left;
    font-family: var(--serif);
    font-size: 15px;
  }

  .auswahl button:hover {
    background: rgb(210 174 109 / 14%);
  }

  .auswahl img {
    width: 64px;
    height: 44px;
    object-fit: cover;
    border-radius: 3px;
  }

  .stand {
    position: absolute;
    left: 14px;
    bottom: 12px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    color: var(--grau);
    font-size: 12.5px;
    text-shadow: 0 1px 3px rgb(0 0 0 / 90%);
    pointer-events: none;
  }

  .warnung {
    max-width: 620px;
    color: var(--rot);
  }

  .erneut {
    padding: 0 4px;
    color: var(--gold);
    text-decoration: underline;
    pointer-events: auto;
  }

  .quellen {
    position: absolute;
    right: 10px;
    bottom: 8px;
    padding: 2px 8px;
    border-radius: 4px;
    background: rgb(8 10 17 / 62%);
    color: var(--grau);
    font-size: 11px;
    text-align: right;
    pointer-events: none;
  }
</style>
