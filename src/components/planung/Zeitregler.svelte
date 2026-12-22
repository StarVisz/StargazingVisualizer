<script lang="ts">
  // Uhrzeit durch die Nacht schieben. Der Himmel dreht sich dabei über dem stehenden Horizont, wie draußen.
  import { clock, isoDate } from "../../lib/planung/nacht";
  import { placeName } from "../../lib/planung/planung.svelte";
  import type { Tonight } from "../../lib/planung/types";
  import { shortDate } from "../../lib/format";
  import Nachtband from "./Nachtband.svelte";

  interface Props {
    tonight: Tonight;
    time: number;
    /** Der Himmel ist gerade zu sehen */
    active: boolean;
    /** Wird bei jeder Änderung gerufen, beim Abspielen mit jedem Bild */
    onchange: (unixMs: number) => void;
  }

  let { tonight, time, active, onchange }: Props = $props();

  /** Eine Stunde in zwei Sekunden: Die ganze Nacht läuft in rund einer halben Minute durch. */
  const SPEED = 1_800;

  let width = $state(0);
  let playing = $state(false);
  let now = $state(Date.now());

  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    if (!playing) return;
    let last = performance.now();
    let frame = requestAnimationFrame(function step(stamp) {
      const next = time + Math.min(100, stamp - last) * SPEED;
      last = stamp;
      onchange(Math.min(tonight.toMs, next));
      if (next >= tonight.toMs) playing = false;
      else frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  });

  // Im versteckten Himmel soll die Nacht nicht weiterlaufen.
  $effect(() => {
    if (!active) playing = false;
  });

  /** Uhrzeit und Datum gehören zusammen, auch beim Runden kurz vor Mitternacht. */
  const shown = $derived(Math.round(time / 60_000) * 60_000);
  const running = $derived(now > tonight.fromMs && now < tonight.toMs);

  function play() {
    if (!playing && time >= tonight.toMs) onchange(tonight.fromMs);
    playing = !playing;
  }
</script>

<div class="regler">
  <div class="kopf">
    <span class="uhr zahl">{clock(shown)}</span>
    <span class="grau">{shortDate(isoDate(new Date(shown)))}, {placeName(tonight.place)}</span>
    <span class="rechts">
      {#if running}<button onclick={() => ((playing = false), onchange(now))}>jetzt</button>{/if}
      <button class="gold" onclick={play}>{playing ? "Anhalten ❚❚" : "Nacht abspielen ▸"}</button>
    </span>
  </div>
  <div class="band" bind:clientWidth={width}>
    {#if width}
      <Nachtband night={tonight.night} grid={tonight} moon={tonight.moon} {width} height={26} />
    {/if}
    <input
      type="range"
      min={tonight.fromMs}
      max={tonight.toMs}
      step="60000"
      value={time}
      aria-label="Uhrzeit"
      aria-valuetext={`${clock(time)} Uhr`}
      oninput={(event) => {
        playing = false;
        onchange(Number(event.currentTarget.value));
      }}
    />
  </div>
</div>

<style>
  .regler {
    width: min(1060px, 100%);
    padding: 12px 18px 8px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: rgb(14 17 25 / 94%);
  }

  .kopf {
    display: flex;
    align-items: baseline;
    gap: 16px;
    margin-bottom: 8px;
  }

  .uhr {
    font: 400 24px/1 var(--serif);
  }

  .grau {
    color: var(--grau);
    font-size: 12.5px;
  }

  .rechts {
    display: flex;
    gap: 18px;
    margin-left: auto;
    font-size: 12.5px;
  }

  .rechts button {
    color: var(--grau);
  }

  .rechts button:hover {
    color: var(--creme);
  }

  .rechts .gold {
    color: var(--gold);
  }

  .band {
    position: relative;
  }

  /* Der Regler liegt genau über dem Nachtband, sichtbar ist nur der Griff. */
  input {
    position: absolute;
    top: -5px;
    left: -6px;
    width: calc(100% + 12px);
    height: 36px;
    margin: 0;
    background: none;
    appearance: none;
    cursor: ew-resize;
  }

  input::-webkit-slider-thumb {
    width: 12px;
    height: 36px;
    border: solid transparent;
    border-width: 0 4px;
    border-radius: 6px;
    background: var(--creme) padding-box;
    appearance: none;
  }

  input:focus-visible {
    outline-offset: 0;
  }
</style>
