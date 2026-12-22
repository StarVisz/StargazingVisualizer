<script lang="ts">
  // Rundblick eines Standorts, von Norden über Osten, Süden und Westen aufgerollt: wo schon fotografiert wurde.
  import { DIRECTION_NAMES } from "../../lib/planung/nacht";
  import type { PlaceDetail } from "../../lib/planung/types";

  let { detail }: { detail: PlaceDetail } = $props();

  const HEIGHT = 330;
  const id = $props.id();
  let width = $state(0);

  const x = (azimuth: number) => (azimuth / 360) * width;
  const y = (altitude: number) => HEIGHT * (1 - Math.min(90, Math.max(0, altitude)) / 90);
  const top = (high: number) => (detail.card.roof ? Math.min(90, high) : 90);

  /** Über Nord hinweg springt der Azimut von 360 auf 0, dort beginnt die Linie neu. */
  function path(track: { azimuth: number; altitude: number }[]): string {
    let d = "";
    let last: number | null = null;
    for (const { azimuth, altitude } of track) {
      const jump = last === null || Math.abs(azimuth - last) > 180;
      d += `${jump ? "M" : "L"}${x(azimuth).toFixed(1)},${y(altitude).toFixed(1)}`;
      last = azimuth;
    }
    return d;
  }
</script>

<div class="panorama" bind:clientWidth={width}>
  {#if width}
    <svg {width} height={HEIGHT + 26} role="img" aria-label="Rundblick: wo an diesem Standort schon fotografiert wurde">
      <defs>
        <linearGradient id={`${id}-nacht`} x1="0" x2="0" y1="0" y2="1">
          <stop offset="0" stop-color="#070a12" />
          <stop offset="1" stop-color="#161e2e" />
        </linearGradient>
        <pattern id={`${id}-neu`} width="9" height="9" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
          <rect width="9" height="9" fill="#0a0c12" fill-opacity="0.75" />
          <line x1="0" y1="0" x2="0" y2="9" stroke="#39404e" stroke-width="1.4" />
        </pattern>
      </defs>
      <rect {width} height={HEIGHT} rx="3" fill={`url(#${id}-nacht)`} />
      {#each detail.sectors as sector, index (index)}
        {#if sector}
          {@const bottom = y(sector.low)}
          <rect x={x(index * 10)} y={y(top(sector.high))} width={x(10) + 0.5} height={Math.max(0, bottom - y(top(sector.high)))} class="frei" />
          <line x1={x(index * 10)} x2={x(index * 10 + 10)} y1={bottom} y2={bottom} class="kante" />
          {#if detail.card.roof}
            <line x1={x(index * 10)} x2={x(index * 10 + 10)} y1={y(sector.high)} y2={y(sector.high)} class="kante dach" />
          {/if}
        {:else}
          <rect x={x(index * 10)} width={x(10) + 0.5} height={HEIGHT} fill={`url(#${id}-neu)`} />
        {/if}
      {/each}
      {#each [30, 60] as altitude (altitude)}
        <line x1="0" x2={width} y1={y(altitude)} y2={y(altitude)} class="gitter" />
        <text x="8" y={y(altitude) - 5}>{altitude}°</text>
      {/each}
      <line x1="0" x2={width} y1={y(detail.minAltitude)} y2={y(detail.minAltitude)} class="grenze" />
      {#each detail.tracks as track, index (index)}<path d={path(track)} />{/each}
      {#each [...DIRECTION_NAMES, "Norden"] as name, index (index)}
        <text x={x(index * 45)} y={HEIGHT + 19} text-anchor={index === 0 ? "start" : index === 8 ? "end" : "middle"} class:haupt={index % 2 === 0}>{name}</text>
      {/each}
    </svg>
  {/if}
</div>
<p class="grau">Unter der gestrichelten Linie ({detail.minAltitude}°) plant die App nie, dort stört der Dunst.</p>

<style>
  .panorama {
    min-height: 356px;
  }

  svg {
    display: block;
  }

  .frei {
    fill: var(--gold);
    fill-opacity: 0.13;
  }

  .kante {
    stroke: var(--gold);
    stroke-width: 2;
  }

  .kante.dach {
    stroke-width: 1;
    stroke-opacity: 0.6;
  }

  .gitter {
    stroke: #fff;
    stroke-opacity: 0.09;
  }

  .grenze {
    stroke: var(--creme);
    stroke-opacity: 0.35;
    stroke-dasharray: 5 5;
  }

  path {
    fill: none;
    stroke: var(--creme);
    stroke-opacity: 0.4;
    stroke-width: 1.2;
  }

  text {
    fill: var(--grau);
    font: 12.5px var(--sans);
  }

  text.haupt {
    fill: var(--creme);
  }

  .grau {
    margin-top: 6px;
    color: var(--grau);
    font-size: 12.5px;
  }
</style>
