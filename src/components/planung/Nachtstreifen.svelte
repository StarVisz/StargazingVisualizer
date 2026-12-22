<script lang="ts">
  // Eine Nacht als Streifen an der gemeinsamen Uhrzeit-Leiste: gold, wo es wahrscheinlich klar ist, grau je nach Wolken.
  import { HOUR_MS, skyStops, weatherText } from "../../lib/planung/nacht";
  import type { PlanNight, WeatherHour } from "../../lib/planung/types";
  import { axisX, certainty, chanceCells, clockMinute, spanText, type ChanceHour, type ClearSpan, type WeekAxis } from "../../lib/planung/woche";

  interface Props {
    night: PlanNight;
    axis: WeekAxis;
    width: number;
    height?: number;
    hours?: WeatherHour[];
    chances?: ChanceHour[];
    clear?: ClearSpan[] | null;
    /** Strich für die jetzige Uhrzeit, wenn die Nacht läuft */
    nowMs?: number | null;
  }

  let { night, axis, width, height = 22, hours = [], chances = [], clear = null, nowMs = null }: Props = $props();

  const id = $props.id();
  const x = (unixMs: number) => axisX(axis, clockMinute(night.night, unixMs), width);
  const minuteMs = (minute: number) => {
    const noon = new Date(`${night.night}T12:00:00`);
    return new Date(noon.getFullYear(), noon.getMonth(), noon.getDate(), 12, minute).getTime();
  };
  const grid = $derived({ fromMs: minuteMs(axis.from), toMs: minuteMs(axis.to) });
  const byHour = $derived(new Map(hours.map((hour) => [hour.unixMs, hour])));
  const cells = $derived(
    chanceCells(hours, chances)
      .filter((cell) => cell.unixMs + HOUR_MS / 2 > grid.fromMs && cell.unixMs - HOUR_MS / 2 < grid.toMs)
      .map((cell) => {
        // Der Wert gilt für die volle Stunde, gezeichnet wird er je eine halbe davor und danach.
        const [from, to] = [Math.max(cell.unixMs - HOUR_MS / 2, grid.fromMs), Math.min(cell.unixMs + HOUR_MS / 2, grid.toMs)];
        return { ...cell, x: x(from), width: Math.max(0, x(to) - x(from)), title: byHour.get(cell.unixMs) };
      }),
  );
  const windows = $derived(
    (clear ?? []).map((span) => {
      const [from, to] = [x(span.fromMs), x(span.toMs)];
      const text = spanText(span);
      const room = to - from;
      return {
        span,
        x: from,
        width: room,
        level: certainty(span.chance).level,
        // Passt „23 bis 3:30 Uhr“ nicht hinein, dann „23–3:30“, sonst nur die Farbe.
        text: room > text.length * 7 + 14 ? text : room > text.length * 5 ? text.replace(" bis ", "–").replace(" Uhr", "") : "",
      };
    }),
  );
  const chanceLabel = (span: ClearSpan) =>
    `Klar ${spanText(span)}${span.chance === null ? "" : `, ${certainty(span.chance).label} (${Math.round(span.chance * 100)} %)`}`;
</script>

<svg {width} {height} role="img" aria-label={windows.length ? windows.map((one) => chanceLabel(one.span)).join("; ") : "keine klaren Stunden"}>
  <defs>
    <linearGradient id={`${id}-himmel`}>
      {#each skyStops(night, grid, (unixMs) => (width ? x(unixMs) / width : 0)) as stop, index (index)}<stop offset={stop.offset} stop-color={stop.color} />{/each}
    </linearGradient>
    <clipPath id={`${id}-rand`}><rect {width} {height} rx="4" /></clipPath>
  </defs>
  <g clip-path={`url(#${id}-rand)`}>
    <rect {width} {height} fill={`url(#${id}-himmel)`} />
    {#each cells as cell (cell.unixMs)}
      <rect x={cell.x} width={cell.width} {height} class="wolke" fill-opacity={cell.cloudy * 0.42}>
        {#if cell.title}<title>{weatherText(cell.title)}</title>{/if}
      </rect>
    {/each}
    {#each windows as one (one.span.fromMs)}
      <g class={["fenster", one.level]}>
        <rect x={one.x} y="0" width={one.width} {height} class="grund" />
        <rect x={one.x + 0.5} y="0.5" width={Math.max(0, one.width - 1)} height={height - 1} rx="3" class="gold" />
        {#if one.text}<text x={one.x + one.width / 2} y={height / 2 + 4.5} text-anchor="middle">{one.text}</text>{/if}
        <title>{chanceLabel(one.span)}</title>
      </g>
    {/each}
  </g>
  {#if nowMs !== null && nowMs > grid.fromMs && nowMs < grid.toMs}
    <line x1={x(nowMs)} x2={x(nowMs)} y1="-3" y2={height + 3} class="jetzt" />
  {/if}
</svg>

<style>
  svg {
    display: block;
    overflow: visible;
  }

  .wolke {
    fill: #9aa5b5;
  }

  .grund {
    fill: #0b0d13;
  }

  .gold {
    fill: var(--gold);
    stroke: var(--gold);
  }

  .sure .gold,
  .plain .gold {
    fill-opacity: 0.95;
  }

  .likely .gold {
    fill-opacity: 0.55;
  }

  .maybe .gold {
    fill-opacity: 0.14;
    stroke-dasharray: 4 3;
  }

  text {
    fill: #17130b;
    font: 600 12.5px var(--sans);
  }

  .likely text {
    fill: #fff8ea;
  }

  .maybe text {
    fill: var(--gold);
  }

  .jetzt {
    stroke: var(--creme);
    stroke-width: 2;
  }
</style>
