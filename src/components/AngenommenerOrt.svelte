<script lang="ts">
  // Manche Teleskope (DWARF) schreiben keinen Aufnahmeort in ihre Dateien. Dann nimmt die App einen Standort an, je
  // Projekt änderbar. Der Hinweis fehlt, wenn alle Aufnahmen ihren Ort selbst nennen.
  import { planAssumedPlace, planPlaces, planSetAssumedPlace } from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { integer } from "../lib/format";
  import { placeName, plan } from "../lib/planung/planung.svelte";
  import type { AssumedPlace } from "../lib/planung/types";

  let { id }: { id: number } = $props();

  let assumed = $state.raw<AssumedPlace | null>(null);

  $effect(() => {
    void app.revision;
    const wanted = id;
    void app.attempt(() => planAssumedPlace(wanted)).then(async (result) => {
      if (wanted !== id || result === undefined) return;
      if (result) plan.places = (await app.attempt(planPlaces)) ?? plan.places;
      if (wanted === id) assumed = result;
    });
  });

  async function choose(place: number) {
    // Höhen und Nächte des Projekts hängen am Ort und kommen danach neu.
    if (await app.attempt(() => planSetAssumedPlace(id, place).then(() => true))) await app.refresh();
  }
</script>

{#if assumed && assumed.frames > 0}
  <div class="ort">
    <p>
      {assumed.frames === 1 ? "1 Aufnahme nennt" : `${integer(assumed.frames)} Aufnahmen nennen`} keinen Aufnahmeort.
      {#if assumed.place === null}
        Höhe und Mond fehlen deshalb.
        <button class="link" onclick={() => app.openSettings("standorte")}>Standort festlegen</button>
      {:else}
        {assumed.manual ? "Gerechnet ist mit dem Standort, den du gewählt hast." : "Angenommen ist dein Standort beim ersten Einlesen."}
      {/if}
    </p>
    {#if assumed.place !== null}
      <select
        class="feld"
        aria-label="Standort dieser Aufnahmen"
        value={assumed.place}
        onchange={(event) => void choose(Number(event.currentTarget.value))}
      >
        {#each plan.places as place (place.id)}
          <option value={place.id}>{placeName(place)}</option>
        {/each}
      </select>
    {/if}
  </div>
{/if}

<style>
  .ort {
    display: flex;
    flex-direction: column;
    align-items: start;
    gap: 8px;
    margin: 6px 0 12px;
    color: var(--grau);
    font-size: 12.5px;
  }

  .link {
    color: var(--gold);
    text-decoration: underline;
    text-underline-offset: 2px;
  }
</style>
