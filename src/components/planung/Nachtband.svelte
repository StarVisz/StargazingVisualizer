<script lang="ts">
  // Die Uhrzeit-Leiste, an der alle Zeilen hängen: Dämmerung, Mond, Wolken, Stunden.
  import { curvePath, HOUR_MS, hourTicks, skyStops, timeX, weatherText } from "../../lib/planung/nacht";
  import type { CurveGrid, PlanNight, WeatherHour } from "../../lib/planung/types";

  interface Props {
    night: PlanNight;
    grid: CurveGrid;
    moon: number[];
    width: number;
    hours?: WeatherHour[];
    height?: number;
    /** Strich für die jetzige Uhrzeit, wenn die Nacht läuft */
    nowMs?: number | null;
  }

  let { night, grid, moon, width, hours = [], height = 36, nowMs = null }: Props = $props();

  const id = $props.id();
  const ticks = $derived(hourTicks(grid, width));
  const cells = $derived(
    hours
      .filter((hour) => hour.clouds !== null && hour.unixMs + HOUR_MS > grid.fromMs && hour.unixMs < grid.toMs)
      .map((hour) => {
        const from = Math.max(0, timeX(grid, hour.unixMs, width));
        return { hour, x: from + 1, width: Math.min(width, timeX(grid, hour.unixMs + HOUR_MS, width)) - from - 2 };
      })
      .filter((cell) => cell.width > 1),
  );
  const below = $derived(cells.length ? 34 : 18);
  /** Ein Punkt der Kurve über dem Horizont, an dem der Mond steht: möglichst hoch, aber nicht am Rand */
  const moonSpot = $derived.by(() => {
    let best = -1;
    moon.forEach((altitude, index) => {
      if (altitude > 3 && (best < 0 || altitude > (moon[best] ?? 0))) best = index;
    });
    if (best < 0) return null;
    const unixMs = best === moon.length - 1 ? grid.toMs : grid.fromMs + best * grid.stepMs;
    return {
      x: Math.min(width - 10, Math.max(10, timeX(grid, unixMs, width))),
      y: Math.min(height - 9, Math.max(9, height - ((moon[best] ?? 0) / 90) * height)),
    };
  });
  const r = 7;
  const lit = $derived.by(() => {
    const k = Math.min(1, Math.max(0, night.moonIllumination));
    return `M0,${-r} A${r},${r} 0 0 1 0,${r} A${Math.abs(1 - 2 * k) * r},${r} 0 0 ${k < 0.5 ? 0 : 1} 0,${-r} Z`;
  });
</script>

<svg {width} height={height + below} role="img" aria-label="Dunkelheit, Mond und Wolken durch die Nacht">
  <defs>
    <linearGradient id={`${id}-himmel`}>
      {#each skyStops(night, grid) as stop, index (index)}<stop offset={stop.offset} stop-color={stop.color} />{/each}
    </linearGradient>
    <clipPath id={`${id}-rand`}><rect {width} {height} rx="3" /></clipPath>
  </defs>
  <rect {width} {height} rx="3" fill={`url(#${id}-himmel)`} class="himmel" />
  <g clip-path={`url(#${id}-rand)`}>
    {#each ticks as tick (tick.unixMs)}<line x1={tick.x} x2={tick.x} y1="0" y2={height} class="stunde" />{/each}
    <path d={curvePath(moon, grid, width, height)} class="mondbahn" />
  </g>
  {#if moonSpot}
    <g transform={`translate(${moonSpot.x},${moonSpot.y})`}>
      <circle {r} class="mond" />
      <path d={lit} class="licht" transform={night.moonWaxing ? undefined : "scale(-1,1)"} />
    </g>
  {/if}
  {#if nowMs !== null && nowMs > grid.fromMs && nowMs < grid.toMs}
    <line x1={timeX(grid, nowMs, width)} x2={timeX(grid, nowMs, width)} y1="-3" y2={height + 3} class="jetzt" />
  {/if}
  {#each cells as cell (cell.hour.unixMs)}
    <rect x={cell.x} y={height + 4} width={cell.width} height="12" rx="2" class="wolke" fill-opacity={0.05 + (cell.hour.clouds ?? 0) / 130}>
      <title>{weatherText(cell.hour)}</title>
    </rect>
  {/each}
  {#each ticks as tick (tick.unixMs)}
    {#if tick.label}<text x={tick.x} y={height + below - 3} text-anchor="middle">{tick.label}</text>{/if}
  {/each}
</svg>

<style>
  svg {
    display: block;
    overflow: visible;
  }

  .himmel {
    stroke: #1d222e;
  }

  .stunde {
    stroke: #fff;
    stroke-opacity: 0.05;
  }

  .mondbahn {
    fill: none;
    stroke: #8fa6c4;
    stroke-width: 1.5;
    stroke-dasharray: 4 4;
  }

  .mond {
    fill: #262b38;
    stroke: #55607a;
  }

  .licht {
    fill: var(--creme);
  }

  .jetzt {
    stroke: var(--creme);
    stroke-width: 2;
  }

  .wolke {
    fill: #b9c2cf;
  }

  text {
    fill: var(--grau);
    font: 11.5px var(--sans);
  }
</style>
