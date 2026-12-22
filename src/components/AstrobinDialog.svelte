<script lang="ts">
  import { astrobinSettings, setAstrobinSettings } from "../lib/api";
  import { dialogKey } from "../lib/dialog";
  import { app } from "../lib/app.svelte";
  import { filterLabel } from "../lib/format";
  import { astrobinCsv } from "../lib/quality";
  import type { AstrobinSettings, LightQuality, SessionRow } from "../lib/types";

  interface Props {
    sessions: SessionRow[];
    lights: LightQuality[];
    onclose: () => void;
  }

  let { sessions, lights, onclose }: Props = $props();

  let settings = $state<AstrobinSettings | null>(null);

  $effect(() => {
    void app.attempt(astrobinSettings).then((result) => {
      if (result) settings = result;
    });
  });

  const filters = $derived([...new Set(sessions.map((row) => row.filter))].toSorted());
  const csv = $derived(settings ? astrobinCsv(sessions, lights, settings) : "");
  const missing = $derived(settings ? filters.filter((filter) => !settings!.filters[filter]) : []);

  async function save() {
    if (!settings) return;
    await app.attempt(() => setAstrobinSettings($state.snapshot(settings!)));
  }

  async function copy() {
    await navigator.clipboard.writeText(csv);
    app.say("AstroBin-Tabelle kopiert. Auf AstroBin unter „Acquisition details“ → „Import CSV“ einfügen.", "info");
  }
</script>

<svelte:window onkeydowncapture={(event) => dialogKey(event, onclose)} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="astrobin-titel">
    <h2 id="astrobin-titel">Belichtungstabelle für AstroBin</h2>
    <p class="erklaerung">
      Je Nacht, Filter und Belichtungszeit eine Zeile. Der Dualband-Filter zählt einmal, wie AstroBin es erwartet. Die
      Tabelle enthält keinen Aufnahmeort. Gemessene Halbwertsbreiten gehen als „meanFwhm“ mit.
    </p>

    {#if settings}
      <div class="filter">
        <p class="etikett">AstroBin-Nummer der Filter</p>
        {#each filters as filter (filter)}
          <label>
            <span>{filterLabel(filter)}</span>
            <input
              class="feld zahl"
              inputmode="numeric"
              placeholder="z. B. 4321"
              value={settings.filters[filter] ?? ""}
              onchange={(event) => {
                settings!.filters[filter] = event.currentTarget.value.trim();
                void save();
              }}
            />
          </label>
        {/each}
        <p class="hinweis">
          Die Nummer steht in der Adresse der Filterseite in AstroBins Ausrüstungsdatenbank. Ohne Nummer bleibt die Spalte
          leer, dann wählst du den Filter auf AstroBin aus.
        </p>
        <label class="haken">
          <input
            type="checkbox"
            checked={settings.sensorTemperature}
            onchange={(event) => {
              settings!.sensorTemperature = event.currentTarget.checked;
              void save();
            }}
          />
          Sensortemperatur als „sensorCooling“ mitschicken (dein Sensor ist ungekühlt, der Wert ist die gemessene
          Temperatur)
        </label>
      </div>

      <pre class="code">{csv}</pre>
      {#if missing.length}
        <p class="hinweis">Ohne Nummer: {missing.map(filterLabel).join(", ")}.</p>
      {/if}
      <div class="knoepfe">
        <button class="knopf" onclick={onclose}>Schließen</button>
        <button class="knopf haupt" onclick={copy}>Kopieren</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .hintergrund {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: grid;
    place-items: center;
    background: rgb(8 10 17 / 72%);
  }

  .dialog {
    width: min(720px, calc(100vw - 48px));
    max-height: calc(100vh - 80px);
    overflow-y: auto;
    padding: 28px 30px 24px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche-hell);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
  }

  h2 {
    margin-bottom: 12px;
    font: 400 24px/1.25 var(--serif);
  }

  .erklaerung,
  .hinweis {
    color: var(--grau);
    font-size: 13px;
  }

  .filter {
    display: grid;
    gap: 8px;
    margin: 18px 0;
  }

  label {
    display: grid;
    grid-template-columns: 200px 140px;
    align-items: center;
    gap: 12px;
  }

  .haken {
    display: flex;
    gap: 10px;
    margin-top: 6px;
    font-size: 13px;
  }

  pre {
    max-height: 260px;
    overflow: auto;
    margin: 0;
    padding: 12px 14px;
    border: 1px solid var(--linie);
    border-radius: 6px;
    background: var(--nacht);
    font-size: 12px;
    user-select: text;
  }

  .knoepfe {
    display: flex;
    justify-content: flex-end;
    gap: 12px;
    margin-top: 18px;
  }

  .haupt {
    border-color: var(--gold-matt);
    color: var(--gold);
  }
</style>
