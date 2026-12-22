<script lang="ts">
  import { untrack } from "svelte";
  import Merkliste from "../components/planung/Merkliste.svelte";
  import Muster from "../components/planung/Muster.svelte";
  import Naechte from "../components/planung/Naechte.svelte";
  import Weiter from "../components/planung/Weiter.svelte";
  import { app } from "../lib/app.svelte";
  import { placeName, plan, type PlanTab } from "../lib/planung/planung.svelte";
  import { scopes } from "../lib/teleskope.svelte";

  const TABS: [PlanTab, string][] = [
    ["naechte", "Nächte"],
    ["weiter", "Weiter belichten"],
    ["merkliste", "Merkliste"],
  ];
  const counts = $derived<Partial<Record<PlanTab, number>>>({
    weiter: plan.projects?.projects.length,
    merkliste: plan.wishes.length || undefined,
  });

  // Nach jedem Einlesen und jeder Wahl von Standort, Teleskop oder Nacht neu rechnen.
  $effect(() => {
    void app.revision;
    void scopes.revision;
    void plan.place;
    void plan.night;
    untrack(() => void plan.load());
  });

  $effect(() => {
    const timer = setInterval(() => plan.tick(), 60_000);
    return () => clearInterval(timer);
  });

  // Das Wetter hängt nur am Standort. Beim Öffnen des Bereichs einmal, Rust fragt höchstens stündlich.
  $effect(() => {
    void plan.place;
    untrack(() => void plan.loadWeather());
  });
</script>

<Muster />
<div class="seite">
  <nav class="reiter" aria-label="Planung">
    {#each TABS as [key, label] (key)}
      <button class:aktiv={plan.tab === key} data-tour={`reiter-${key}`} aria-current={plan.tab === key ? "page" : undefined} onclick={() => (plan.tab = key)}>
        {label}{#if counts[key] !== undefined}<small class="zahl">{counts[key]}</small>{/if}
      </button>
    {/each}
    <div class="womit" data-tour="womit">
      {#if plan.places.length > 1}
        <label>
          <span>Standort</span>
          <select value={plan.tonight?.place.id ?? plan.places[0]?.id} onchange={(event) => (plan.place = Number(event.currentTarget.value))}>
            {#each plan.places as place (place.id)}<option value={place.id}>{placeName(place)}</option>{/each}
          </select>
        </label>
      {/if}
      {#if scopes.own.length > 1}
        <label>
          <span>Teleskop</span>
          <select value={scopes.active.id} onchange={(event) => void scopes.choose(scopes.own.map((one) => one.id), event.currentTarget.value)}>
            {#each scopes.own as one (one.id)}<option value={one.id}>{one.name}</option>{/each}
          </select>
        </label>
      {/if}
      <button class="aendern" title="Standorte, Teleskop und Wetter in den Einstellungen" onclick={() => app.openSettings("standorte")}>Einrichten</button>
    </div>
  </nav>

  <div class="inhalt" class:veraltet={plan.loading && plan.tonight !== null}>
    {#if plan.tab === "merkliste"}
      <Merkliste />
    {:else if plan.problem}
      <div class="leer">
        <p>{plan.problem}</p>
        {#if !plan.places.length}
          <button class="knopf haupt" onclick={() => app.openSettings("standorte")}>Standort festlegen</button>
        {:else}
          <button class="knopf" onclick={() => plan.reset()}>
            {plan.night !== null ? "Zurück zu heute" : plan.place !== null ? "Zum voreingestellten Standort" : "Noch einmal versuchen"}
          </button>
        {/if}
      </div>
    {:else if !plan.tonight || !plan.projects}
      <p class="leer">Die Nacht wird berechnet …</p>
    {:else if plan.tab === "naechte"}
      <Naechte tonight={plan.tonight} />
    {:else}
      <Weiter open={plan.projects} />
    {/if}
  </div>
</div>

<style>
  .seite {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .reiter {
    display: flex;
    flex: none;
    gap: 26px;
    margin: 0 28px;
    border-bottom: 1px solid var(--linie);
  }

  .reiter button {
    position: relative;
    height: 49px;
    color: var(--grau);
  }

  .reiter button:hover,
  .reiter button.aktiv {
    color: var(--creme);
  }

  .womit {
    display: flex;
    align-items: center;
    gap: 20px;
    margin-left: auto;
    color: var(--grau);
    font-size: 13px;
  }

  .womit label {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .womit select {
    max-width: 180px;
    padding: 3px 2px;
    border: 0;
    border-radius: 4px;
    background: var(--nacht);
    color: var(--creme);
    cursor: pointer;
  }

  .womit select:hover {
    color: var(--gold);
  }

  .aendern {
    text-decoration: underline;
    text-decoration-color: var(--linie-hell);
    text-underline-offset: 4px;
  }

  .reiter button.aktiv::after {
    content: "";
    position: absolute;
    inset: auto 0 -1px;
    height: 2px;
    background: var(--gold);
  }

  small {
    margin-left: 6px;
    color: var(--grau-dunkel);
    font-size: 12px;
  }

  .inhalt {
    flex: 1;
    min-height: 0;
    transition: opacity 0.15s;
  }

  /* Beim Blättern bleibt die alte Nacht kurz stehen, statt alles leer zu räumen. */
  .inhalt.veraltet {
    opacity: 0.6;
  }

  .leer .knopf {
    margin-top: 18px;
  }

  .leer {
    max-width: 560px;
    margin: 90px auto 0;
    color: var(--grau);
    text-align: center;
  }
</style>
