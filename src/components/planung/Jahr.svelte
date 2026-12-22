<script lang="ts">
  // Nutzbare Stunden je Nacht übers Jahr, die besten Monate in Gold.
  import type { YearCurve } from "../../lib/planung/types";

  interface Props {
    curve: YearCurve;
    /** Monat der gezeigten Nacht, 1 bis 12 */
    month: number;
    width: number;
    height?: number;
    /** Gilt nur für Richtungen ohne eigene Aufnahmen: matter gezeichnet */
    fresh?: boolean;
  }

  let { curve, month, width, height = 50, fresh = false }: Props = $props();

  /** So lang ist die längste dunkle Nacht in Mitteleuropa ungefähr, für alle Ziele derselbe Maßstab. */
  const FULL_HOURS = 12.5;
  const step = $derived(width / 12);
  const bar = (hours: number | null) => Math.min(height, ((hours ?? 0) / FULL_HOURS) * height);
  const label = (hours: number | null) =>
    (hours ?? 0).toLocaleString("de-DE", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
</script>

<svg {width} height={height + 17} role="img" aria-label="Nutzbare Stunden je Nacht in jedem Monat">
  {#each curve.months as hours, index (index)}
    <rect
      x={index * step + 2}
      y={height - bar(hours)}
      width={step - 4}
      height={bar(hours)}
      rx="1.5"
      class:gut={curve.bestMonths.includes(index + 1)}
      class:neu={fresh}
    />
    <text x={(index + 0.5) * step} y={height + 13} text-anchor="middle" class:jetzt={index + 1 === month}>
      {"JFMAMJJASOND"[index]}
    </text>
    <rect x={index * step} y="0" width={step} height={height + 17} class="flaeche"><title>{label(hours)} h je Nacht</title></rect>
  {/each}
  <line x1="0" x2={width} y1={height} y2={height} />
</svg>

<style>
  svg {
    display: block;
  }

  rect {
    fill: #3a3f4c;
  }

  rect.gut {
    fill: var(--gold);
  }

  rect.gut.neu {
    fill-opacity: 0.45;
  }

  rect.flaeche {
    fill: transparent;
  }

  line {
    stroke: #2b2f3a;
  }

  text {
    fill: var(--grau);
    font: 11.5px var(--sans);
  }

  text.jetzt {
    fill: var(--creme);
    font-weight: 600;
  }
</style>
