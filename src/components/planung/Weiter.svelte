<script lang="ts">
  import { openWeatherSource, planSetGoal, previewUrl } from "../../lib/api";
  import { app, title } from "../../lib/app.svelte";
  import { filterShort, hours as asHours } from "../../lib/format";
  import { directionName, HOUR_MS, nightTitle, remembered, usable } from "../../lib/planung/nacht";
  import { plan } from "../../lib/planung/planung.svelte";
  import type { FilterChoice, FilterGoal, OpenProject, OpenProjects } from "../../lib/planung/types";
  import { axisX, clearText, clockMinute, overlapMs, type ClearSpan } from "../../lib/planung/woche";
  import { GOAL_HINT, goalHours, parseGoal } from "../../lib/planung/zielzeit";
  import Bahn from "./Bahn.svelte";
  import Nachtstreifen from "./Nachtstreifen.svelte";

  let { open }: { open: OpenProjects } = $props();

  let width = $state(0);
  /** Zielzeit, die gerade geändert wird: `Projekt|Filter` */
  let editing = $state<string | null>(null);
  let draft = $state("");

  const rows = $derived(
    open.projects.flatMap((entry) => {
      const project = app.projects.find((one) => one.id === entry.project);
      return project ? [{ entry, project }] : [];
    }),
  );
  /** Mehrere Ordner zum selben Objekt: Dann hilft nur der Ordnername weiter. */
  const ambiguous = (name: string) => rows.filter((row) => title(row.project).name === name).length > 1;
  const missing = $derived(
    open.projects.reduce((sum, entry) => sum + entry.filters.reduce((part, goal) => part + Math.max(0, goal.goalSeconds - goal.seconds), 0), 0),
  );
  const tonightName = $derived(nightTitle(open.night.night, plan.today ?? open.night.night));

  const choice = (filter: string): FilterChoice => (filterShort(filter) === "Dualband" ? "LP" : "IRCUT");

  /** Sichere Zeit in dieser Nacht, bei bekannten klaren Fenstern nur die darin */
  const possible = (entry: OpenProject) => (clear.length ? overlapMs(entry.sure.spans, clear) : entry.sure.usableMs);

  const clear = $derived<ClearSpan[]>(plan.weather?.nights.find((one) => one.night === open.night.night)?.clear ?? []);
  const axis = $derived({ from: clockMinute(open.night.night, open.fromMs), to: clockMinute(open.night.night, open.toMs) });
  const place = $derived.by(() => {
    const [grid, evening, wide] = [axis, open.night.night, width];
    return remembered((unixMs) => axisX(grid, clockMinute(evening, unixMs), wide));
  });
  const hourLabels = $derived.by(() => {
    const first = new Date(open.fromMs);
    first.setMinutes(0, 0, 0);
    const labels: { x: number; text: string }[] = [];
    for (let unixMs = first.getTime() + HOUR_MS; unixMs < open.toMs; unixMs += HOUR_MS) {
      const hour = new Date(unixMs).getHours();
      const x = axisX(axis, clockMinute(open.night.night, unixMs), width);
      if (hour % 3 === 0 && x > 8 && x < width - 8) labels.push({ x, text: String(hour) });
    }
    return labels;
  });
  const key = (entry: OpenProject, goal: FilterGoal) => `${entry.project}|${goal.filter}`;

  function left(entry: OpenProject, goal: FilterGoal): string {
    const rest = goal.goalSeconds - goal.seconds;
    if (rest <= 0) return "Zielzeit erreicht";
    // Versprochen wird nur, was im bekannten Himmel geht.
    return possible(entry) / 1000 >= rest ? `in dieser Nacht zu schaffen, noch ${asHours(rest)} h` : `noch ${asHours(rest)} h`;
  }

  function edit(entry: OpenProject, goal: FilterGoal) {
    editing = key(entry, goal);
    draft = goalHours(goal.goalSeconds);
  }

  async function save(entry: OpenProject, goal: FilterGoal) {
    if (editing !== key(entry, goal)) return;
    editing = null;
    // Nur geöffnet und wieder verlassen: nichts ändern, auch nicht durch Runden.
    if (draft.trim() === goalHours(goal.goalSeconds)) return;
    // Ein leeres Feld kehrt zum Vorschlag zurück.
    const seconds = parseGoal(draft);
    if (seconds === undefined) {
      app.say(GOAL_HINT);
      return;
    }
    const done = await app.attempt(() => planSetGoal(entry.project, goal.filter, seconds).then(() => true));
    if (done) await plan.load();
  }

  const focus = (node: HTMLInputElement) => node.select();
</script>

<div class="weiter">
  <div class="kopf">
    <div>
      <h1>{rows.length === 1 ? "1 offenes Projekt" : `${rows.length} offene Projekte`}</h1>
      {#if missing > 0}<p class="grau">Zusammen fehlen noch {asHours(missing)} Stunden bis zu deinen Zielzeiten.</p>{/if}
      {#if plan.suggested && plan.night === null}
        <p class="gold">Gerechnet für „{tonightName}“, vorher wird es hier nachts nicht dunkel.</p>
      {/if}
    </div>
  </div>

  {#if rows.length}
    <div class="zeile achse grau">
      <span></span><span></span><span>Belichtet</span>
      <div bind:clientWidth={width}>
        <p class="wetter">
          <span>{tonightName}{clear.length ? ` klar: ${clearText(clear, open.night)}` : ""}</span>
          {#if plan.weather}
            <button class="quelle" title="Quelle der Wetterdaten öffnen (CC BY 4.0)" onclick={() => void app.attempt(openWeatherSource)}>Wetter: Open-Meteo.com</button>
          {/if}
        </p>
        {#if width}
          <Nachtstreifen night={open.night} {axis} {width} hours={plan.weather?.forecast.hours} chances={plan.weather?.forecast.chances} {clear} />
          <svg {width} height="16" aria-hidden="true">
            {#each hourLabels as label (label.x)}<text x={label.x} y="13" text-anchor="middle">{label.text}</text>{/each}
          </svg>
        {/if}
      </div>
      <span>{clear.length ? "davon klar" : "möglich"}</span>
    </div>
    {#each rows as { entry, project } (project.id)}
      {@const best = (entry.sure.best ?? entry.new.best)}
      {@const text = title(project)}
      <div class="zeile projekt">
        <button class="foto" aria-label={`${text.name} öffnen`} onclick={() => app.openProject(project.id)}>
          {#if project.mainImage}<img src={previewUrl(project.mainImage, 320)} alt="" loading="lazy" />{/if}
        </button>
        <div class="name">
          <button onclick={() => app.openProject(project.id)}><h3>{text.name}</h3></button>
          <p class="code" title={project.name}>{ambiguous(text.name) ? project.name : (text.code ?? project.name)}</p>
        </div>
        <div class="ziele">
          {#each entry.filters as goal (goal.filter)}
            {@const share = Math.min(1, goal.seconds / goal.goalSeconds)}
            {@const night = Math.min(1 - share, possible(entry) / 1000 / goal.goalSeconds)}
            <div class="ziel zahl" class:breitband={choice(goal.filter) !== "LP"}>
              <div class="werte">
                <span>
                  <span class="gross">{asHours(goal.seconds)}</span> <span class="grau">von</span>
                  {#if editing === key(entry, goal)}
                    <input
                      class="feld"
                      inputmode="decimal"
                      aria-label="Zielzeit in Stunden"
                      bind:value={draft}
                      use:focus
                      onblur={() => void save(entry, goal)}
                      onkeydown={(event) => {
                        if (event.key === "Enter") event.currentTarget.blur();
                        if (event.key === "Escape") {
                          editing = null;
                          event.stopPropagation();
                        }
                      }}
                    /> h
                  {:else}
                    <button class="zeit" title={goal.suggested ? "Vorschlag nach Objektart. Klicken zum Ändern" : "Von dir festgelegt. Klicken zum Ändern"} onclick={() => edit(entry, goal)}>
                      {goalHours(goal.goalSeconds)} h
                    </button>
                  {/if}
                </span>
                <span class="grau klein">{filterShort(goal.filter)}</span>
              </div>
              <div class="leiste">
                <span class="voll" style:width={`${share * 100}%`}></span>
                {#if share < 1 && night > 0}<span class="nacht" style:width={`${night * 100}%`}></span>{/if}
              </div>
              <p class="grau klein">{left(entry, goal)}</p>
            </div>
          {/each}
        </div>
        <Bahn
          altitudes={entry.altitudes}
          sure={entry.sure.spans}
          fresh={entry.new.spans}
          clear={clear.length ? clear : null}
          {place}
          filter={choice(entry.filters[0]?.filter ?? "LP")}
          grid={open}
          night={open.night}
          {width}
          height={54}
        />
        <div class="zahl">
          {#if entry.sure.usableMs > 0}
            <span class="gross">{usable(possible(entry))}</span>
            {#if best}<p class="grau klein">bis {Math.round(best.altitude)}° hoch</p>{/if}
          {:else if entry.new.usableMs > 0 && best}
            <span class="gross grau">{usable(entry.new.usableMs)}</span>
            <p class="grau klein">nur in neuer Richtung: {directionName(best.azimuth)}</p>
          {:else}
            <span class="grau">geht nicht</span>
          {/if}
        </div>
      </div>
    {/each}
    <p class="fuss grau klein">
      Klick auf die Zielzeit ändert sie, ein leeres Feld stellt den Vorschlag wieder her{#if plan.goals}: Sternhaufen {goalHours(plan.goals.cluster)} h, helle
        Nebel {goalHours(plan.goals.bright)} h, schwache Nebel und Galaxien {goalHours(plan.goals.faint)} h{/if}. Die Vorschläge änderst du in den
      <button class="verweis" onclick={() => app.openSettings("zielzeiten")}>Einstellungen</button>.
    </p>
  {:else}
    <p class="leer grau">Alle Projekte sind abgeschlossen. Auf der Projektseite lässt sich eines wieder öffnen.</p>
  {/if}
</div>

<style>
  .weiter {
    height: 100%;
    overflow-y: auto;
    padding: 20px 28px;
  }

  h1 {
    font: 400 27px/1.2 var(--serif);
  }

  h3 {
    font: 400 20px/1.25 var(--serif);
  }

  .grau {
    color: var(--grau);
  }

  .gold {
    color: var(--gold);
  }

  .klein {
    font-size: 12.5px;
  }

  .gross {
    font-size: 17px;
  }

  .zeile {
    display: grid;
    grid-template-columns: 104px minmax(130px, 240px) minmax(200px, 380px) minmax(120px, 1fr) 150px;
    align-items: center;
    column-gap: 26px;
  }

  .achse {
    align-items: end;
    margin-top: 12px;
    padding-bottom: 8px;
    font-size: 12.5px;
  }

  .wetter {
    margin-bottom: 4px;
    display: flex;
    justify-content: space-between;
    gap: 16px;
    font-size: 12.5px;
    white-space: nowrap;
  }

  .achse svg {
    display: block;
  }

  .achse text {
    fill: var(--grau);
    font: 11.5px var(--sans);
  }

  .quelle {
    color: var(--grau-dunkel);
    font-size: 11.5px;
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .quelle:hover {
    color: var(--creme);
  }

  .projekt {
    min-height: 101px;
    padding: 8px 0;
    border-top: 1px solid #1c1c20;
  }

  .foto {
    width: 104px;
    height: 84px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--flaeche);
  }

  .foto img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .name {
    min-width: 0;
  }

  .name button {
    text-align: left;
  }

  .name button:hover h3 {
    color: var(--gold);
  }

  .code {
    overflow: hidden;
    font-size: 12px;
    text-overflow: ellipsis;
  }

  .ziele {
    display: grid;
    gap: 12px;
  }

  .werte {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    min-height: 28px;
  }

  .zeit {
    border-bottom: 1px dashed var(--gold-matt);
    font-size: 15px;
  }

  .zeit:hover {
    color: var(--gold);
  }

  .werte input {
    width: 58px;
    height: 26px;
    padding: 0 8px;
    text-align: right;
  }

  .leiste {
    display: flex;
    height: 8px;
    margin: 3px 0 5px;
    overflow: hidden;
    border-radius: 4px;
    background: #1b1f2a;
  }

  .voll {
    background: var(--gold);
  }

  .nacht {
    background: repeating-linear-gradient(120deg, var(--gold-matt) 0 4px, transparent 4px 8px);
  }

  .breitband .voll {
    background: #8fa6c4;
  }

  .breitband .nacht {
    background: repeating-linear-gradient(120deg, #6d8098 0 4px, transparent 4px 8px);
  }

  .fuss {
    padding: 12px 0 20px;
    border-top: 1px solid #1c1c20;
  }

  .verweis {
    color: var(--creme);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .leer {
    margin-top: 80px;
    text-align: center;
  }
</style>
