<script lang="ts">
  // Höhe eines Ziels durch die Nacht: gefüllt, wo es geht, schraffiert in neuen Richtungen, sonst nur eine feine Linie.
  import { areaPath, clipSpans, curvePath, timeX, type PlaceX } from "../../lib/planung/nacht";
  import type { CurveGrid, FilterChoice, PlanNight, Span } from "../../lib/planung/types";

  interface Props {
    altitudes: number[];
    sure: Span[];
    fresh: Span[];
    /** Klare Fenster: Nur darin ist die Fläche kräftig. `null`: überall */
    clear?: Span[] | null;
    filter: FilterChoice;
    grid: CurveGrid;
    night: Pick<PlanNight, "fromMs" | "toMs">;
    width: number;
    height?: number;
    /** Lage eines Zeitpunkts, damit die Kurve auch in der Nacht der Zeitumstellung unter der Uhrzeit-Leiste sitzt */
    place?: PlaceX;
  }

  let { altitudes, sure, fresh, clear = null, filter, grid, night, width, height = 45, place = (unixMs) => timeX(grid, unixMs, width) }: Props = $props();

  const from = $derived(place(night.fromMs));
  const to = $derived(place(night.toMs));
</script>

<svg {width} {height} aria-hidden="true">
  <!-- Beim Aufbau ist die Breite noch nicht gemessen, dann wären alle Pfade umsonst gerechnet. -->
  {#if width > 0}
    <rect x={from} width={Math.max(0, to - from)} {height} fill="#05070c" />
    <path d={curvePath(altitudes, grid, width, height, place)} class="linie" class:breitband={filter === "IRCUT"} />
    {#if clear}
      <g opacity="0.22">
        <path d={areaPath(altitudes, sure, grid, width, height, place)} fill={`url(#plan-${filter})`} />
        <path d={areaPath(altitudes, fresh, grid, width, height, place)} fill={`url(#plan-neu-${filter})`} />
      </g>
    {/if}
    <path d={areaPath(altitudes, clear ? clipSpans(sure, clear) : sure, grid, width, height, place)} fill={`url(#plan-${filter})`} />
    <path d={areaPath(altitudes, clear ? clipSpans(fresh, clear) : fresh, grid, width, height, place)} fill={`url(#plan-neu-${filter})`} />
    <line x1="0" x2={width} y1={height - 0.5} y2={height - 0.5} class="boden" />
  {/if}
</svg>

<style>
  svg {
    display: block;
  }

  .linie {
    fill: none;
    stroke: var(--gold);
    stroke-opacity: 0.28;
  }

  .linie.breitband {
    stroke: #8fa6c4;
  }

  .boden {
    stroke: #23262f;
  }
</style>
