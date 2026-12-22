<script lang="ts">
  import { app } from "../../lib/app.svelte";
  import { dialogOpen } from "../../lib/dialog";
  import { clipSpans, clock, darkWord, directionName, effective, highestIn, isoDate, moonMatters, moonText, nightSubtitle, nightTitle, remembered, usable } from "../../lib/planung/nacht";
  import { plan } from "../../lib/planung/planung.svelte";
  import type { FilterChoice, Tonight, TonightTarget } from "../../lib/planung/types";
  import { axisX, clearTargets, clearText, clockMinute, nightState, noonMs, weekAxis } from "../../lib/planung/woche";
  import { actionOf, typing } from "../../lib/tasten";
  import Bahn from "./Bahn.svelte";
  import Detail from "./Detail.svelte";
  import Wochenband from "./Wochenband.svelte";
  import Zielbild from "./Zielbild.svelte";

  let { tonight }: { tonight: Tonight } = $props();

  type Origin = "alle" | "neu" | "meine";
  type Order = "wert" | "zeit" | "hoehe" | "mond";
  const ORIGINS: [Origin, string][] = [
    ["alle", "Alle"],
    ["neu", "Nur Neues"],
    ["meine", "Meine"],
  ];
  const FILTERS: [FilterChoice | null, string][] = [
    [null, "Beide"],
    ["LP", "Dualband"],
    ["IRCUT", "Breitband"],
  ];
  const ORDERS: [Order, string][] = [
    ["wert", "Beste zuerst"],
    ["zeit", "Längste Zeit"],
    ["hoehe", "Höchster Stand"],
    ["mond", "Weit weg vom Mond"],
  ];

  let origin = $state<Origin>("alle");
  let filter = $state<FilterChoice | null>(null);
  let order = $state<Order>("wert");
  /** Auch Ziele zeigen, die nur außerhalb der klaren Stunden gehen */
  let wholeNight = $state(false);
  let filtering = $state(false);
  let width = $state(0);
  let now = $state(Date.now());

  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), 60_000);
    return () => clearInterval(timer);
  });

  const { night } = $derived(tonight);
  const today = $derived(plan.today ?? tonight.runningNight);
  const nights = $derived(plan.week.some((one) => one.night === night.night) ? plan.week : [...plan.week, night]);
  const axis = $derived(weekAxis(nights));
  const weather = $derived(plan.weather?.nights.find((one) => one.night === night.night) ?? null);
  const clear = $derived(weather?.clear ?? null);
  const sky = $derived(nightState(clear, weather?.clouds ?? null));
  /** Klare Fenster, nach denen sich die Liste richtet. `null`: Es gilt die ganze dunkle Zeit. */
  const windows = $derived(!wholeNight && clear?.length ? clear : null);

  /** Die Kurven laufen von Sonnenuntergang bis Sonnenaufgang, die Leiste ist etwas länger. */
  const left = $derived(axisX(axis, clockMinute(night.night, tonight.fromMs), width));
  const place = $derived.by(() => {
    const [grid, evening, wide, offset] = [axis, night.night, width, left];
    return remembered((unixMs) => axisX(grid, clockMinute(evening, unixMs), wide) - offset);
  });
  const inner = $derived(Math.max(0, axisX(axis, clockMinute(night.night, tonight.toMs), width) - left));

  const isNew = (target: TonightTarget) => target.projects.length === 0 && target.inside === null;
  const matches = (target: TonightTarget, which: Origin) =>
    which === "alle" || (which === "neu" ? isNew(target) : target.projects.length > 0);

  interface Row {
    target: TonightTarget;
    ms: number;
  }
  const possible = $derived<Row[]>(
    windows
      ? clearTargets(tonight.targets, windows).map(({ target, clearMs }) => ({ target, ms: clearMs }))
      : tonight.targets.map((target) => ({ target, ms: effective(target).usableMs })),
  );
  const byFilter = $derived(possible.filter(({ target }) => filter === null || target.filter === filter));
  const shown = $derived.by(() => {
    const list = byFilter.filter(({ target }) => matches(target, origin));
    if (order === "wert") return list;
    const value = ({ target, ms }: Row) =>
      order === "zeit" ? ms : order === "hoehe" ? (effective(target).best?.altitude ?? 0) : (effective(target).moonSeparation ?? 0);
    // Sichere Ziele bleiben in jeder Sortierung oben.
    return list.toSorted((a, b) => Number(b.target.certain) - Number(a.target.certain) || value(b) - value(a));
  });
  const firstNew = $derived(shown.findIndex(({ target }) => !target.certain));
  const current = $derived(shown.find(({ target }) => target.object.id === plan.selected)?.target ?? null);
  const active = $derived(Number(origin !== "alle") + Number(filter !== null) + Number(order !== "wert") + Number(wholeNight));

  const headline = $derived.by(() => {
    const name = nightTitle(night.night, today);
    if (!plan.weatherEnabled || !plan.weather || sky === "unknown") return `${name}, ${darkWord(night)} von ${clock(night.fromMs)} bis ${clock(night.toMs)}`;
    if (sky === "overcast") return `${name}: wohl bedeckt`;
    if (sky === "mixed" || !clear) return `${name}: kaum klare Stunden`;
    const text = clearText(clear, night);
    return text.startsWith("die ganze") ? `${name} durchgehend klar` : text.startsWith("gegen") ? `${name} klar ${text}` : `${name} klar von ${text}`;
  });
  const sub = $derived.by(() => {
    const one = shown.length === 1;
    const count = one ? "1 Ziel" : `${shown.length} Ziele`;
    if (windows) return `${count} ${one ? "steht" : "stehen"} dann gut`;
    if (sky === "overcast" || sky === "mixed") return `Falls es doch aufreißt: ${count}`;
    return count;
  });

  function select(next: string) {
    if (next === night.night && plan.night === null) return;
    plan.night = next === today ? null : next;
  }

  function pick(target: TonightTarget) {
    plan.selected = plan.selected === target.object.id ? null : target.object.id;
  }

  function key(event: KeyboardEvent) {
    // Über der Liste liegt ein Dialog oder der Rundgang, dann gelten ihre Tasten nicht.
    if (dialogOpen() || typing(event)) return;
    if (event.key === "Escape") {
      if (filtering) filtering = false;
      else plan.selected = null;
      return;
    }
    const action = actionOf("planung", event);
    if (!action || !shown.length) return;
    const step = action === "vor" ? 1 : -1;
    event.preventDefault();
    const at = shown.findIndex(({ target }) => target === current);
    const next = shown[at < 0 ? 0 : at + step];
    if (!next) return;
    plan.selected = next.target.object.id;
    document.getElementById(`ziel-${next.target.object.id}`)?.scrollIntoView({ block: "nearest" });
  }

  function reset() {
    origin = "alle";
    filter = null;
    order = "wert";
    wholeNight = false;
  }

  const limit = $derived(isoDate(new Date(noonMs(today) + 365 * 86_400_000)));
  /** Beim Tippen meldet das Feld auch halbe Jahreszahlen wie 0002, die sind noch keine Wahl. */
  function jump(value: string) {
    if (value >= today && value <= limit) select(value);
  }

  const projectName = (id: number | null) => app.projects.find((project) => project.id === id)?.name ?? "";
</script>

<svelte:window onkeydown={key} />

<div class="naechte">
  <section>
    <Wochenband {nights} selected={night.night} {today} {axis} {now} bind:width onselect={select} />

    <div class="kopf">
      <div class="titel" data-tour="ziele">
        <h2>{headline}</h2>
        {#if plan.suggested && plan.night === null && night.night > today}
          <p class="gold">Bis dahin wird es hier nachts nicht dunkel.</p>
        {/if}
        <p class="grau">{sub}<span class="mehr">. {nightSubtitle(night.night)}, Mond {moonText(night)}</span></p>
      </div>
      <div class="knoepfe">
        <label class="datum" title="Eine Nacht weiter in der Zukunft planen">
          <span class="grau">Andere Nacht</span>
          <input class="feld" type="date" min={today} max={limit} value={night.night} onchange={(event) => jump(event.currentTarget.value)} />
        </label>
        <button class="knopf" class:haupt={active > 0} aria-expanded={filtering} data-tour="filter" onclick={() => (filtering = !filtering)}>
          Filtern und sortieren{#if active}<small class="zahl">{active}</small>{/if}
        </button>
      </div>
    </div>

    {#if filtering}
      <div class="filter">
        <div>
          <p class="etikett">Welche</p>
          <div class="wahl" role="group" aria-label="Herkunft">
            {#each ORIGINS as [key, label] (key)}
              <button class:an={origin === key} aria-pressed={origin === key} onclick={() => (origin = key)}>
                {label} <small class="zahl">{byFilter.filter(({ target }) => matches(target, key)).length}</small>
              </button>
            {/each}
          </div>
        </div>
        <div>
          <p class="etikett">Filter</p>
          <div class="wahl" role="group" aria-label="Filter">
            {#each FILTERS as [key, label] (label)}
              <button class:an={filter === key} aria-pressed={filter === key} onclick={() => (filter = key)}>{label}</button>
            {/each}
          </div>
        </div>
        <div>
          <p class="etikett">Reihenfolge</p>
          <select class="feld" bind:value={order} aria-label="Reihenfolge">
            {#each ORDERS as [key, label] (key)}<option value={key}>{label}</option>{/each}
          </select>
        </div>
        {#if clear?.length}
          <label class="haken"><input type="checkbox" bind:checked={wholeNight} /> auch außerhalb der klaren Stunden</label>
        {/if}
        {#if active}<button class="zurueck" onclick={reset}>Zurücksetzen</button>{/if}
      </div>
    {/if}

    <div class="liste">
      {#if !tonight.catalogReady}
        <p class="leer">Die Objektkataloge fehlen noch. Sobald sie geladen sind, stehen hier die Ziele der Nacht.</p>
      {:else if !shown.length}
        <p class="leer">
          {active ? "Mit dieser Auswahl geht in dieser Nacht nichts lange genug." : "In den klaren Stunden steht kein Ziel lange genug hoch."}
          {#if active}
            <button class="knopf" onclick={reset}>Auswahl zurücksetzen</button>
          {:else if windows}
            <button class="knopf" onclick={() => (wholeNight = true)}>Ganze Nacht zeigen</button>
          {/if}
        </p>
      {/if}
      {#each shown as { target, ms }, index (target.object.id)}
        {#if index === firstNew}
          <p class="trenner">
            {tonight.place.frames
              ? "Dorthin hast du von hier noch nie fotografiert. Vielleicht steht dort etwas im Weg."
              : "Von hier gibt es noch keine Aufnahmen. In welche Richtungen der Blick frei ist, kannst du in den Einstellungen beim Standort angeben."}
          </p>
        {/if}
        {@const part = effective(target)}
        {@const best = part.best}
        {@const top = windows ? highestIn(target.altitudes, tonight, clipSpans(part.spans, windows)) : best?.altitude}
        {@const moonNear =
          part.moonSeparation !== null &&
          part.moonSeparation < 40 &&
          moonMatters(part) &&
          target.filter !== "LP" &&
          night.moonIllumination >= 0.3}
        <button
          id={`ziel-${target.object.id}`}
          class="reihe ziel"
          class:an={target === current}
          aria-pressed={target === current}
          onclick={() => pick(target)}
        >
          <span class="was">
            <Zielbild ra={target.object.ra} dec={target.object.dec} sizeArcmin={target.object.sizeArcmin} width={36} height={52} small />
            <span class="name">
              <span class="ziel-name">{target.object.name ?? target.object.code}</span>
              <span class="zeile">
                <span class="code">{target.object.name ? target.object.code : target.object.kindLabel}</span>
                {#if target.projects.length}
                  <span class="marke dein">deins</span>
                {:else if target.inside !== null}
                  <span class="marke dein" title={`Schon mit drauf: ${projectName(target.inside)}`}>mit drauf</span>
                {:else}
                  <span class="marke">neu</span>
                {/if}
                {#if plan.wishFor(target.object.id)}<span class="gold" title="Auf der Merkliste">★</span>{/if}
              </span>
            </span>
          </span>
          <span class="bahn" style:padding-left={`${left}px`}>
            <Bahn
              altitudes={target.altitudes}
              sure={target.sure.spans}
              fresh={target.new.spans}
              clear={windows}
              filter={target.filter}
              grid={tonight}
              {night}
              width={inner}
              {place}
            />
          </span>
          <span class="werte">
            <b class="zahl">{usable(ms)}</b>
            <span class="grau">{top ? `bis ${Math.round(top)}° hoch` : ""}</span>
            {#if !target.certain && best}
              <span class="grau">{directionName(best.azimuth)}</span>
            {:else if moonNear}
              <span class="gold" title="Der helle Mond steht nah am Ziel und stört bei Breitband">Mond nah</span>
            {/if}
          </span>
        </button>
      {/each}
      <p class="dank grau">
        Himmelsbilder: DSS2, STScI und CDS Straßburg (hips2fits). „Beste zuerst“ heißt: lange klare Zeit, hoher Stand, wenig Mond, passende Größe im Bild.
      </p>
    </div>
  </section>

  {#if current}
    <aside aria-label="Einzelheiten zum Ziel">
      <button class="zu" aria-label="Schließen" onclick={() => (plan.selected = null)}>×</button>
      {#key current.object.id}<Detail target={current} {tonight} clear={clear ?? []} />{/key}
    </aside>
  {/if}
</div>

<style>
  .naechte {
    --links: 224px;
    --rechts: 250px;
    position: relative;
    display: flex;
    height: 100%;
  }

  section {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  aside {
    position: relative;
    flex: none;
    width: 400px;
    overflow-y: auto;
    border-left: 1px solid var(--linie);
    background: var(--flaeche);
    animation: herein 0.18s ease-out;
  }

  @keyframes herein {
    from {
      transform: translateX(40px);
      opacity: 0;
    }
  }

  .zu {
    position: absolute;
    z-index: 1;
    top: 6px;
    right: 8px;
    width: 30px;
    height: 30px;
    color: var(--grau);
    font-size: 21px;
    line-height: 1;
  }

  .zu:hover {
    color: var(--creme);
  }

  .kopf {
    display: flex;
    flex: none;
    align-items: end;
    gap: 14px 24px;
    padding: 18px 42px 12px;
    border-bottom: 1px solid #1c1c20;
  }

  .titel {
    min-width: 0;
  }

  .titel p {
    overflow: hidden;
    font-size: 13px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  h2 {
    font: 400 22px/1.3 var(--serif);
  }

  .grau {
    color: var(--grau);
  }

  .gold {
    color: var(--gold);
  }

  .knoepfe {
    display: flex;
    flex: none;
    align-items: center;
    gap: 16px;
    margin-left: auto;
  }

  .knoepfe small {
    padding: 0 6px;
    border-radius: 8px;
    background: rgb(210 174 109 / 18%);
    font-size: 11.5px;
  }

  .datum {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 13px;
  }

  .filter {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    align-items: end;
    gap: 14px 28px;
    padding: 14px 42px 16px;
    border-bottom: 1px solid #1c1c20;
    background: var(--flaeche);
  }

  .filter .etikett {
    margin-bottom: 6px;
  }

  .filter small {
    margin-left: 3px;
    color: var(--grau-dunkel);
  }

  .haken {
    display: flex;
    align-items: center;
    gap: 9px;
    height: 32px;
    cursor: pointer;
  }

  .haken input {
    accent-color: var(--gold);
  }

  .zurueck {
    height: 32px;
    color: var(--gold);
  }

  .reihe {
    display: grid;
    grid-template-columns: var(--links) minmax(60px, 1fr) var(--rechts);
    align-items: center;
    column-gap: 20px;
    width: 100%;
    padding: 0 42px;
  }

  .liste {
    flex: 1;
    min-height: 0;
    overflow-y: scroll;
    /* Eine Bildlaufleiste mit Breite verschöbe die Kurven gegenüber den Nächten darüber. */
    scrollbar-width: none;
  }

  .ziel {
    height: 62px;
    border-bottom: 1px solid #1c1c20;
    text-align: left;
    content-visibility: auto;
    contain-intrinsic-height: 62px;
  }

  .ziel:hover {
    background: rgb(255 255 255 / 2.5%);
  }

  .ziel.an {
    background: linear-gradient(to right, rgb(210 174 109 / 10%), transparent 70%);
    box-shadow: inset 2px 0 var(--gold);
  }

  .ziel:focus-visible {
    outline-offset: -2px;
  }

  .was {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
  }

  .name {
    min-width: 0;
  }

  .ziel-name {
    display: block;
    overflow: hidden;
    font: 400 16.5px/1.3 var(--serif);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .zeile {
    display: flex;
    align-items: center;
    gap: 8px;
    overflow: hidden;
    font-size: 12px;
    white-space: nowrap;
  }

  .zeile .code {
    overflow: hidden;
    font-size: 11.5px;
    text-overflow: ellipsis;
  }

  .marke {
    padding: 1px 7px;
    border-radius: 9px;
    background: rgb(210 174 109 / 16%);
    color: var(--gold);
    font-size: 11px;
  }

  .marke.dein {
    background: rgb(143 166 196 / 16%);
    color: #b4c5db;
  }

  .bahn {
    min-width: 0;
    overflow: hidden;
  }

  .werte {
    display: flex;
    gap: 10px;
    overflow: hidden;
    font-size: 13px;
    white-space: nowrap;
  }

  .werte b {
    font-weight: 500;
  }

  .trenner {
    padding: 22px 42px 10px;
    border-bottom: 1px solid #1c1c20;
    color: var(--gold);
    font-size: 13px;
  }

  .leer {
    padding: 60px 42px;
    color: var(--grau);
    text-align: center;
  }

  .leer .knopf {
    margin-left: 14px;
    color: var(--creme);
  }

  .dank {
    padding: 14px 42px 24px;
    font-size: 11.5px;
  }

  @media (max-width: 1340px) {
    .naechte {
      --links: 190px;
      --rechts: 214px;
    }

    /* Hier bliebe neben der Tafel zu wenig für die Leiste, deshalb liegt sie darüber. */
    aside {
      position: absolute;
      inset: 0 0 0 auto;
      box-shadow: -24px 0 60px rgb(0 0 0 / 55%);
    }

    .mehr {
      display: none;
    }
  }
</style>
