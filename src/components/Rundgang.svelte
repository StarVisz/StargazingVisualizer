<script lang="ts">
  // Rundgang: Der Rest der App wird dunkel, die Stelle golden umrandet, daneben steht ein Fenster mit der Erklärung.
  import { guide } from "../lib/rundgang/rundgang.svelte";
  import { placeBubble, ringAround, type Rect } from "../lib/rundgang/schritte";
  import { actionOf } from "../lib/tasten";

  let bubble = $state<HTMLElement | null>(null);
  let size = $state({ width: 400, height: 240 });
  let view = $state({ width: innerWidth, height: innerHeight });
  let rect = $state.raw<Rect | null>(null);

  // Die Stelle kann sich bewegen (Bilder laden nach, Listen wachsen), deshalb bei jedem Bild nachmessen. Ohne Stelle
  // bliebe das die ganze Laufzeit der App ein Bildtakt für nichts.
  $effect(() => {
    const { target } = guide;
    if (!target) {
      rect = null;
      return;
    }
    let handle = 0;
    const measure = () => {
      if (target.isConnected) {
        const { left, top, width, height } = target.getBoundingClientRect();
        if (!rect || Math.abs(rect.left - left) + Math.abs(rect.top - top) + Math.abs(rect.width - width) + Math.abs(rect.height - height) > 0.5)
          rect = { left, top, width, height };
      } else if (rect) rect = null;
      handle = requestAnimationFrame(measure);
    };
    measure();
    return () => cancelAnimationFrame(handle);
  });

  const ring = $derived(rect ? ringAround(rect, view) : null);
  const spot = $derived(
    ring
      ? placeBubble(ring, size, view)
      : { left: (view.width - size.width) / 2, top: (view.height - size.height) / 2, side: "innen" as const },
  );
  /** Der Pfeil zeigt auf die Mitte schmaler Stellen, sonst auf den Anfang */
  const arrow = $derived(
    ring ? Math.max(22, Math.min(size.width - 36, ring.left + Math.min(ring.width / 2, 60) - spot.left - 7)) : 0,
  );

  // Der neue Schritt soll sich vorlesen und mit der Tastatur bedienen lassen.
  $effect(() => {
    void guide.step;
    bubble?.querySelector<HTMLButtonElement>(".weiter")?.focus({ preventScroll: true });
  });

  function key(event: KeyboardEvent) {
    if (!guide.tour) return;
    const action = actionOf("rundgang", event);
    if (event.key === "Escape") guide.end();
    else if (action === "vor") void guide.next();
    else if (action === "zurueck") {
      if (guide.index > 0) void guide.back();
    } else if (event.key === "Tab" && bubble) {
      const buttons = [...bubble.querySelectorAll("button")];
      const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
      buttons[(at + (event.shiftKey ? buttons.length - 1 : 1)) % buttons.length]?.focus();
    } else return;
    // Sonst blätterte dieselbe Taste auch in der Ansicht darunter.
    event.preventDefault();
    event.stopImmediatePropagation();
  }
</script>

<svelte:window onkeydowncapture={key} onresize={() => (view = { width: innerWidth, height: innerHeight })} />

{#if guide.tour && guide.step}
  {@const step = guide.step}
  <div class="decke" class:ganz={!ring}></div>
  {#if ring}
    <div class="ring" style:left={`${ring.left}px`} style:top={`${ring.top}px`} style:width={`${ring.width}px`} style:height={`${ring.height}px`}></div>
  {/if}
  <div
    class={["blase", ring ? spot.side : "innen"]}
    role="dialog"
    aria-modal="true"
    aria-labelledby="rundgang-titel"
    bind:this={bubble}
    bind:offsetWidth={size.width}
    bind:offsetHeight={size.height}
    style:left={`${spot.left}px`}
    style:top={`${spot.top}px`}
    style:--pfeil={`${arrow}px`}
  >
    <div class="kopf">
      <p class="etikett">{guide.tour.label}</p>
      <button class="ende" onclick={guide.end}>Rundgang beenden</button>
    </div>
    <h2 id="rundgang-titel">{step.title}</h2>
    {#each step.text as line (line)}<p>{line}</p>{/each}
    <div class="fuss">
      <span class="punkte" aria-label={`Schritt ${guide.index + 1} von ${guide.tour.steps.length}`}>
        {#each guide.tour.steps as _, index (index)}<i class:an={index === guide.index}></i>{/each}
      </span>
      {#if guide.index > 0}<button class="knopf" onclick={() => void guide.back()}>Zurück</button>{/if}
      <button class="knopf voll weiter" onclick={() => void guide.next()}>{guide.last ? "Fertig" : "Weiter"}</button>
    </div>
  </div>
{/if}

<style>
  /* Fängt Klicks ab. Verdunkelt wird über den Schatten des Rings, damit die Stelle selbst hell bleibt. */
  .decke {
    position: fixed;
    z-index: 60;
    inset: 0;
  }

  .decke.ganz {
    background: rgb(4 5 9 / 72%);
  }

  .ring {
    position: fixed;
    z-index: 61;
    border: 2px solid var(--gold);
    border-radius: 10px;
    box-shadow:
      0 0 0 6px rgb(210 174 109 / 18%),
      0 0 0 4000px rgb(4 5 9 / 72%);
    pointer-events: none;
    transition:
      left 0.22s ease,
      top 0.22s ease,
      width 0.22s ease,
      height 0.22s ease;
  }

  .blase {
    position: fixed;
    z-index: 62;
    width: 400px;
    padding: 18px 22px 16px;
    border: 1px solid var(--linie-hell);
    border-radius: 10px;
    background: var(--flaeche-hell);
    box-shadow: 0 24px 70px rgb(0 0 0 / 65%);
    transition:
      left 0.22s ease,
      top 0.22s ease;
  }

  .blase.unten::before,
  .blase.oben::before {
    content: "";
    position: absolute;
    left: var(--pfeil);
    width: 14px;
    height: 14px;
    border: 1px solid var(--linie-hell);
    background: var(--flaeche-hell);
    rotate: 45deg;
  }

  .blase.unten::before {
    top: -8px;
    border-right: 0;
    border-bottom: 0;
  }

  .blase.oben::before {
    bottom: -8px;
    border-top: 0;
    border-left: 0;
  }

  .kopf {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .ende {
    color: var(--grau);
    font-size: 12.5px;
  }

  .ende:hover {
    color: var(--creme);
  }

  h2 {
    margin: 5px 0 8px;
    font: 400 21px/1.25 var(--serif);
  }

  .blase > p {
    color: #c9cdd4;
  }

  .blase > p + p {
    margin-top: 8px;
  }

  .fuss {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 18px;
  }

  .punkte {
    display: flex;
    gap: 6px;
    margin-right: auto;
  }

  .punkte i {
    width: 6px;
    height: 6px;
    border-radius: 3px;
    background: #3a4152;
    transition: width 0.2s;
  }

  .punkte i.an {
    width: 18px;
    background: var(--gold);
  }

  @media (prefers-reduced-motion: reduce) {
    .ring,
    .blase,
    .punkte i {
      transition: none;
    }
  }
</style>
