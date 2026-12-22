<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { lightSummaries } from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import { align, type Affine } from "../lib/compare";
  import { dialogKey, sizeCanvas } from "../lib/dialog";
  import { exportUrl, fileStem, loadImage, saveCanvas, stamp } from "../lib/export";
  import { duration, frameCount, longDate } from "../lib/format";
  import { fullText, shortLine, sourceOfObject, type Use } from "../lib/quellen";
  import { loadPanelFonts } from "../lib/tafeln/stil";
  import { credit } from "../lib/teilen/autor.svelte";
  import { type Page, pageFor, sharpness, type TargetId, targetOf } from "../lib/teilen/vorgaben";
  import type { ImageRow, Project } from "../lib/types";
  import { versionName, versionOf } from "../lib/vergleich/fassung";
  import { commonArea, paneAt, type Point } from "../lib/vergleich/flaeche";
  import { compareFoot, type CompareStyle, type CompareText, drawCompare, paneScale, planCompare, type SideText } from "../lib/vergleich/zeichnen";
  import Blatt from "./teilen/Blatt.svelte";
  import Zielwahl from "./teilen/Zielwahl.svelte";

  export interface Edition {
    image: ImageRow;
    /** Ordner, in dem die Fassung liegt */
    project: Project;
  }

  interface Props {
    first: Edition;
    second: Edition;
    /** Alle Ordner des Objekts: Liegen im eigenen keine Aufnahmen, zählen die der anderen */
    members: number[];
    folder: string | null;
    onclose: () => void;
  }

  let { first, second, members, folder, onclose }: Props = $props();

  const TARGETS: TargetId[] = ["instagram-4x5", "instagram-3x4", "instagram-9x16", "druck-a4", "druck-a3", "druck-30x40"];
  const SCREEN: Page = {
    width: 1920,
    height: 1080,
    bleed: 0,
    trim: { x: 0, y: 0, width: 1920, height: 1080 },
    dpi: null,
    covered: [],
  };

  // Links steht die ältere Fassung. Der Dialog gehört zu genau einem Paar, der Anfangswert genügt.
  // svelte-ignore state_referenced_locally
  let swapped = $state(versionOf(first.image).date > versionOf(second.image).date);
  const left = $derived(swapped ? second : first);
  const right = $derived(swapped ? first : second);

  let style = $state<CompareStyle>("neben");
  let targetId = $state<TargetId | null>(null);
  let landscape = $state(false);
  let zoom = $state(1);
  let center = $state.raw<Point | null>(null);
  let split = $state(0.5);
  let headline = $state("");
  const author = $derived(credit.name.trim());
  // svelte-ignore state_referenced_locally
  let name = $state(title(first.project).name);
  let problem = $state<string | null>(null);
  let canvas = $state<HTMLCanvasElement>();
  const blank = (): SideText => ({ main: "", date: "", detail: "" });
  /** Texte je Fassung, vorbelegt aus den Einzelaufnahmen, danach gehören sie dem Nutzer. */
  let texts = $state<Record<number, SideText>>({});
  const textOf = (edition: Edition) => texts[edition.image.id] ?? blank();

  async function describe({ image, project }: Edition): Promise<SideText> {
    const { date, untilNight } = versionOf(image);
    const [own, all] = await lightSummaries([
      { projects: [project.id], to: untilNight },
      { projects: members, to: untilNight },
    ]);
    const sum = own?.count ? own : all;
    const counted = sum?.count ? [frameCount(sum.count), sum.nights === 1 ? "1 Nacht" : `${sum.nights} Nächte`] : [];
    const program = image.program?.split(" ")[0];
    return {
      main: sum && sum.seconds > 0 ? duration(sum.seconds) : versionName(image),
      date: longDate(date),
      detail: [...counted, ...(program ? [program] : [])].join(" · "),
    };
  }
  untrack(() => {
    for (const edition of [first, second]) {
      // Ohne Summen bleiben die Felder trotzdem da, der Nutzer kann sie selbst ausfüllen.
      const fallback = { main: versionName(edition.image), date: longDate(versionOf(edition.image).date), detail: "" };
      void app.attempt(() => describe(edition)).then((text) => (texts[edition.image.id] = text ?? fallback));
    }
  });

  interface Pair {
    a: HTMLImageElement;
    b: HTMLImageElement;
    /** `second` in Pixeln von `first` */
    transform: Affine;
    area: Point[];
  }
  let pair = $state.raw<Pair | null>(null);
  let closed = false;
  onDestroy(() => (closed = true));
  untrack(() => {
    void (async () => {
      try {
        const [a, b] = await Promise.all([
          loadImage(exportUrl(first.image, 0)),
          loadImage(exportUrl(second.image, 0)),
          loadPanelFonts(),
        ]);
        if (closed) return;
        const sizeA: [number, number] = [a.naturalWidth, a.naturalHeight];
        const sizeB: [number, number] = [b.naturalWidth, b.naturalHeight];
        const own = first.image.wcs && second.image.wcs ? align(first.image.wcs, sizeA, second.image.wcs, sizeB) : null;
        const area = own ? commonArea(sizeA, own.transform, sizeB) : [];
        if (!own || !area.length) problem = "Die beiden Bilder zeigen keinen gemeinsamen Himmelsausschnitt.";
        else pair = { a, b, transform: own.transform, area };
      } catch (error) {
        if (!closed) problem = error instanceof Error && error.message ? error.message : String(error);
      }
    })();
  });

  const target = $derived(targetId ? targetOf(targetId) : null);
  const page = $derived(target ? pageFor(target, 1, 1, landscape) : SCREEN);
  const ruler = document.createElement("canvas").getContext("2d");
  /** Die Fußzeile mit allen Quellen und Lizenzadressen bestimmt, wie hoch die Bilder werden. */
  const sheet = $derived.by(() => planCompare(page, style, ruler && pair ? compareFoot(ruler, page, style, text).height : 0));
  const pane = $derived.by(() => {
    const rect = sheet.panes[0]!;
    return pair ? paneAt(pair.area, rect.width / rect.height, zoom, center) : null;
  });

  /** Name und Nummer stammen aus dem Objektkatalog. */
  const code = $derived(title(first.project).code ?? "");
  const named = $derived(Boolean(name.trim() || (style === "neben" && code)));
  const uses = $derived(new Set<Use>(first.project.object && named ? [sourceOfObject(first.project.object)] : []));
  const year = $derived(versionOf(right.image).date.slice(0, 4));
  const text = $derived<CompareText>({
    name,
    code,
    headline: headline.trim(),
    left: textOf(left),
    right: textOf(right),
    copyright: author ? `© ${year} ${author}` : "",
    uses,
  });

  $effect(() => {
    if (!canvas || !pair || !pane) return;
    sizeCanvas(canvas, page.width, page.height);
    const context = canvas.getContext("2d");
    if (!context) return;
    const own = { picture: pair.a, transform: [1, 0, 0, 1, 0, 0] as Affine };
    const other = { picture: pair.b, transform: pair.transform };
    drawCompare(context, sheet, swapped ? [other, own] : [own, other], pane, text, split);
  });

  /** Schärfe nach der gröberen der beiden Fassungen. */
  const quality = $derived.by(() => {
    if (!target || !pair || !pane) return null;
    const rect = sheet.panes[0]!;
    const [a, b, c, d] = pair.transform;
    const coarser = Math.max(1, Math.sqrt(Math.abs(a * d - b * c)));
    const onPage = {
      x: page.trim.x + rect.x * sheet.scale,
      y: page.trim.y + rect.y * sheet.scale,
      width: rect.width * sheet.scale,
      height: rect.height * sheet.scale,
    };
    return sharpness(page, { rect: onPage, scale: paneScale(sheet, pane) * coarser, cx: pane.cx, cy: pane.cy });
  });

  function pan(dx: number, dy: number) {
    if (!pane) return;
    const scale = paneScale(sheet, pane);
    center = [pane.cx - dx / scale, pane.cy - dy / scale];
  }

  async function save() {
    if (!canvas || !pair) return;
    const own = canvas;
    const file = `${fileStem(name || first.project.name)}_vergleich_${targetId ?? "16x9"}_${stamp()}.${target?.file ?? "png"}`;
    const path = await app.attempt(() => saveCanvas(own, folder, file, { file: target?.file, dpi: page.dpi, quality: 0.96 }));
    if (path) app.say(`Gespeichert: ${path}`, "info");
  }

  async function copySources() {
    if (await app.attempt(() => navigator.clipboard.writeText(fullText(uses)).then(() => true))) {
      app.say("Quellen kopiert. Füge sie in die Bildbeschreibung ein.", "info");
    }
  }
</script>

<svelte:window onkeydowncapture={(event) => dialogKey(event, onclose)} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="vergleichstafel-titel">
    <div class="bild">
      <Blatt bind:canvas {page} visible={Boolean(pair && pane)} onpan={pan} label="Vergleichstafel" />
      {#if problem}
        <p class="fehler">{problem}</p>
      {:else if !pair}
        <p class="laedt">Bilder werden in voller Auflösung geladen …</p>
      {/if}
    </div>
    <div class="seite">
      <h2 id="vergleichstafel-titel">Vergleichstafel</h2>
      <div class="optionen">
        <label><input type="radio" bind:group={style} value="neben" /> Nebeneinander</label>
        <label><input type="radio" bind:group={style} value="geteilt" /> Geteiltes Bild</label>
      </div>
      {#if style === "geteilt"}
        <label class="zeile">
          <span>Trennlinie</span>
          <input type="range" min="0.2" max="0.8" step="0.01" bind:value={split} />
        </label>
      {/if}
      <label class="zeile">
        <span>Zoom (Ausschnitt mit der Maus verschieben)</span>
        <input type="range" min="1" max="6" step="0.05" bind:value={zoom} />
      </label>

      <p class="etikett">Ziel</p>
      <label class="haken">
        <input type="radio" name="vergleich-bildschirm" checked={targetId === null} onchange={() => (targetId = null)} />
        Bildschirm 16:9 (1920 × 1080 px)
      </label>
      <Zielwahl bind:value={targetId} allowed={TARGETS} bind:landscape page={target ? page : null} sharpness={quality} />

      <p class="etikett">Texte</p>
      <label class="feldzeile"><span>Name</span><input class="feld" bind:value={name} /></label>
      {#if style === "neben" && !sheet.upright}
        <label class="feldzeile">
          <span>Überschrift rechts oben</span>
          <input class="feld" bind:value={headline} placeholder="z. B. Mehr Belichtung, weniger Rauschen" />
        </label>
      {/if}
      {#each [["Links", left], ["Rechts", right]] as const as [side, edition] (edition.image.id)}
        {#if texts[edition.image.id]}
          <fieldset>
            <legend>{side}: {versionName(edition.image)}</legend>
            <input class="feld" aria-label="{side}: Belichtung" bind:value={texts[edition.image.id]!.main} />
            <input class="feld" aria-label="{side}: Datum" bind:value={texts[edition.image.id]!.date} />
            {#if style === "neben"}
              <input class="feld" aria-label="{side}: Angaben" bind:value={texts[edition.image.id]!.detail} />
            {/if}
          </fieldset>
        {/if}
      {/each}
      <p class="erklaerung">
        Die Belichtung zählt alle Einzelaufnahmen bis zum Tag der Fassung. Hast du weniger gestapelt, ändere sie hier.
      </p>
      <button class="knopf" onclick={() => (swapped = !swapped)}>Seiten tauschen</button>
      <label class="feldzeile"><span>Copyright</span><input class="feld" bind:value={credit.name} onchange={() => void credit.save()} maxlength="80" placeholder="Dein Name" /></label>

      {#if uses.size}
        <div class="quellen">
          <p class="erklaerung">{shortLine(uses)}</p>
          <button class="knopf" title="Voller Text mit Links für die Bildbeschreibung" onclick={copySources}>Quellen kopieren</button>
        </div>
      {/if}
      <div class="knoepfe">
        <button class="knopf" onclick={onclose}>Zurück</button>
        <button class="knopf haupt" onclick={save} disabled={!pair || !pane}>Speichern …</button>
      </div>
    </div>
  </div>
</div>

<style>
  .hintergrund {
    position: fixed;
    inset: 0;
    z-index: 21;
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

  .laedt,
  .fehler {
    position: absolute;
    color: var(--grau);
  }

  .fehler {
    color: var(--rot);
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

  .etikett {
    margin-top: 6px;
  }

  .optionen {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: 13px;
  }

  .haken,
  .zeile {
    font-size: 13px;
  }

  .zeile,
  .feldzeile {
    display: grid;
    gap: 3px;
    font-size: 13px;
  }

  fieldset {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    border: 0;
  }

  legend {
    margin-bottom: 3px;
    padding: 0;
    color: var(--grau);
    font-size: 13px;
  }

  .feld {
    width: 100%;
  }

  .erklaerung {
    color: var(--grau);
    font-size: 13px;
  }

  .seite > .knopf {
    justify-self: start;
    align-self: start;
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
