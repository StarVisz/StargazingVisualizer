<script lang="ts">
  import { app } from "../../lib/app.svelte";
  import { angularSize, filterShort } from "../../lib/format";
  import { clock, curvePath, effective, HOUR_MS, hourTicks, monthRange, moonMatters, spanPath, spansText, timeX, usable } from "../../lib/planung/nacht";
  import { plan } from "../../lib/planung/planung.svelte";
  import { suggestPlan } from "../../lib/planung/rahmen";
  import type { Tonight, TonightTarget, YearPlan } from "../../lib/planung/types";
  import { overlapMs, type ClearSpan } from "../../lib/planung/woche";
  import { fit, scopes } from "../../lib/teleskope.svelte";
  import Jahr from "./Jahr.svelte";
  import Zielbild from "./Zielbild.svelte";

  let { target, tonight, clear = [] }: { target: TonightTarget; tonight: Tonight; clear?: ClearSpan[] } = $props();

  const WIDTH = 352;
  const HEIGHT = 108;
  const LEFT = 28;
  const PLOT = WIDTH - LEFT;

  const { object } = $derived(target);
  const { night } = $derived(tonight);
  const part = $derived(effective(target));
  const best = $derived(part.best);
  /** Lange Namen wie „Flammensternnebel“ sollen ohne Trennung neben das Bild passen. */
  const titleSize = $derived(Math.min(23, 360 / Math.max(...(object.name ?? object.code).split(/[\s-]/).map((word) => word.length))));
  const month = $derived(Number(night.night.slice(5, 7)));
  const ticks = $derived(hourTicks(tonight, PLOT).filter((tick) => new Date(tick.unixMs).getHours() % 3 === 0));
  const from = $derived(timeX(tonight, night.fromMs, PLOT));
  const to = $derived(timeX(tonight, night.toMs, PLOT));
  const wish = $derived(plan.wishFor(object.id));
  const box = $derived(scopes.active.field.width > scopes.active.field.height ? fit(scopes.active.field, 352, 200) : fit(scopes.active.field, 124, 220));

  let year = $state.raw<YearPlan | null>(null);
  $effect(() => {
    let current = true;
    plan.year(object.ra, object.dec).then(
      (result) => current && (year = result),
      () => current && (year = null),
    );
    return () => (current = false);
  });
  /** Was sicher geht. Ist das nie eine Stunde, zählen die neuen Richtungen mit. */
  const fresh = $derived(year !== null && year.sure.bestMonths.length === 0);
  const curve = $derived(year ? (fresh ? year.open : year.sure) : null);
  const range = $derived.by(() => {
    if (!curve?.bestMonths.length) return null;
    const hours = curve.bestMonths.map((one) => curve.months[one - 1] ?? 0);
    const [low, high] = [Math.round(Math.min(...hours)), Math.round(Math.max(...hours))];
    return low === high ? `${high} h` : `${low} bis ${high} h`;
  });
  const size = $derived(
    !object.sizeArcmin
      ? null
      : `${angularSize(object.sizeArcmin)}, ${(target.fill ?? 0) > 1 ? "braucht ein Mosaik" : (target.fill ?? 1) < 0.06 ? "sehr klein im Bild" : "passt in ein Bild"}`,
  );

  function frame() {
    const proposal = {
      ...suggestPlan([object.ra, object.dec], object.sizeArcmin, null, scopes.active.field),
      scope: scopes.active.id,
    };
    app.planFrame({
      wishId: wish?.id ?? null,
      objectId: object.id,
      title: object.name ?? object.code,
      code: object.code,
      plan: wish?.frame ?? proposal,
    });
  }
</script>

<div class="detail">
  <div class="oben" class:quer={scopes.active.field.width > scopes.active.field.height}>
    <div>
      <Zielbild ra={object.ra} dec={object.dec} sizeArcmin={object.sizeArcmin} width={box[0]} height={box[1]} />
      <p class="grau bildfeld" title={`Dein Bildfeld mit ${scopes.active.name}`}>{scopes.fieldText(scopes.active)}</p>
    </div>
    <div class="fakten">
      <p class="art">{object.kindLabel}</p>
      <h2 style:font-size={`${titleSize}px`}>{object.name ?? object.code}</h2>
      {#if object.name}<p class="code">{object.code}</p>{/if}
      <ul class="zahl">
        <li class="gold">{spansText(part.spans)}</li>
        <li>{usable(part.usableMs)} nutzbar{#if clear.length}, {usable(overlapMs(part.spans, clear))} klar{/if}</li>
        {#if best}<li>bis {Math.round(best.altitude)}° hoch, {clock(best.unixMs)} Uhr</li>{/if}
        {#if part.moonSeparation !== null}
          <li>{moonMatters(part) ? `Mond ${Math.round(part.moonSeparation)}° entfernt` : "ohne Mondlicht"}</li>
        {/if}
        <li>Filter {filterShort(target.filter)}</li>
        {#if size}<li class="grau">{size}</li>{/if}
      </ul>
    </div>
  </div>

  {#if target.certain && target.new.usableMs > HOUR_MS / 2}
    <p class="hinweis">Dazu {usable(target.new.usableMs)} in Richtungen, in die du von hier noch nie fotografiert hast: {spansText(target.new.spans)}.</p>
  {:else if !target.certain}
    <p class="hinweis">In diese Richtung hast du von hier noch nie fotografiert. Ob der Blick frei ist, weiß die App nicht. In den Einstellungen kannst du es ihr beim Standort sagen.</p>
  {/if}

  <section>
    <p class="etikett">Höhe in dieser Nacht</p>
    <svg width={WIDTH} height={HEIGHT + 20} role="img" aria-label="Höhe von Ziel und Mond">
      <g transform={`translate(${LEFT},0)`}>
        <rect width={PLOT} height={HEIGHT} fill="#10151f" />
        <rect x={from} width={Math.max(0, to - from)} height={HEIGHT} fill="#05070c" />
        {#each clear as span (span.fromMs)}
          <rect x={timeX(tonight, span.fromMs, PLOT)} width={timeX(tonight, span.toMs, PLOT) - timeX(tonight, span.fromMs, PLOT)} height={HEIGHT} class="klar" />
        {/each}
        {#each [30, 60] as altitude (altitude)}
          <line x1="0" x2={PLOT} y1={HEIGHT * (1 - altitude / 90)} y2={HEIGHT * (1 - altitude / 90)} class="gitter" />
          <text x="-6" y={HEIGHT * (1 - altitude / 90) + 4} text-anchor="end">{altitude}°</text>
        {/each}
        <path d={curvePath(tonight.moon, tonight, PLOT, HEIGHT)} class="mond" />
        <path d={curvePath(target.altitudes, tonight, PLOT, HEIGHT)} class="bahn" class:breitband={target.filter === "IRCUT"} />
        <path d={spanPath(target.altitudes, target.new.spans, tonight, PLOT, HEIGHT)} class="bahn neu" class:breitband={target.filter === "IRCUT"} />
        <path d={spanPath(target.altitudes, target.sure.spans, tonight, PLOT, HEIGHT)} class="bahn gut" class:breitband={target.filter === "IRCUT"} />
        {#each ticks as tick (tick.unixMs)}
          {#if tick.x > 12 && tick.x < PLOT - 12}<text x={tick.x} y={HEIGHT + 16} text-anchor="middle">{new Date(tick.unixMs).getHours()} Uhr</text>{/if}
        {/each}
      </g>
    </svg>
    <p class="legende grau"><i class="strich"></i>nutzbar {#if target.new.spans.length}<i class="strich neu"></i>neue Richtung {/if}<i class="strich mond"></i>Mond{#if clear.length}<i class="feld-klar"></i>klar{/if}</p>
  </section>

  <section>
    <p class="etikett">Im Jahr</p>
    {#if curve}
      <Jahr {curve} {month} width={WIDTH} {fresh} />
      <p class="grau klein">
        {#if !curve.bestMonths.length}Von hier aus nie eine ganze Stunde in einer Nacht.
        {:else if fresh}Nur in Richtungen, in die du noch nie fotografiert hast. Am besten: {monthRange(curve.bestMonths)}.
        {:else}Am besten: {monthRange(curve.bestMonths)}, dann {range} je Nacht.{/if}
      </p>
    {:else}<div style:height="67px"></div>{/if}
  </section>

  <div class="knoepfe">
    <button class="knopf haupt" onclick={frame}>{wish?.frame ? "Ausschnitt ändern" : "Ausschnitt planen"}</button>
    <button class="knopf" aria-pressed={wish !== undefined} onclick={() => void plan.toggleWish(object)}>{wish ? "★ Gemerkt" : "Merken"}</button>
    <button class="knopf" onclick={() => app.showPlaceOnSky({ ra: object.ra, dec: object.dec, fov: 8, label: object.name ?? object.code })}>Am Himmel zeigen</button>
    {#each target.projects.slice(0, 2) as id (id)}
      <button class="knopf" onclick={() => app.openProject(id)}>
        {target.projects.length > 1 ? (app.projects.find((project) => project.id === id)?.name ?? "Projekt") : "Projekt öffnen"}
      </button>
    {/each}
  </div>
</div>

<style>
  .detail {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 100%;
    padding: 20px 24px;
  }

  .oben {
    display: flex;
    gap: 18px;
    /* Platz für das Kreuz zum Schließen */
    margin-top: 14px;
  }

  .oben.quer {
    flex-direction: column;
    gap: 12px;
  }

  .oben :global(.bild) {
    outline: 1px solid var(--gold-matt);
  }

  .bildfeld {
    margin-top: 6px;
    font-size: 11.5px;
  }

  .fakten {
    min-width: 0;
  }

  h2 {
    margin: 3px 0 1px;
    font: 400 23px/1.2 var(--serif);
  }

  .code {
    font-size: 12px;
  }

  ul {
    margin-top: 10px;
    line-height: 1.62;
  }

  .gold {
    color: var(--gold);
  }

  .grau {
    color: var(--grau);
  }

  .klein {
    font-size: 12.5px;
  }

  .hinweis {
    padding: 10px 14px;
    border-left: 2px solid var(--gold-matt);
    background: var(--flaeche-hell);
    color: var(--grau);
    font-size: 13px;
  }

  .etikett {
    margin-bottom: 8px;
  }

  svg {
    display: block;
    overflow: visible;
  }

  svg text {
    fill: var(--grau);
    font: 11.5px var(--sans);
  }

  .klar {
    fill: var(--gold);
    fill-opacity: 0.13;
  }

  .feld-klar {
    display: inline-block;
    width: 14px;
    height: 10px;
    margin: 0 7px 0 14px;
    border-radius: 2px;
    background: rgb(210 174 109 / 26%);
    vertical-align: middle;
  }

  .gitter {
    stroke: #fff;
    stroke-opacity: 0.07;
  }

  .mond {
    fill: none;
    stroke: #8fa6c4;
    stroke-dasharray: 4 4;
  }

  .bahn {
    fill: none;
    stroke: var(--gold);
    stroke-opacity: 0.3;
    stroke-width: 1.2;
  }

  .bahn.breitband {
    stroke: #8fa6c4;
  }

  .bahn.gut {
    stroke-opacity: 1;
    stroke-width: 2.2;
  }

  .bahn.neu {
    stroke-opacity: 0.85;
    stroke-width: 2.2;
    stroke-dasharray: 3 4;
  }

  .legende {
    margin-top: 4px;
    font-size: 12px;
  }

  .strich {
    display: inline-block;
    width: 18px;
    margin: 0 7px 0 0;
    border-top: 2px solid var(--gold);
    vertical-align: middle;
  }

  .strich.neu {
    margin-left: 14px;
    border-top-style: dotted;
  }

  .strich.mond {
    margin-left: 14px;
    border-top: 1px dashed #8fa6c4;
  }

  .knoepfe {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    margin-top: auto;
  }
</style>
