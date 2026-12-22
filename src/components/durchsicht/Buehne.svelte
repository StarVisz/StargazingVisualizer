<script lang="ts">
  import type { Trail } from "../../lib/types";

  interface Props {
    src: string;
    /** Spuren in Pixeln der Datei, Zeilen von oben gezählt */
    trails: Trail[];
    /** Größe der Datei, `null`, solange sie nicht bekannt ist */
    file: { width: number; height: number } | null;
    label: string;
  }

  let { src, trails, file, label }: Props = $props();

  const MAX_SCALE = 8;

  let width = $state(0);
  let height = $state(0);
  // Seestar-Aufnahmen: Farbbild halber Größe. Die wahre Größe kommt mit dem ersten geladenen Bild.
  let image = $state.raw({ width: 1080, height: 1920 });
  let shown = $state("");
  /** Adresse, die sich nicht laden ließ. Beim Blättern gilt der Fehler nicht mehr. */
  let broken = $state<string | null>(null);
  /** Bildschirmpunkte je Bildpunkt, `null`: füllt die Fläche */
  let zoom = $state<number | null>(null);
  let center = $state.raw<{ x: number; y: number } | null>(null);
  let dragging = $state(false);

  const cover = $derived(Math.max(width / image.width, height / image.height) || 1);
  const failed = $derived(broken === src);
  const contain = $derived(Math.min(width / image.width, height / image.height) || 1);
  const scale = $derived(zoom ?? cover);

  const points = $derived(file ? trails.map((trail) => toImage(trail, file)) : []);
  /** Ohne eigene Wahl des Nutzers steht die Spur in der Mitte, sonst läge sie womöglich außerhalb. */
  const middle = $derived.by(() => {
    if (center) return center;
    const first = points[0];
    return first
      ? { x: (first.x0 + first.x1) / 2, y: (first.y0 + first.y1) / 2 }
      : { x: image.width / 2, y: image.height / 2 };
  });
  /** Das Bild bleibt in der Fläche: entweder füllt es sie, oder es steht mittig. */
  const clamp = (value: number, size: number, box: number) =>
    size * scale <= box ? size / 2 : Math.min(size - box / 2 / scale, Math.max(box / 2 / scale, value));
  const view = $derived({ x: clamp(middle.x, image.width, width), y: clamp(middle.y, image.height, height) });

  function toImage(trail: Trail, size: { width: number; height: number }): Trail {
    const [fx, fy] = [image.width / size.width, image.height / size.height];
    return { x0: trail.x0 * fx, y0: trail.y0 * fy, x1: trail.x1 * fx, y1: trail.y1 * fy };
  }

  /** Zwei Linien neben der Spur statt einer darüber, sonst verdeckte die Markierung, was sie zeigen soll. */
  const guides = $derived(
    points.flatMap((trail) => {
      const length = Math.hypot(trail.x1 - trail.x0, trail.y1 - trail.y0) || 1;
      const gap = 13 / scale;
      const [nx, ny] = [(-(trail.y1 - trail.y0) / length) * gap, ((trail.x1 - trail.x0) / length) * gap];
      return [1, -1].map((side) => ({
        x1: trail.x0 + side * nx,
        y1: trail.y0 + side * ny,
        x2: trail.x1 + side * nx,
        y2: trail.y1 + side * ny,
      }));
    }),
  );

  function onload(event: Event) {
    const target = event.currentTarget as HTMLImageElement;
    image = { width: target.naturalWidth, height: target.naturalHeight };
    shown = src;
  }

  function onwheel(event: WheelEvent) {
    event.preventDefault();
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const [dx, dy] = [event.clientX - box.left - width / 2, event.clientY - box.top - height / 2];
    const next = Math.min(MAX_SCALE, Math.max(contain, scale * Math.exp(-event.deltaY * 0.0016)));
    // Der Punkt unter dem Mauszeiger bleibt stehen.
    center = { x: view.x + dx / scale - dx / next, y: view.y + dy / scale - dy / next };
    zoom = next;
  }

  function onpointerdown(event: PointerEvent) {
    if (event.button !== 0) return;
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    dragging = true;
    center = view;
  }

  function onpointermove(event: PointerEvent) {
    if (!dragging || !center) return;
    center = { x: view.x - event.movementX / scale, y: view.y - event.movementY / scale };
  }

  /** Doppelklick wechselt zwischen füllend und ganzem Bild. */
  function ondblclick() {
    zoom = zoom === null || zoom !== contain ? contain : null;
    center = null;
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="buehne"
  class:zieht={dragging}
  bind:clientWidth={width}
  bind:clientHeight={height}
  {onwheel}
  {onpointerdown}
  {onpointermove}
  {ondblclick}
  onpointerup={() => (dragging = false)}
  onpointercancel={() => (dragging = false)}
>
  <div
    class="ebene"
    class:alt={shown !== src && !failed}
    style:width={`${image.width}px`}
    style:height={`${image.height}px`}
    style:transform={`translate(${width / 2 - view.x * scale}px, ${height / 2 - view.y * scale}px) scale(${scale})`}
  >
    <img {src} alt={label} draggable="false" class:grob={scale >= 2.5} {onload} onerror={() => (broken = src)} />
    {#if guides.length && shown === src}
      <svg viewBox={`0 0 ${image.width} ${image.height}`} aria-hidden="true">
        {#each guides as line, index (index)}<line {...line} />{/each}
      </svg>
    {/if}
  </div>
  {#if failed}<p class="fehler">Diese Aufnahme ließ sich nicht lesen.</p>{/if}
</div>

<style>
  .buehne {
    position: absolute;
    inset: 0;
    overflow: hidden;
    background: #05060a;
    cursor: grab;
    touch-action: none;
  }

  .buehne.zieht {
    cursor: grabbing;
  }

  .ebene {
    position: absolute;
    top: 0;
    left: 0;
    transform-origin: 0 0;
    transition: opacity 0.2s 0.12s;
  }

  /* Das vorige Bild bleibt stehen, bis das neue da ist. Dauert es länger, wird es blasser. */
  .ebene.alt {
    opacity: 0.55;
  }

  /* Etwas dunkler als der Autostretch, für alle Aufnahmen gleich: Sterne und Spuren heben sich besser ab. */
  img {
    display: block;
    width: 100%;
    height: 100%;
    filter: brightness(0.74) contrast(1.22);
  }

  img.grob {
    image-rendering: pixelated;
  }

  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
  }

  line {
    stroke: var(--rot);
    stroke-width: 1.4px;
    stroke-dasharray: 9 6;
    vector-effect: non-scaling-stroke;
  }

  .fehler {
    position: absolute;
    inset: 45% 0 auto;
    color: var(--grau);
    text-align: center;
  }
</style>
