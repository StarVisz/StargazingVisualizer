<script lang="ts">
  import { untrack } from "svelte";
  import { imageField } from "../lib/api";
  import { dialogKey, sizeCanvas } from "../lib/dialog";
  import { app, title } from "../lib/app.svelte";
  import { exportUrl, fileStem, loadImage, saveCanvas, stamp } from "../lib/export";
  import { duration, integer } from "../lib/format";
  import { CATEGORIES, type Category } from "../lib/labels/engine";
  import { type Prepared, prepareField } from "../lib/labels/prepare";
  import { fullText, shortLine, type Use } from "../lib/quellen";
  import { center as wcsCenter, resized } from "../lib/sky/wcs";
  import { type Annotations, type Density } from "../lib/tafeln/annotationen";
  import { collectInfo, fieldText, filterShares, nightLines, positionText, projectSteps } from "../lib/tafeln/inhalt";
  import { defaultFormat, FORMATS, type Format, type Kind, KINDS, makeStage, type Sheet, type Stage } from "../lib/tafeln/layout";
  import { circleCandidates, circleLabel, legendRows, otherObjects, overviewItems } from "../lib/tafeln/objekte";
  import { loadPanelFonts, NIGHT } from "../lib/tafeln/stil";
  import { drawPanel, type PanelContent, planPanel } from "../lib/tafeln/tafel";
  import { credit, readFacts, saveFacts } from "../lib/teilen/autor.svelte";
  import { safeMargin } from "../lib/teilen/seite";
  import { type Page, pageFor, PRINT_MARGIN, sharpness as sharpnessOf, type TargetId, targetOf } from "../lib/teilen/vorgaben";
  import type { ImageRow, Project, ProjectDetail } from "../lib/types";
  import Blatt from "./teilen/Blatt.svelte";
  import Zielwahl from "./teilen/Zielwahl.svelte";

  interface Props {
    project: Project;
    detail: ProjectDetail;
    image: ImageRow;
    folder: string | null;
    /** Mittlere Halbwertsbreite der Einzelaufnahmen, `null` ohne Messung */
    sharpness: string | null;
    onclose: () => void;
  }

  let { project, detail, image, folder, sharpness, onclose }: Props = $props();

  const heading = $derived(title(project));
  const object = $derived(project.object);
  const year = $derived((project.lastNight ?? new Date().toISOString()).slice(0, 4));

  let kind = $state<Kind>("vorlage");
  let format = $state<Format>("16:9");
  /** Exportziel, `null`: Bildschirmformat der Tafelart */
  let targetId = $state<TargetId | null>(null);
  let landscape = $state(false);
  let kindText = $state("");
  let code = $state("");
  let name = $state("");
  let aliases = $state("");
  const author = $derived(credit.name.trim());
  let factKeys = $state<string[]>(readFacts() ?? ["entfernung", "helligkeit", "sternbild", "belichtung"]);
  let picture = $state.raw<HTMLImageElement | null>(null);
  let loadError = $state<string | null>(null);
  let items = $state.raw<Prepared[]>([]);
  let markersOn = $state<string[]>([]);
  let names = $state(false);
  let density = $state<Density>("mittel");
  let outlines = $state(false);
  let grid = $state(false);
  let compass = $state(false);
  let scale = $state(false);
  let hidden = $state<Category[]>(["sterne"]);
  let limit = $state(24);
  let sections = $state({ exposure: true, others: true, nights: true, steps: true, notes: false });
  let zoom = $state(1);
  let center = $state<{ cx: number; cy: number } | null>(null);
  let canvas = $state<HTMLCanvasElement>();

  // Texte einmal aus Projekt und Katalog vorbelegen, danach gehören sie dem Nutzer, auch leer.
  let filled = false;
  $effect.pre(() => {
    if (filled) return;
    filled = true;
    kindText = heading.kind;
    name = heading.name;
    code = object?.code ?? heading.code ?? "";
    aliases = (object?.aliases ?? []).filter((alias) => alias !== code).slice(0, 2).join(" · ");
  });

  const info = $derived(
    collectInfo({ card: detail.card, object, image, images: detail.images, sessions: detail.sessions, sharpness }),
  );
  const candidates = $derived(circleCandidates(items));
  const wcs = $derived(picture && image.wcs ? resized(image.wcs, picture.naturalWidth, picture.naturalHeight) : null);
  const aspect = $derived(picture ? picture.naturalWidth / picture.naturalHeight : 16 / 9);
  const PRINTS: TargetId[] = ["druck-a4", "druck-a3", "druck-30x40"];
  /** Nur die Vorlage hat am Handy lesbare Schrift, die übrigen Tafeln gehen auf Papier. */
  const allowed = $derived<TargetId[]>(
    kind === "vorlage" ? ["handy", "instagram-4x5", "instagram-3x4", "instagram-9x16", ...PRINTS] : PRINTS,
  );
  const target = $derived(targetId ? targetOf(targetId) : null);
  const page = $derived(target ? pageFor(target, 1, 1, landscape) : null);
  /** Format, in dem wirklich gezeichnet wird: Ein Ziel bestimmt es selbst. */
  const shape = $derived<Format>(
    !target || !page ? format : kind === "vorlage" ? (page.width > page.height ? "16:9" : "4:5") : FORMATS[kind].includes("passend") ? "passend" : format,
  );
  const maxFacts = $derived(kind === "vorlage" ? (shape === "16:9" ? 6 : 4) : 8);

  const imageKey = $derived(`${image.id}:${image.modifiedMs}:${image.wcsSource ?? ""}:${Boolean(image.wcs)}`);

  let loadRun = 0;
  $effect(() => {
    void imageKey;
    const currentImage = untrack(() => image);
    const mine = ++loadRun;
    picture = null;
    items = [];
    loadError = null;
    void (async () => {
      try {
        await loadPanelFonts();
        if (mine !== loadRun) return;
        const loaded = await loadImage(exportUrl(currentImage, 0));
        if (mine !== loadRun) return;
        if (currentImage.wcs) {
          const field = await imageField(currentImage.id);
          if (mine !== loadRun) return;
          if (field) {
            items = prepareField(field, currentImage.wcs, loaded.naturalWidth, loaded.naturalHeight);
            markersOn = circleCandidates(items)
              .slice(0, 2)
              .map((item) => item.id);
          }
        }
        picture = loaded;
      } catch (error) {
        if (mine !== loadRun) return;
        const message = error instanceof Error && error.message ? error.message : String(error);
        loadError = message || "Bild ließ sich nicht laden.";
        app.say(loadError);
      }
    })();
    return () => {
      if (mine === loadRun) loadRun++;
    };
  });

  function chooseKind(next: Kind) {
    kind = next;
    format = defaultFormat(next, aspect);
    if (targetId && !PRINTS.includes(targetId) && next !== "vorlage") targetId = null;
    zoom = 1;
    center = null;
  }

  const totals = $derived(
    [
      detail.card.exposure.seconds > 0 ? duration(detail.card.exposure.seconds) : "",
      detail.card.nights > 1 ? `${detail.card.nights} Nächte` : detail.card.nights === 1 ? "1 Nacht" : "",
      detail.card.exposure.count > 0 ? `${integer(detail.card.exposure.count)} Aufnahmen` : "",
    ]
      .filter(Boolean)
      .join(" · "),
  );

  const setup = $derived.by(() => {
    const cameras = [...new Set(detail.sessions.map((row) => row.camera).filter(Boolean))];
    const exposures = [...new Set(detail.sessions.map((row) => row.exposureS))].toSorted((a, b) => a - b);
    const gains = [...new Set(detail.sessions.map((row) => row.gain).filter((gain) => gain != null))];
    return [
      cameras.join(", "),
      exposures.length ? `${exposures.map((value) => integer(value)).join("/")} s` : "",
      gains.length === 1 ? `Gain ${gains[0]}` : "",
    ]
      .filter(Boolean)
      .join(" · ");
  });

  /** Am Handy ist die Schrift der Vorlage um diesen Faktor größer. */
  const PHONE_TEXT = 1.45;

  /** Tafelpixel auf Seitenpixel: Maßstab und Ursprung. Die Vorlage füllt die Seite, andere Tafeln stehen mittig darauf. */
  function sheetOf(onto: Page): { scale: number; sheet: Sheet } {
    const upright = onto.width <= onto.height;
    const width = upright ? 1080 / (onto.dpi ? 1 : PHONE_TEXT) : 1920;
    const scale = onto.trim.width / width;
    const strip = (top: boolean) =>
      onto.covered.filter((rect) => rect.y <= onto.trim.y === top).reduce((sum, rect) => sum + rect.height, 0) / scale;
    return { scale, sheet: { width, height: onto.trim.height / scale, bleed: onto.bleed / scale, top: strip(true), bottom: strip(false), margin: safeMargin(onto) / scale } };
  }

  const measure = document.createElement("canvas").getContext("2d");
  /** Raster, Bühne, Inhalt und Einzeichnungen; ändert sich etwas davon, wird neu gezeichnet. */
  const plan = $derived.by(() => {
    if (!picture) return null;
    const width = picture.naturalWidth;
    const height = picture.naturalHeight;
    if (!measure) return null;
    const content: PanelContent = {
      texts: { kind: kindText, code, name, aliases, copyright: author ? `© ${year} ${author}` : "" },
      object,
      facts: info.filter((row) => factKeys.includes(row.key)).slice(0, maxFacts),
      info,
      shares: filterShares(detail.card),
      nights: nightLines(detail.sessions),
      steps: projectSteps(image, detail.images),
      notes: sections.notes ? detail.notes : "",
      totals,
      setup,
      others: [],
      legend: [],
      summary: "",
      sections,
    };
    // Erst ohne Legende planen, um die Bühne zu kennen; die Legende hängt davon ab, was auf der Bühne liegt.
    const fitted = page && kind === "vorlage" ? sheetOf(page) : null;
    const sheet = fitted?.sheet ?? null;
    const markable =
      names || outlines ? items.filter((item) => !hidden.includes(item.category)) : candidates.filter((item) => markersOn.includes(item.id));
    let layout = planPanel(measure, kind, shape, aspect, content, sheet, markable);
    let stage = makeStage(layout.stage, width, height, zoom, center);
    const numbered = kind === "uebersicht" ? overviewItems(items, stage, hidden, limit) : [];
    if (kind === "uebersicht") {
      content.legend = legendRows(numbered);
      layout = planPanel(measure, kind, shape, aspect, content, sheet);
      stage = makeStage(layout.stage, width, height, zoom, center);
      const position = object ? ([object.ra, object.dec] as const) : wcs ? wcsCenter(wcs) : null;
      content.summary = [
        position ? positionText(position[0], position[1]) : "",
        image.field ? fieldText(image.field[0], image.field[1]) : "",
        `${numbered.length} Objekte`,
      ]
        .filter(Boolean)
        .join(" · ");
    }
    content.others = otherObjects(items, stage, object?.id ?? null);
    const annotations: Annotations = {
      wcs,
      items,
      circles:
        kind === "uebersicht"
          ? []
          : candidates
              .filter((item) => markersOn.includes(item.id))
              .map((item) => ({ id: item.id, x: item.x, y: item.y, size: item.size, label: circleLabel(item) })),
      names: kind !== "uebersicht" && names,
      density,
      outlines: kind !== "uebersicht" && outlines,
      hidden,
      numbered,
      grid,
      compass,
      scale,
      emphasis: page && !page.dpi ? 1.5 : 1,
    };
    const place = { scale: 1, x: 0, y: 0 };
    if (page && fitted) Object.assign(place, { scale: fitted.scale, x: page.trim.x, y: page.trim.y });
    else if (page) {
      const margin = PRINT_MARGIN * Math.min(page.trim.width, page.trim.height);
      place.scale = Math.min((page.trim.width - 2 * margin) / layout.width, (page.trim.height - 2 * margin) / layout.height);
      place.x = page.trim.x + (page.trim.width - layout.width * place.scale) / 2;
      place.y = page.trim.y + (page.trim.height - layout.height * place.scale) / 2;
    }
    return { layout, stage, content, annotations, place };
  });

  /** Quellen der Daten, die gerade auf der Tafel stehen */
  let uses = $state.raw<Use[]>([]);

  $effect(() => {
    if (!picture || !plan || !canvas) return;
    sizeCanvas(canvas, page?.width ?? plan.layout.width, page?.height ?? plan.layout.height);
    const context = canvas.getContext("2d");
    if (!context) return;
    context.fillStyle = NIGHT;
    context.fillRect(0, 0, canvas.width, canvas.height);
    const { place } = plan;
    context.setTransform(place.scale, 0, 0, place.scale, place.x, place.y);
    uses = drawPanel(context, kind, shape, plan.layout, plan.stage, picture, plan.content, plan.annotations);
    context.resetTransform();
  });

  /** Schärfe des Fotos auf der Seite, dafür die Bühne in Seitenpixeln. */
  const quality = $derived.by(() => {
    if (!page || !plan) return null;
    const { place, stage } = plan;
    const { rect } = stage;
    const onPage: Stage = {
      ...stage,
      scale: stage.scale * place.scale,
      rect: {
        x: place.x + rect.x * place.scale,
        y: place.y + rect.y * place.scale,
        width: rect.width * place.scale,
        height: rect.height * place.scale,
      },
    };
    return sharpnessOf(page, onPage);
  });
  /** Kleinste Schrift der Tafel (11 px) im Druck in Punkt. Unter 5 pt ist sie kaum noch zu lesen. */
  const smallest = $derived(page?.dpi && plan && kind !== "vorlage" ? (11 * plan.place.scale * 72) / page.dpi : null);

  $effect(() => {
    saveFacts(factKeys);
  });

  function pan(dx: number, dy: number) {
    if (!plan) return;
    const perPixel = plan.stage.scale * plan.place.scale;
    center = { cx: plan.stage.cx - dx / perPixel, cy: plan.stage.cy - dy / perPixel };
  }

  const SUFFIX: Record<Kind, string> = {
    vorlage: "infotafel",
    seitenleiste: "seitenleiste",
    datenblatt: "datenblatt",
    uebersicht: "uebersicht",
  };

  async function store() {
    if (!picture || !plan || !canvas) return;
    const size = targetId ? `_${targetId}` : kind === "vorlage" ? `_${format === "16:9" ? "16x9" : "4x5"}` : kind === "seitenleiste" && format === "16:9" ? "_16x9" : "";
    const file = `${fileStem(name || project.name)}_${SUFFIX[kind]}${size}_${stamp()}.${target?.file ?? "png"}`;
    const sheet = canvas;
    const path = await app.attempt(() => saveCanvas(sheet, folder, file, { file: target?.file, dpi: page?.dpi, quality: 0.96 }));
    if (path) app.say(`Gespeichert: ${path}`, "info");
  }

  async function copySources() {
    if (await app.attempt(() => navigator.clipboard.writeText(fullText(uses)).then(() => true))) {
      app.say("Quellen kopiert. Füge sie in die Bildbeschreibung ein.", "info");
    }
  }

  const toggle = <T,>(list: T[], value: T) => (list.includes(value) ? list.filter((other) => other !== value) : [...list, value]);
  const FORMAT_LABELS: Record<Format, string> = { "16:9": "16:9", "4:5": "4:5", passend: "passend zum Bild" };
</script>

<svelte:window onkeydowncapture={(event) => dialogKey(event, onclose)} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="tafel-titel">
    <div class="bild">
      <Blatt bind:canvas {page} visible={Boolean(picture)} onpan={pan} label={`Infotafel ${kind}`} />
      {#if loadError}
        <p class="fehler">{loadError}</p>
      {:else if !picture}
        <p class="laedt">Bild wird geladen …</p>
      {/if}
      {#if plan && !page}<p class="masse">{plan.layout.width} × {plan.layout.height} px</p>{/if}
    </div>
    <div class="seite">
      <h2 id="tafel-titel">Infotafel</h2>
      <div class="arten" role="radiogroup" aria-label="Tafelart">
        {#each KINDS as [value, label, hint] (value)}
          <button class="art" class:aktiv={kind === value} role="radio" aria-checked={kind === value} title={hint} onclick={() => chooseKind(value)}>
            {label}
          </button>
        {/each}
      </div>
      <p class="erklaerung">{KINDS.find(([value]) => value === kind)?.[2]}</p>
      {#if FORMATS[kind].length > 1}
        <div class="optionen">
          {#each FORMATS[kind] as value (value)}
            <label>
              <input
                type="radio"
                name="tafel-format"
                {value}
                checked={!targetId && format === value}
                onchange={() => ((format = value), (targetId = null), (zoom = 1), (center = null))}
              />
              {FORMAT_LABELS[value]}
            </label>
          {/each}
        </div>
      {/if}
      <details open={targetId !== null}>
        <summary class="etikett">{kind === "vorlage" ? "Für Handy, Instagram und Druck" : "Für den Druck"}</summary>
        <div class="ziel">
          <Zielwahl bind:value={targetId} {allowed} bind:landscape {page} sharpness={quality} onchange={() => ((zoom = 1), (center = null))} />
          {#if smallest !== null && smallest < 5}
            <p class="erklaerung">
              Die kleinste Schrift wäre nur {smallest.toLocaleString("de-DE", { maximumFractionDigits: 1 })} pt hoch und kaum lesbar. Nimm
              ein größeres Papier oder drehe die Seite.
            </p>
          {/if}
          {#if targetId && FORMATS[kind].length === 1}
            <button class="knopf" onclick={() => (targetId = null)}>Zurück zum Bildschirmformat</button>
          {/if}
        </div>
      </details>
      <label class="zeile">
        <span class="etikett">Zoom (Ausschnitt mit der Maus verschieben)</span>
        <input type="range" min="1" max="4" step="0.05" bind:value={zoom} />
      </label>

      <details open>
        <summary class="etikett">Texte</summary>
        <label class="feldzeile"><span>Art</span><input class="feld" bind:value={kindText} /></label>
        <label class="feldzeile"><span>Kennung</span><input class="feld" bind:value={code} /></label>
        <label class="feldzeile"><span>Name</span><input class="feld" bind:value={name} /></label>
        <label class="feldzeile"><span>Weitere</span><input class="feld" bind:value={aliases} /></label>
        <label class="feldzeile"><span>Copyright</span><input class="feld" bind:value={credit.name} onchange={() => void credit.save()} maxlength="80" placeholder="Dein Name" /></label>
      </details>

      {#if kind === "vorlage" || kind === "seitenleiste"}
        <details open>
          <summary class="etikett">Angaben (höchstens {maxFacts})</summary>
          <div class="optionen">
            {#each info as row (row.key)}
              <label title={row.value}>
                <input
                  type="checkbox"
                  checked={factKeys.includes(row.key)}
                  disabled={!factKeys.includes(row.key) && info.filter((other) => factKeys.includes(other.key)).length >= maxFacts}
                  onchange={() => (factKeys = toggle(factKeys, row.key))}
                />
                {row.label}
              </label>
            {/each}
          </div>
        </details>
      {/if}

      {#if kind === "seitenleiste" || kind === "datenblatt"}
        <details open>
          <summary class="etikett">Abschnitte</summary>
          <div class="optionen">
            {#if kind === "seitenleiste"}
              <label><input type="checkbox" bind:checked={sections.exposure} /> Aufnahme</label>
              <label><input type="checkbox" bind:checked={sections.others} /> Im Bildfeld</label>
            {:else}
              <label><input type="checkbox" bind:checked={sections.nights} /> Nächte</label>
              <label><input type="checkbox" bind:checked={sections.steps} /> Bearbeitung</label>
              <label title={detail.notes ? "" : "Keine Notizen im Projekt"}>
                <input type="checkbox" bind:checked={sections.notes} disabled={!detail.notes.trim()} /> Notizen
              </label>
            {/if}
          </div>
        </details>
      {/if}

      <details open>
        <summary class="etikett">Einzeichnungen</summary>
        {#if !image.wcs}
          <p class="erklaerung">Ohne Himmelskoordinaten gibt es nur Texte. Koordinaten bestimmt die App auf der Projektseite.</p>
        {:else}
          <div class="optionen">
            <label><input type="checkbox" bind:checked={grid} /> Koordinatengitter</label>
            <label><input type="checkbox" bind:checked={compass} /> Kompass</label>
            <label><input type="checkbox" bind:checked={scale} /> Maßstab</label>
            {#if kind !== "uebersicht"}
              <label><input type="checkbox" bind:checked={names} /> Namen</label>
              <label><input type="checkbox" bind:checked={outlines} /> Umrisse</label>
            {/if}
          </div>
          {#if kind !== "uebersicht" && names}
            <div class="optionen">
              {#each ["wenige", "mittel", "viele"] as const as value (value)}
                <label><input type="radio" bind:group={density} {value} /> {value}</label>
              {/each}
            </div>
          {/if}
          {#if kind === "uebersicht"}
            <div class="optionen">
              {#each [12, 24, 36] as value (value)}
                <label><input type="radio" bind:group={limit} {value} /> {value} Objekte</label>
              {/each}
            </div>
          {/if}
          {#if kind === "uebersicht" || names}
            <div class="optionen">
              {#each CATEGORIES as [category, label] (category)}
                <label>
                  <input type="checkbox" checked={!hidden.includes(category)} onchange={() => (hidden = toggle(hidden, category))} />
                  {label}
                </label>
              {/each}
            </div>
          {/if}
          {#if kind !== "uebersicht" && candidates.length}
            <p class="unter">Kreise</p>
            <div class="optionen">
              {#each candidates as item (item.id)}
                <label>
                  <input type="checkbox" checked={markersOn.includes(item.id)} onchange={() => (markersOn = toggle(markersOn, item.id))} />
                  {"object" in item.source ? item.source.object.code : item.name}
                </label>
              {/each}
            </div>
          {/if}
        {/if}
      </details>

      {#if picture && uses.length}
        <div class="quellen">
          <p class="erklaerung">{shortLine(uses)}</p>
          <button class="knopf" title="Voller Text mit Links für die Bildbeschreibung" onclick={copySources}>Quellen kopieren</button>
        </div>
      {/if}
      <div class="knoepfe">
        <button class="knopf" onclick={onclose}>Schließen</button>
        <button class="knopf haupt" onclick={store} disabled={!picture || !plan}>Speichern …</button>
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
    grid-template-columns: minmax(0, 1fr) 340px;
    grid-template-rows: minmax(0, 1fr);
    gap: 24px;
    width: min(1360px, calc(100vw - 48px));
    height: min(860px, calc(100vh - 60px));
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
    --blatt-hoehe: calc(min(860px, 100vh - 60px) - 48px);
  }

  .ziel {
    display: grid;
    justify-items: start;
    gap: 8px;
    margin-bottom: 6px;
  }


  .laedt,
  .fehler {
    position: absolute;
    color: var(--grau);
  }

  .fehler {
    color: var(--rot);
  }

  .masse {
    position: absolute;
    right: 0;
    bottom: 0;
    color: var(--grau);
    font-size: 12px;
  }

  .seite {
    display: flex;
    flex-direction: column;
    gap: 8px;
    overflow-y: auto;
    padding-right: 4px;
  }

  /* Die Spalte rollt, ihre Zeilen dürfen dabei nicht zusammengedrückt werden. */
  .seite > :global(*) {
    flex-shrink: 0;
  }

  h2 {
    font: 400 24px/1.25 var(--serif);
  }

  .arten {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .art {
    padding: 6px 8px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    background: none;
    color: var(--creme);
    font-size: 13px;
    cursor: pointer;
  }

  .art.aktiv {
    border-color: var(--gold-matt);
    color: var(--gold);
  }

  .erklaerung {
    color: var(--grau);
    font-size: 13px;
  }

  details {
    display: grid;
    gap: 6px;
    padding-top: 4px;
    border-top: 1px solid var(--linie-hell);
  }

  summary {
    margin: 4px 0;
    cursor: pointer;
  }

  .unter {
    margin-top: 6px;
    color: var(--grau);
    font-size: 12px;
  }

  .optionen {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    margin-bottom: 4px;
    font-size: 13px;
  }

  .zeile {
    display: grid;
    gap: 4px;
  }

  .feldzeile {
    display: grid;
    gap: 3px;
    margin-bottom: 4px;
    font-size: 13px;
  }

  .feld {
    width: 100%;
  }

  .quellen {
    display: grid;
    justify-items: start;
    gap: 8px;
    padding-top: 10px;
    border-top: 1px solid var(--linie-hell);
  }

  .knoepfe {
    display: flex;
    justify-content: flex-end;
    gap: 12px;
    margin-top: auto;
    padding-top: 14px;
  }

  .haupt {
    border-color: var(--gold-matt);
    color: var(--gold);
  }
</style>
