<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { SvelteMap } from "svelte/reactivity";
  import { getProject, imageField, lightSummaries, previewUrl, skyPhotos } from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import { dialogKey, sizeCanvas } from "../lib/dialog";
  import { exportUrl, fileStem, loadImage, saveSeries, stamp } from "../lib/export";
  import { duration, hours, integer } from "../lib/format";
  import {
    arrange,
    DEFAULT_TITLE,
    emptySettings,
    imageDay,
    isPosterImage,
    moveTile,
    type PosterObject,
    posterObjects,
    type PosterSettings,
    posterYears,
    readSettings,
  } from "../lib/poster/auswahl";
  import { type Motif, motifOf } from "../lib/poster/motiv";
  import { posters } from "../lib/poster/speicher";
  import { brightSpot, clampView, MAX_TILE_ZOOM, type TileView, tileView, viewRect } from "../lib/poster/raster";
  import {
    drawPoster,
    onPage,
    partsOf,
    planPoster,
    posterFoot,
    type PosterSheet,
    type PosterStyle,
    type PosterText,
    type PosterTile,
    tileAt,
  } from "../lib/poster/zeichnen";
  import { fullText, shortLine, sourceOfObject, type Use } from "../lib/quellen";
  import { resized, type Wcs } from "../lib/sky/wcs";
  import { loadPanelFonts } from "../lib/tafeln/stil";
  import { credit } from "../lib/teilen/autor.svelte";
  import { pageFor, type TargetId, targetOf } from "../lib/teilen/vorgaben";
  import type { ImageRef, LightSummary, Project } from "../lib/types";
  import Ausschnittwahl from "./teilen/Ausschnittwahl.svelte";
  import Blatt from "./teilen/Blatt.svelte";
  import Zielwahl from "./teilen/Zielwahl.svelte";

  let { onclose }: { onclose: () => void } = $props();

  const TARGETS: TargetId[] = ["druck-30x40", "druck-a3", "druck-a4", "instagram-4x5", "instagram-3x4"];

  const author = $derived(credit.name.trim());
  let targetId = $state<TargetId | null>("druck-30x40");
  let landscape = $state(false);
  let phoneStyle = $state<"einzeln" | "serie">("einzeln");
  let part = $state(0);
  let selected = $state<string | null>(null);
  let problem = $state<string | null>(null);
  let saving = $state(false);
  let canvas = $state<HTMLCanvasElement>();

  let years = $state.raw<number[]>([]);
  let year = $state<number | null>(null);
  let imageDates = $state.raw<ReadonlyMap<number, string>>(new Map());
  let solutions = $state.raw<ReadonlyMap<number, Wcs>>(new Map());
  /** Erste Nacht je Projekt in einem Jahr */
  let nights = $state.raw<{ year: number; first: ReadonlyMap<number, string> } | null>(null);
  let settings = $state.raw<PosterSettings>(emptySettings());
  /** Jahr, zu dem `settings` gehört */
  let ready = $state<number | null>(null);
  let sums = $state.raw<ReadonlyMap<string, LightSummary>>(new Map());
  /** Summe über alles Gezeigte. `key` sagt, für welche Auswahl sie gilt. */
  let total = $state.raw<{ key: string; sum: LightSummary | null }>({ key: "", sum: null });

  const range = (of: number) => ({ from: `${of}-01-01`, to: `${of}-12-31` });
  const day = (ms: number) => {
    const date = new Date(ms);
    const pad = (value: number) => String(value).padStart(2, "0");
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  };
  const failed = (error: unknown) => (error instanceof Error && error.message ? error.message : String(error));

  let closed = false;
  onDestroy(() => {
    closed = true;
    void posters.flush();
  });

  // Himmelskoordinaten der Hauptbilder, Datum der Bilder ohne Einzelaufnahmen und die Jahre. Nach jedem Einlesen neu.
  let loadRun = 0;
  $effect(() => {
    const projects = app.projects;
    const mine = ++loadRun;
    void (async () => {
      try {
        const undated = projects.filter((project) => !project.firstNight && isPosterImage(project));
        const [found, details] = await Promise.all([
          skyPhotos(),
          Promise.all(undated.map((project) => getProject(project.id).catch(() => null))),
          loadPanelFonts(),
        ]);
        const dates = new Map<number, string>();
        undated.forEach((project, index) => {
          const main = details[index]?.images.find((row) => row.id === project.mainImage?.id);
          dates.set(project.id, imageDay(main?.dateObs) ?? day(project.mainImage!.modifiedMs));
        });
        const candidates = posterYears(projects, dates);
        const counts = await lightSummaries(candidates.map((entry) => ({ projects: [], ...range(entry) })));
        if (closed || mine !== loadRun) return;
        const dated = new Set([...dates.values()].map((date) => Number(date.slice(0, 4))));
        solutions = new Map(found.map((photo) => [photo.imageId, photo.wcs]));
        imageDates = dates;
        years = candidates.filter((entry, index) => dated.has(entry) || (counts[index]?.count ?? 0) > 0);
        if (year === null || !years.includes(year)) year = years[0] ?? null;
        problem = year === null ? "Noch kein Jahr mit fertigen Bildern." : null;
      } catch (error) {
        if (!closed && mine === loadRun) problem = failed(error);
      }
    })();
  });

  let yearRun = 0;
  $effect(() => {
    const own = year;
    const mine = ++yearRun;
    if (own === null) return;
    untrack(() => {
      ready = null;
      problem = null;
      sums = new Map();
      selected = null;
      part = 0;
      photos.clear();
    });
    void posters.load(own).then(
      (stored) => {
        if (closed || mine !== yearRun) return;
        settings = readSettings(stored);
        ready = own;
      },
      (error) => {
        if (!closed && mine === yearRun) problem = failed(error);
      },
    );
  });

  let nightRun = 0;
  $effect(() => {
    const own = year;
    const dated = app.projects.filter((project) => project.firstNight);
    const mine = ++nightRun;
    if (own === null) return;
    void lightSummaries(dated.map((project) => ({ projects: [project.id], ...range(own) }))).then(
      (rows) => {
        if (closed || mine !== nightRun) return;
        const first = new Map<number, string>();
        dated.forEach((project, index) => {
          const night = rows[index]?.firstNight;
          if (night) first.set(project.id, night);
        });
        nights = { year: own, first };
      },
      (error) => {
        if (!closed && mine === nightRun) problem = failed(error);
      },
    );
  });

  function update(patch: Partial<PosterSettings>) {
    if (ready === null) return;
    settings = { ...settings, ...patch };
    posters.set(ready, settings);
  }

  const objects = $derived(
    ready === null || nights?.year !== ready ? [] : posterObjects(app.projects, ready, nights.first, imageDates, settings.picks),
  );
  const memberKey = $derived(objects.map((object) => `${object.key}=${object.members.join("+")}`).join("|"));

  let sumRun = 0;
  $effect(() => {
    void memberKey;
    const own = ready;
    const list = untrack(() => objects);
    const mine = ++sumRun;
    if (own === null || !list.length) return;
    void lightSummaries(list.map((object) => ({ projects: object.members, ...range(own) })))
      .then((rows) => {
        if (!closed && mine === sumRun) sums = new Map(list.map((object, index) => [object.key, rows[index]!] as const));
      })
      .catch((error) => {
        if (!closed && mine === sumRun) problem = failed(error);
      });
  });

  const seconds = $derived(new Map([...sums].map(([key, sum]) => [key, sum.seconds] as const)));
  /** Erst mit allen Belichtungszeiten steht fest, welches Titelbild die App vorschlägt. */
  const complete = $derived(ready !== null && nights?.year === ready && objects.every((object) => sums.has(object.key)));
  const arrangement = $derived(arrange(complete ? objects : [], settings, seconds));
  const shown = $derived([...(arrangement.hero ? [arrangement.hero] : []), ...arrangement.tiles]);
  const shownKey = $derived(
    `${ready}:${shown
      .flatMap((object) => object.members)
      .toSorted((a, b) => a - b)
      .join("+")}`,
  );

  // Die Summen im Kopf zählen nur, was auf dem Poster steht, und jede Aufnahme einmal.
  $effect(() => {
    const key = shownKey;
    const own = ready;
    const members = untrack(() => shown.flatMap((object) => object.members));
    if (own === null || !members.length) return;
    void lightSummaries([{ projects: members, ...range(own) }]).then(
      ([sum]) => {
        if (!closed && key === shownKey) total = { key, sum: sum ?? null };
      },
      (error) => {
        if (closed || key !== shownKey) return;
        total = { key, sum: null };
        app.say(failed(error));
      },
    );
  });
  /** Gehört die Summe zu dem, was gerade zu sehen ist? Vorher wird nichts gespeichert. */
  const counted = $derived(total.key === shownKey);

  const target = $derived(targetOf(targetId ?? "druck-30x40"));
  const style = $derived<PosterStyle>(target.print ? "mosaik" : phoneStyle);
  const page = $derived(pageFor(target, 1, 1, landscape));
  const mainOf = (object: PosterObject): ImageRef => object.project.mainImage!;
  const heroAspect = $derived(arrangement.hero ? mainOf(arrangement.hero).width / mainOf(arrangement.hero).height : null);
  const parts = $derived(partsOf(style, arrangement.tiles.length));
  /** Höhe der Fußzeile mit allen Quellen und Lizenzadressen, das Raster richtet sich danach. */
  const ruler = document.createElement("canvas").getContext("2d");
  const footHeight = $derived.by(() => (ruler && complete ? posterFoot(ruler, page, style, text).height : 0));
  const sheet = $derived<PosterSheet>(planPoster(page, style, arrangement.tiles.length, heroAspect, Math.min(part, parts - 1), footHeight));

  /** Fotos nach Adresse. Wer schon geladen ist, bleibt, auch wenn sich Reihenfolge oder Ziel ändern. */
  const photos = new SvelteMap<string, HTMLImageElement | "laedt" | "fehlt">();
  /** Motiv je Hauptbild, `null`: keins erkannt, dann bleibt es bei der Bildmitte */
  const motifs = new SvelteMap<string, Motif | null>();
  const imageKey = (main: ImageRef) => `${main.id}:${main.modifiedMs}`;

  /** So weit holt die App von selbst heran: im Druck bis 150 dpi, am Bildschirm bis 1 : 1. */
  const autoLimit = $derived(page.dpi ? page.dpi / 150 : 1);
  const HERO = "#titel";
  const CAPTION_SHIFT = 0.09;

  function automaticView(object: PosterObject, width: number, height: number, hero: boolean): TileView {
    const main = mainOf(object);
    if (hero) return tileView(main, width / height, null, 1);
    const cover = Math.max(width / main.width, height / main.height);
    const motif = motifs.get(imageKey(main)) ?? null;
    const view = tileView(main, width / height, motif?.spot ?? null, Math.min(motif?.maxZoom ?? 1, Math.max(1, autoLimit / cover)));
    if (!motif || style !== "mosaik") return view;
    // Unten steht der Name im Foto, deshalb rückt das Motiv etwas über die Mitte.
    const visible = viewRect(view, main, width / height).height / main.height;
    return clampView({ ...view, y: view.y + CAPTION_SHIFT * visible }, main, width / height);
  }

  interface Slot {
    object: PosterObject;
    hero: boolean;
    /** Größe in Seitenpixeln */
    width: number;
    height: number;
    view: TileView;
    /** Vorschau, die für diese Größe reicht */
    url: string;
    /** Das Original, wenn die größte Vorschau für den Druck nicht reicht */
    original: string | null;
    name: string;
    detail: string;
  }

  function slotOf(object: PosterObject, hero: boolean, width: number, height: number): Slot {
    const main = mainOf(object);
    const own = settings.views[object.key + (hero ? HERO : "")];
    const view = own ? clampView(own, main, width / height) : automaticView(object, width, height, hero);
    const scale = Math.max(width / main.width, height / main.height) * view.zoom;
    const needed = Math.max(main.width, main.height) * Math.min(1, scale);
    const size = ([320, 720, 1600] as const).find((edge) => needed <= edge) ?? 3200;
    return {
      object,
      hero,
      width,
      height,
      view,
      url: previewUrl(main, size),
      original: needed > 3200 ? exportUrl(main, 0) : null,
      name: nameOf(object.project),
      detail: detailOf(object),
    };
  }

  interface Filled {
    hero: Slot | null;
    tiles: (Slot | null)[];
  }

  /** Was auf einer Seite steht. Kacheln anderer Seiten der Serie sind `null`. */
  function slotsOf(of: PosterSheet): Filled {
    const tiles: (Slot | null)[] = arrangement.tiles.map(() => null);
    for (const { rect, index } of of.tiles) {
      const object = arrangement.tiles[index];
      const own = onPage(of, rect);
      if (object) tiles[index] = slotOf(object, false, own.width, own.height);
    }
    const area = of.hero && onPage(of, of.hero);
    return { hero: arrangement.hero && area ? slotOf(arrangement.hero, true, area.width, area.height) : null, tiles };
  }
  const slotList = ({ hero, tiles }: Filled): Slot[] => [hero, ...tiles].filter((slot): slot is Slot => slot !== null);
  const slots = $derived(slotsOf(sheet));

  const loading = new Map<string, Promise<void>>();
  function fetchPhoto(url: string): Promise<void> {
    const running = loading.get(url);
    if (running) return running;
    if (photos.get(url) instanceof HTMLImageElement) return Promise.resolve();
    photos.set(url, "laedt");
    const started = loadImage(url)
      .then(
        (image) => void (closed || photos.set(url, image)),
        () => void (closed || photos.set(url, "fehlt")),
      )
      .finally(() => loading.delete(url));
    loading.set(url, started);
    return started;
  }
  $effect(() => {
    const urls = slotList(slots).map((slot) => slot.url);
    untrack(() => urls.filter((url) => !photos.has(url)).forEach((url) => void fetchPhoto(url)));
  });

  $effect(() => {
    const open = shown.filter((object) => !motifs.has(imageKey(mainOf(object))));
    untrack(() => open.forEach((object) => void findMotif(object.project, mainOf(object))));
  });
  async function findMotif(project: Project, main: ImageRef) {
    const key = imageKey(main);
    motifs.set(key, null);
    try {
      const found = project.kind === "solarsystem" ? await brightMotif(main) : await skyMotif(project, main);
      if (found && !closed) motifs.set(key, found);
    } catch {
      // Ohne Motiv bleibt es bei der Bildmitte. Lässt sich das Foto selbst nicht laden, meldet das die Kachel.
    }
  }
  async function skyMotif(project: Project, main: ImageRef): Promise<Motif | null> {
    const solution = solutions.get(main.id);
    if (!project.object || !solution) return null;
    const field = project.object.kind === "galaxy" ? await imageField(main.id) : null;
    return motifOf(project.object, resized(solution, main.width, main.height), field?.objects ?? []);
  }
  /** Mond, Sonne und Planeten haben keine Himmelskoordinaten: Der helle Fleck im Vorschaubild zeigt, wo sie stehen. */
  async function brightMotif(main: ImageRef): Promise<Motif | null> {
    const image = await loadImage(previewUrl(main, 320));
    const probe = document.createElement("canvas");
    probe.width = image.naturalWidth;
    probe.height = image.naturalHeight;
    const context = probe.getContext("2d", { willReadFrequently: true });
    if (!context) return null;
    context.drawImage(image, 0, 0);
    const spot = brightSpot(context.getImageData(0, 0, probe.width, probe.height).data, probe.width, probe.height);
    const factor = main.width / probe.width;
    return spot && { spot: { x: spot.x * factor, y: spot.y * factor, size: spot.size * factor }, maxZoom: MAX_TILE_ZOOM };
  }

  const nameOf = (project: Project) => title(project).name;
  function detailOf(object: PosterObject): string {
    const own = sums.get(object.key);
    if (own && own.seconds > 0) return duration(own.seconds);
    return title(object.project).code ?? "";
  }
  const tileOf = (slot: Slot, picture: HTMLImageElement | null): PosterTile => ({
    key: slot.object.key,
    name: slot.name,
    detail: slot.detail,
    picture,
    view: slot.view,
  });
  function shownPhoto({ url }: Slot): HTMLImageElement | null {
    const photo = photos.get(url);
    return photo instanceof HTMLImageElement ? photo : null;
  }

  /** Namen und Katalognummern stammen aus dem Objektkatalog, deshalb nennt das Poster seine Quellen. */
  const uses = $derived(
    new Set<Use>(
      shown.flatMap(({ project }) => (project.kind === "deepsky" && project.object ? [sourceOfObject(project.object)] : [])),
    ),
  );

  const stats = $derived.by(() => {
    const list: [string, string][] = [];
    const sum = counted ? total.sum : null;
    if (sum && sum.seconds > 0) {
      const own = sum.seconds >= 36_000 ? `${integer(sum.seconds / 3600)} h` : sum.seconds >= 3600 ? `${hours(sum.seconds)} h` : duration(sum.seconds);
      list.push([own, "Belichtung"], [integer(sum.count), sum.count === 1 ? "Aufnahme" : "Aufnahmen"]);
    }
    list.push([integer(shown.length), shown.length === 1 ? "Objekt" : "Objekte"]);
    if (sum && sum.nights > 0) list.push([integer(sum.nights), sum.nights === 1 ? "Nacht" : "Nächte"]);
    return list;
  });
  const text = $derived<PosterText>({
    title: settings.title.trim() || DEFAULT_TITLE,
    year: String(ready ?? ""),
    stats,
    copyright: author ? `© ${ready ?? ""} ${author}` : "",
    uses,
  });

  function paint(
    onto: HTMLCanvasElement,
    of: PosterSheet,
    own: Filled,
    words: PosterText,
    photoOf: (slot: Slot) => HTMLImageElement | null,
  ) {
    sizeCanvas(onto, of.page.width, of.page.height);
    const context = onto.getContext("2d");
    if (!context) throw new Error("Zeichenfläche nicht verfügbar");
    const tile = (slot: Slot | null) => slot && tileOf(slot, photoOf(slot));
    drawPoster(context, of, tile(own.hero), own.tiles.map(tile), words);
  }

  $effect(() => {
    if (!canvas || !shown.length) return;
    paint(canvas, sheet, slots, text, shownPhoto);
  });
  const waiting = $derived(slotList(slots).filter((slot) => photos.get(slot.url) === "laedt").length);

  // Anklicken wählt eine Kachel, Ziehen setzt sie an eine andere Stelle.
  let grip = $state.raw<{ key: string; x: number; y: number; moved: boolean; over: number | null } | null>(null);
  function pagePoint(event: PointerEvent): [number, number] {
    const rect = canvas!.getBoundingClientRect();
    return [((event.clientX - rect.left) * page.width) / rect.width, ((event.clientY - rect.top) * page.height) / rect.height];
  }
  function down(event: PointerEvent) {
    if (event.button !== 0 || !canvas) return;
    const hit = tileAt(sheet, ...pagePoint(event));
    const key = hit === "hero" ? arrangement.hero?.key : hit === null ? null : arrangement.tiles[hit]?.key;
    selected = key ?? null;
    if (!key) return;
    grip = { key, x: event.clientX, y: event.clientY, moved: false, over: null };
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  }
  function move(event: PointerEvent) {
    if (!grip) return;
    if (!(event.buttons & 1)) {
      grip = null;
      return;
    }
    const moved = grip.moved || Math.hypot(event.clientX - grip.x, event.clientY - grip.y) > 6;
    const hit = moved ? tileAt(sheet, ...pagePoint(event)) : null;
    grip = { ...grip, moved, over: typeof hit === "number" && grip.key !== arrangement.hero?.key ? hit : null };
  }
  function up() {
    const last = grip;
    grip = null;
    if (last?.moved && last.over !== null) reorder(last.key, last.over);
  }
  function reorder(key: string, index: number) {
    update({ order: moveTile(objects, arrangement, settings, key, index) });
    if (selected === key) choose(key);
  }

  const selectedSlot = $derived(slotList(slots).find((slot) => slot.object.key === selected) ?? null);
  /** Wählt ein Objekt und blättert in der Serie zu seiner Seite. */
  function choose(key: string) {
    selected = key;
    if (style !== "serie") return;
    const index = arrangement.tiles.findIndex((object) => object.key === key);
    const count = arrangement.tiles.length;
    part = Math.max(0, Array.from({ length: parts }, (_, at) => planPoster(page, style, count, heroAspect, at, footHeight)).findIndex((of) => of.tiles.some((tile) => tile.index === index)));
  }
  const selectedIndex = $derived(arrangement.tiles.findIndex((object) => object.key === selected));
  const viewKey = (slot: Slot) => slot.object.key + (slot.hero ? HERO : "");
  function rectOf(key: string | null | undefined) {
    if (!key) return null;
    if (key === arrangement.hero?.key) return sheet.hero && onPage(sheet, sheet.hero);
    const tile = sheet.tiles.find(({ index }) => arrangement.tiles[index]?.key === key);
    return tile ? onPage(sheet, tile.rect) : null;
  }
  const marks = $derived([
    { kind: "gewaehlt", rect: rectOf(selected) },
    { kind: "ziel", rect: grip?.over == null ? null : rectOf(arrangement.tiles[grip.over]?.key) },
  ]);
  const percent = (value: number, of: number) => `${(100 * value) / of}%`;

  function toggle(object: PosterObject, on: boolean) {
    const removed = settings.removed.filter((key) => key !== object.key);
    if (on) update({ removed });
    else update({ removed: [...removed, object.key], hero: settings.hero === object.key ? null : settings.hero });
    if (!on && selected === object.key) selected = null;
  }
  function setView(slot: Slot, view: TileView | null) {
    const views = { ...settings.views };
    if (view) views[viewKey(slot)] = view;
    else delete views[viewKey(slot)];
    update({ views });
  }
  /** Anderer Ordner, anderes Bild: Der eigene Ausschnitt passt dann nicht mehr. */
  function pick(slot: Slot, folder: string) {
    const views = { ...settings.views };
    delete views[slot.object.key];
    delete views[slot.object.key + HERO];
    update({ picks: { ...settings.picks, [slot.object.key]: folder }, views });
  }

  /** Was im Druck unter 150 dpi liegt, nach wirklicher Auflösung des Originals. */
  const soft = $derived.by(() => {
    const own = page.dpi;
    if (!own) return null;
    const dpi = ({ object, width, height, view }: Slot) => {
      const main = mainOf(object);
      return Math.min(own, own / (Math.max(width / main.width, height / main.height) * view.zoom));
    };
    const tiles = slots.tiles.filter((slot): slot is Slot => slot !== null);
    // Ein halbes dpi Luft, sonst meldet die Rundung Kacheln, die die App selbst auf 150 dpi begrenzt hat.
    const names = tiles.filter((slot) => dpi(slot) < 149.5).map((slot) => nameOf(slot.object.project));
    return { hero: slots.hero ? Math.round(dpi(slots.hero)) : null, names };
  });

  async function save() {
    if (ready === null || saving || !counted || !shown.length) return;
    saving = true;
    // Alles festhalten, bevor geladen wird: Was danach im Fenster passiert, gehört nicht mehr auf dieses Poster.
    const count = arrangement.tiles.length;
    const sheets = Array.from({ length: parts }, (_, index) => planPoster(page, style, count, heroAspect, index, footHeight));
    const filled = sheets.map(slotsOf);
    const words = text;
    const options = { file: target.file, dpi: page.dpi, quality: 0.96 };
    const name = `${fileStem(`${words.title} ${words.year}`)}_${target.id}_${stamp()}.${target.file}`;
    const scratch = document.createElement("canvas");
    /** Originale sind bis 30 Megapixel groß, sie bleiben nur für dieses Speichern geladen. */
    const originals = new Map<string, HTMLImageElement>();
    try {
      const all = filled.flatMap(slotList);
      await Promise.all([...new Set(all.filter((slot) => !slot.original).map((slot) => slot.url))].map(fetchPhoto));
      for (const url of new Set(all.flatMap((slot) => slot.original ?? []))) {
        const image = await loadImage(url).catch(() => null);
        if (image) originals.set(url, image);
      }
      if (closed) return;
      const photoOf = (slot: Slot) => (slot.original ? (originals.get(slot.original) ?? null) : shownPhoto(slot));
      const missing = [...new Set(all.filter((slot) => !photoOf(slot)).map((slot) => slot.name))];
      if (missing.length) {
        app.say(`Nicht gespeichert, diese Bilder ließen sich nicht laden: ${missing.join(", ")}`);
        return;
      }
      const draw = (index: number) => {
        paint(scratch, sheets[index]!, filled[index]!, words, photoOf);
        return scratch;
      };
      const paths = await app.attempt(() => saveSeries(sheets.length, draw, null, name, options));
      if (!paths) return;
      app.say(paths.length > 1 ? `${paths.length} Bilder gespeichert, das erste: ${paths[0]}` : `Gespeichert: ${paths[0]}`, "info");
    } finally {
      sizeCanvas(scratch, 0, 0);
      saving = false;
    }
  }

  async function copySources() {
    if (await app.attempt(() => navigator.clipboard.writeText(fullText(uses)).then(() => true))) {
      app.say("Quellen kopiert. Füge sie in die Bildbeschreibung ein.", "info");
    }
  }

  const listed = $derived([...shown, ...arrangement.removed]);
  const gone = $derived(new Set(arrangement.removed.map((object) => object.key)));
</script>

<svelte:window onkeydowncapture={(event) => dialogKey(event, () => (grip ? (grip = null) : onclose()))} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="poster-titel">
    <div class="bild">
      {#if problem}
        <p class="fehler">{problem}</p>
      {:else if !complete}
        <p class="laedt">Bilder des Jahres werden gesucht …</p>
      {:else if !shown.length}
        <p class="laedt">Kein Objekt ausgewählt. Setze rechts mindestens einen Haken.</p>
      {/if}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="flaeche"
        class:zieht={grip?.moved}
        inert={saving}
        hidden={!shown.length}
        onpointerdown={down}
        onpointermove={move}
        onpointerup={up}
        onpointercancel={() => (grip = null)}
      >
        <Blatt bind:canvas {page} visible={shown.length > 0} label="Jahresposter" />
        {#each marks as { kind, rect } (kind)}
          {#if rect}
            <div
              class="marke {kind}"
              style:left={percent(rect.x, page.width)}
              style:top={percent(rect.y, page.height)}
              style:width={percent(rect.width, page.width)}
              style:height={percent(rect.height, page.height)}
            ></div>
          {/if}
        {/each}
      </div>
      {#if waiting}<p class="warten">noch {waiting} {waiting === 1 ? "Bild" : "Bilder"} …</p>{/if}
      {#if parts > 1 && shown.length}
        <div class="blaettern">
          <button class="knopf" disabled={sheet.part === 0} onclick={() => (part = sheet.part - 1)} aria-label="Vorige Seite">‹</button>
          <span class="zahl">{sheet.part + 1} / {parts}</span>
          <button class="knopf" disabled={sheet.part >= parts - 1} onclick={() => (part = sheet.part + 1)} aria-label="Nächste Seite">›</button>
        </div>
      {/if}
    </div>

    <div class="seite" inert={saving}>
      <h2 id="poster-titel">Jahresposter</h2>
      <div class="zwei">
        <label class="feldzeile">
          <span>Jahr</span>
          <select class="feld" bind:value={year}>
            {#each years as entry (entry)}<option value={entry}>{entry}</option>{/each}
          </select>
        </label>
        <label class="feldzeile">
          <span>Überschrift</span>
          <input class="feld" maxlength="60" value={settings.title} oninput={(event) => update({ title: event.currentTarget.value })} />
        </label>
      </div>
      <label class="feldzeile">
        <span>Copyright</span>
        <input class="feld" bind:value={credit.name} onchange={() => void credit.save()} maxlength="80" placeholder="Dein Name" />
      </label>

      <p class="etikett">Ziel</p>
      <Zielwahl bind:value={targetId} allowed={TARGETS} bind:landscape {page} sharpness={null} onchange={() => (part = 0)} />
      {#if !target.print}
        <div class="optionen">
          <label><input type="radio" bind:group={phoneStyle} value="einzeln" onchange={() => (part = 0)} /> Ein Bild ohne Namen</label>
          <label>
            <input type="radio" bind:group={phoneStyle} value="serie" onchange={() => (part = 0)} />
            Serie mit Namen ({partsOf("serie", arrangement.tiles.length)} Bilder)
          </label>
        </div>
      {:else if soft}
        {#if soft.hero !== null && soft.hero < 200}
          <p class="warnung">Das Titelbild hat hier nur {soft.hero} dpi und wirkt weich. Nimm ein anderes oder ein kleineres Papier.</p>
        {/if}
        {#if soft.names.length}
          <p class="erklaerung">Unter 150 dpi, also etwas weich: {soft.names.join(", ")}.</p>
        {/if}
      {/if}

      {#if selectedSlot}
        {@const slot = selectedSlot}
        <section class="auswahl">
          <p class="name">{nameOf(slot.object.project)}</p>
          {#if slot.object.choices.length > 1}
            <label class="feldzeile">
              <span>Bild aus Ordner</span>
              <select class="feld" value={slot.object.project.name} onchange={(event) => pick(slot, event.currentTarget.value)}>
                {#each slot.object.choices as choice (choice.id)}<option value={choice.name}>{choice.name}</option>{/each}
              </select>
            </label>
          {/if}
          <Ausschnittwahl
            url={previewUrl(mainOf(slot.object), 720)}
            photo={mainOf(slot.object)}
            aspect={slot.width / slot.height}
            view={slot.view}
            onchange={(view) => setView(slot, view)}
          />
          <div class="knopfreihe">
            {#if slot.hero}
              <span class="erklaerung">Das ist das Titelbild.</span>
            {:else}
              <button class="knopf" onclick={() => update({ hero: slot.object.key })}>Als Titelbild</button>
              <button
                class="knopf"
                disabled={selectedIndex <= 0}
                onclick={() => reorder(slot.object.key, selectedIndex - 1)}
                title="Eine Stelle nach vorn"
              >
                ←
              </button>
              <button
                class="knopf"
                disabled={selectedIndex >= arrangement.tiles.length - 1}
                onclick={() => reorder(slot.object.key, selectedIndex + 1)}
                title="Eine Stelle nach hinten"
              >
                →
              </button>
            {/if}
            {#if settings.views[viewKey(slot)]}
              <button class="knopf" onclick={() => setView(slot, null)}>Ausschnitt automatisch</button>
            {/if}
            <button class="knopf" onclick={() => toggle(slot.object, false)}>Herausnehmen</button>
          </div>
        </section>
      {:else}
        <p class="erklaerung">Klick auf ein Bild für Ausschnitt und Titelbild, ziehen ändert die Reihenfolge.</p>
      {/if}

      <details open>
        <summary class="etikett">Objekte ({shown.length} von {objects.length})</summary>
        <div class="liste">
          {#each listed as object (object.key)}
            {@const name = nameOf(object.project)}
            {@const off = gone.has(object.key)}
            <div class="eintrag" class:weg={off}>
              <input type="checkbox" aria-label="{name} auf dem Poster" checked={!off} onchange={(event) => toggle(object, event.currentTarget.checked)} />
              <button class="wer" class:aktiv={selected === object.key} disabled={off} title="Ausschnitt und Platz ändern" onclick={() => choose(object.key)}>
                {name}
              </button>
              <span class="zahl">{object.key === arrangement.hero?.key ? "Titelbild" : detailOf(object)}</span>
            </div>
          {/each}
        </div>
        {#if settings.order.length}
          <button class="knopf" onclick={() => update({ order: [] })}>Wieder nach Datum ordnen</button>
        {/if}
      </details>

      {#if uses.size && style !== "einzeln"}
        <div class="quellen">
          <p class="erklaerung">{shortLine(uses)}</p>
          <button class="knopf" title="Voller Text mit Links für die Bildbeschreibung" onclick={copySources}>Quellen kopieren</button>
        </div>
      {/if}
      <div class="knoepfe">
        <button class="knopf" onclick={onclose}>Schließen</button>
        <button class="knopf haupt" onclick={save} disabled={saving || !counted || !shown.length}>
          {saving ? "Wird gezeichnet …" : parts > 1 ? `${parts} Bilder speichern …` : "Speichern …"}
        </button>
      </div>
    </div>
  </div>
</div>

<style>
  .hintergrund {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: grid;
    place-items: center;
    background: rgb(8 10 17 / 72%);
  }

  .dialog {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 360px;
    grid-template-rows: minmax(0, 1fr);
    gap: 24px;
    width: min(1320px, calc(100vw - 48px));
    height: calc(100vh - 48px);
    padding: 22px 24px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche-hell);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
  }

  .bild {
    position: relative;
    display: grid;
    place-items: center;
    height: 100%;
    min-height: 0;
    overflow: hidden;
    /* Dialoghöhe minus Innenabstand */
    --blatt-hoehe: calc(100vh - 48px - 46px);
  }

  .flaeche {
    position: relative;
    display: inline-grid;
    max-width: 100%;
    cursor: pointer;
    touch-action: none;
  }

  .flaeche[hidden] {
    display: none;
  }

  .flaeche.zieht {
    cursor: grabbing;
  }

  .marke {
    position: absolute;
    pointer-events: none;
  }

  .marke.gewaehlt {
    outline: 2px solid var(--gold);
    outline-offset: -2px;
  }

  .marke.ziel {
    background: rgb(210 174 109 / 32%);
    outline: 2px dashed var(--gold);
    outline-offset: -2px;
  }

  .laedt,
  .fehler {
    position: absolute;
    color: var(--grau);
  }

  .fehler {
    color: var(--rot);
  }

  .warten {
    position: absolute;
    left: 0;
    bottom: 0;
    color: var(--grau);
    font-size: 12px;
  }

  .blaettern {
    position: absolute;
    right: 0;
    bottom: 0;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px;
    border-radius: 6px;
    background: rgb(8 10 17 / 80%);
  }

  .seite {
    display: flex;
    flex-direction: column;
    gap: 8px;
    overflow-y: auto;
    padding-right: 4px;
  }

  .seite > :global(*) {
    flex-shrink: 0;
  }

  h2 {
    font: 400 24px/1.25 var(--serif);
  }

  .zwei {
    display: grid;
    grid-template-columns: 90px minmax(0, 1fr);
    gap: 10px;
  }

  .feldzeile {
    display: grid;
    gap: 3px;
    font-size: 13px;
  }

  .feld {
    width: 100%;
  }

  .etikett {
    margin-top: 6px;
  }

  .erklaerung,
  .warnung {
    color: var(--grau);
    font-size: 13px;
  }

  .warnung {
    color: var(--gold);
  }

  .optionen {
    display: grid;
    gap: 4px;
    font-size: 13px;
  }

  .auswahl {
    display: grid;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
  }

  .name {
    font: 400 18px/1.25 var(--serif);
  }

  .knopfreihe {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  details {
    padding-top: 4px;
    border-top: 1px solid var(--linie-hell);
  }

  summary {
    margin: 4px 0;
    cursor: pointer;
  }

  .liste {
    display: grid;
    margin-bottom: 8px;
  }

  .eintrag {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    gap: 8px;
    align-items: baseline;
    padding: 2px 0;
    font-size: 13px;
  }

  .liste .wer {
    overflow: hidden;
    text-align: left;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .liste .zahl {
    color: var(--grau);
    font-size: 12px;
  }

  .liste .wer:hover:not(:disabled),
  .liste .wer.aktiv {
    color: var(--gold);
  }

  .liste .weg .wer {
    color: var(--grau-dunkel);
    opacity: 1;
  }

  .quellen {
    display: grid;
    justify-items: start;
    gap: 8px;
    padding-top: 10px;
    border-top: 1px solid var(--linie-hell);
  }

  .knoepfe {
    position: sticky;
    bottom: 0;
    display: flex;
    justify-content: flex-end;
    gap: 12px;
    margin-top: auto;
    padding: 14px 0 2px;
    background: var(--flaeche-hell);
  }

  .haupt {
    border-color: var(--gold-matt);
    color: var(--gold);
  }
</style>
