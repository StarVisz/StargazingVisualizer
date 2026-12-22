<script lang="ts">
  // Die nächsten sieben Nächte untereinander an derselben Uhrzeit-Leiste. Gold ist wahrscheinlich klarer Himmel.
  import { openWeatherSource } from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import { clock, darkWord, usable } from "../../lib/planung/nacht";
  import { plan } from "../../lib/planung/planung.svelte";
  import type { PlanNight } from "../../lib/planung/types";
  import { axisTicks, certainty, nightState, type WeekAxis } from "../../lib/planung/woche";
  import Mond from "./Mond.svelte";
  import Nachtstreifen from "./Nachtstreifen.svelte";

  interface Props {
    /** Sieben Nächte, dazu die gewählte, falls sie weiter weg liegt */
    nights: PlanNight[];
    selected: string;
    today: string;
    axis: WeekAxis;
    now: number;
    /** Breite der Leiste in Pixeln, für die Zeilen darunter */
    width?: number;
    onselect: (night: string) => void;
  }

  let { nights, selected, today, axis, now, width = $bindable(0), onselect }: Props = $props();

  const forecast = $derived(plan.weather?.forecast ?? null);
  const byNight = $derived(new Map(plan.weather?.nights.map((one) => [one.night, one]) ?? []));

  const noon = (night: string) => new Date(`${night}T12:00:00`);
  const dayName = (night: string) =>
    night === today ? "Heute" : noon(night).toLocaleDateString("de-DE", { weekday: "short" });
  function dates(night: string): string {
    const evening = noon(night);
    const morning = new Date(evening);
    morning.setDate(morning.getDate() + 1);
    const month = (date: Date) => date.toLocaleDateString("de-DE", { month: "short" });
    const first = evening.getMonth() === morning.getMonth() ? `${evening.getDate()}.` : `${evening.getDate()}. ${month(evening)}`;
    return `${first}/${morning.getDate()}. ${month(morning)}`;
  }

  function summary(night: PlanNight): { main: string; more: string } {
    if (!plan.weatherEnabled || !plan.weather) return { main: "", more: `${darkWord(night)} ${usable(night.toMs - night.fromMs)}` };
    const weather = byNight.get(night.night);
    const clear = weather?.clear ?? null;
    const state = nightState(clear, weather?.clouds ?? null);
    if (state === "unknown" || !clear) return { main: "", more: "noch keine Vorhersage" };
    if (state === "overcast") return { main: "", more: "bedeckt" };
    if (state === "mixed") return { main: "", more: "kaum klare Stunden" };
    const total = clear.reduce((sum, span) => sum + span.toMs - span.fromMs, 0);
    const known = clear.every((span) => span.chance !== null);
    const chance = known ? clear.reduce((sum, span) => sum + (span.chance ?? 0) * (span.toMs - span.fromMs), 0) / total : null;
    return { main: `${usable(total)} klar`, more: certainty(chance).label };
  }
</script>

<div class="woche" data-tour="woche">
  <div class="raster kopf">
    <h1>Wann wird es klar?</h1>
    <div class="leiste" bind:clientWidth={width}>
      <svg {width} height="14" aria-hidden="true">
        {#each axisTicks(axis, width) as tick (tick.minute)}
          {#if tick.label}<text x={tick.x} y="11" text-anchor="middle">{tick.label}</text>{/if}
        {/each}
      </svg>
    </div>
    <div class="quelle">
      {#if plan.weatherEnabled}
        <button
          title={plan.weatherProblem ?? "Quelle der Wetterdaten öffnen (CC BY 4.0), Vorhersagen von DWD und ECMWF"}
          onclick={() => void app.attempt(openWeatherSource)}>Wetter: Open-Meteo.com</button
        >
      {/if}
    </div>
  </div>

  {#each nights as night (night.night)}
    {@const text = summary(night)}
    {@const on = night.night === selected}
    <button
      class="raster nacht"
      class:an={on}
      aria-pressed={on}
      title={night.kind === "dark"
        ? `Dunkel ${clock(night.fromMs)} bis ${clock(night.toMs)}`
        : `Dämmerung ${clock(night.fromMs)} bis ${clock(night.toMs)}. Um die Sommersonnenwende wird es nicht ganz dunkel.`}
      onclick={() => onselect(night.night)}
    >
      <span class="tag"><b>{dayName(night.night)}</b><span>{dates(night.night)}</span></span>
      <Nachtstreifen
        {night}
        {axis}
        {width}
        height={on ? 30 : 22}
        hours={forecast?.hours}
        chances={forecast?.chances}
        clear={byNight.get(night.night)?.clear}
        nowMs={night.night === today ? now : null}
      />
      <span class="info">
        {#if text.main}<b class="zahl">{text.main}</b>{/if}
        <span>{text.more}</span>
        <span class="mond zahl" title="Mond, beleuchteter Anteil">
          <Mond share={night.moonIllumination} waxing={night.moonWaxing} />{Math.round(night.moonIllumination * 100)} %
        </span>
      </span>
    </button>
  {/each}

  {#if plan.weatherEnabled === false}
    <p class="einschalten">
      <span>
        Wo es klar wird, zeigt die App mit eingeschaltetem Wetter. Dafür geht dein Standort auf etwa 10 km gerundet an Open-Meteo.com, der Dienst
        bewahrt Anfragen 90 Tage auf.
      </span>
      <button class="knopf" onclick={async () => (await plan.setWeather(true)) && plan.loadWeather()}>Wetter einschalten</button>
    </p>
  {:else if plan.weatherProblem}
    <p class="einschalten">
      <span>{plan.weatherProblem}</span>
      <button class="knopf" onclick={() => void plan.loadWeather()}>Noch einmal versuchen</button>
    </p>
  {/if}
</div>

<style>
  .woche {
    flex: none;
    padding: 18px 28px 0;
  }

  .raster {
    display: grid;
    grid-template-columns: var(--links) minmax(60px, 1fr) var(--rechts);
    align-items: center;
    column-gap: 20px;
    width: 100%;
    /* Mit dem Rand der Zeilen zusammen 14 px, sonst stünde die Leiste einen Pixel daneben. */
    padding: 0 13px;
    border: 1px solid transparent;
  }

  .kopf {
    align-items: end;
    margin-bottom: 5px;
  }

  h1 {
    font: 400 23px/1.2 var(--serif);
    white-space: nowrap;
  }

  .leiste {
    min-width: 0;
  }

  .leiste svg {
    display: block;
  }

  text {
    fill: var(--grau);
    font: 11.5px var(--sans);
  }

  .quelle {
    color: var(--grau-dunkel);
    font-size: 11.5px;
    text-align: right;
  }

  .quelle button {
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .quelle button:hover {
    color: var(--creme);
  }

  .nacht {
    height: 34px;
    border-radius: 6px;
    text-align: left;
  }

  .nacht:hover {
    background: rgb(255 255 255 / 2.5%);
  }

  .nacht.an {
    height: 46px;
    border-color: var(--linie-hell);
    background: var(--flaeche-hell);
  }

  .tag {
    display: flex;
    align-items: baseline;
    gap: 10px;
    overflow: hidden;
    white-space: nowrap;
  }

  .tag b {
    min-width: 52px;
    font: 400 17px var(--serif);
  }

  .tag span {
    color: var(--grau-dunkel);
    font-size: 12.5px;
  }

  .info {
    display: flex;
    align-items: center;
    gap: 9px;
    color: var(--grau);
    font-size: 13px;
    white-space: nowrap;
  }

  .info b {
    color: var(--creme);
    font-weight: 500;
  }

  .mond {
    display: flex;
    align-items: center;
    gap: 7px;
    margin-left: auto;
    font-size: 12px;
  }

  .einschalten {
    display: flex;
    align-items: center;
    gap: 20px;
    margin: 10px 14px 0;
    color: var(--grau);
    font-size: 13px;
  }

  .einschalten .knopf {
    flex: none;
    color: var(--creme);
  }
</style>
