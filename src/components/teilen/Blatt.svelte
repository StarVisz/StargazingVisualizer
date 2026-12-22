<script lang="ts">
  // Vorschau einer Exportseite. Beschnitt und verdeckte Streifen liegen nur hier darüber, nie in der Datei.
  import type { Page } from "../../lib/teilen/vorgaben";

  interface Props {
    canvas: HTMLCanvasElement | undefined;
    page: Page | null;
    visible: boolean;
    /** Verschieben in Pixeln der Seite. Ohne Angabe lässt sich nichts ziehen. */
    onpan?: (dx: number, dy: number) => void;
    label?: string;
  }

  let { canvas = $bindable(), page, visible, onpan, label = "Vorschau" }: Props = $props();

  let last: { x: number; y: number } | null = null;
  function down(event: PointerEvent) {
    if (!onpan || event.button !== 0) return;
    last = { x: event.clientX, y: event.clientY };
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  }
  function move(event: PointerEvent) {
    if (!last || !onpan || !canvas) return;
    if (!(event.buttons & 1)) {
      last = null;
      return;
    }
    const ratio = canvas.width / Math.max(1, canvas.clientWidth);
    onpan((event.clientX - last.x) * ratio, (event.clientY - last.y) * ratio);
    last = { x: event.clientX, y: event.clientY };
  }

  const percent = (value: number, of: number) => `${(100 * value) / of}%`;
</script>

<div class="blatt" class:ziehbar={Boolean(onpan)} hidden={!visible}>
  <canvas
    bind:this={canvas}
    hidden={!visible}
    aria-label={label}
    onpointerdown={down}
    onpointermove={move}
    onpointerup={() => (last = null)}
    onpointercancel={() => (last = null)}
  ></canvas>
  {#if page && visible}
    {#each page.covered as strip, index (index)}
      <div
        class="verdeckt"
        title="Hier liegen Uhr, Knöpfe oder Namen über dem Bild. Die Datei selbst bleibt frei davon."
        style:top={percent(strip.y, page.height)}
        style:height={percent(strip.height, page.height)}
      ></div>
    {/each}
    {#if page.bleed}
      <div
        class="schnitt"
        style:inset="{percent(page.bleed, page.height)} {percent(page.bleed, page.width)}"
      ></div>
    {/if}
  {/if}
</div>

<style>
  .blatt {
    position: relative;
    display: inline-grid;
    max-width: 100%;
  }

  .blatt[hidden],
  canvas[hidden] {
    display: none;
  }

  canvas {
    width: auto;
    height: auto;
    max-width: 100%;
    /* Der Dialog nennt seine freie Höhe: so bleibt das Seitenverhältnis erhalten. */
    max-height: var(--blatt-hoehe);
  }

  .ziehbar canvas {
    cursor: grab;
    touch-action: none;
  }

  .ziehbar canvas:active {
    cursor: grabbing;
  }

  .verdeckt,
  .schnitt {
    position: absolute;
    pointer-events: none;
  }

  .verdeckt {
    left: 0;
    right: 0;
    background: repeating-linear-gradient(135deg, rgb(148 158 173 / 20%) 0 6px, transparent 6px 14px);
    border-block: 1px dashed rgb(236 230 218 / 28%);
  }

  .schnitt {
    outline: 1px dashed rgb(210 174 109 / 75%);
  }
</style>
