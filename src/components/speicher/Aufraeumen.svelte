<script lang="ts">
  import * as api from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import { bytes, integer } from "../../lib/format";
  import { planner } from "../../lib/planner.svelte";
  import { CLEANUP_LABELS, cleanupDrive } from "../../lib/speicher";
  import { storageData } from "../../lib/speicher.svelte";
  import type { CleanupOffer } from "../../lib/types";

  let chosen = $state<string[]>([]);

  const cleanup = $derived(storageData.cleanup);
  const groups = $derived.by(() => {
    const byDrive = new Map<string, CleanupOffer[]>();
    for (const offer of cleanup ?? []) byDrive.set(cleanupDrive(offer), [...(byDrive.get(cleanupDrive(offer)) ?? []), offer]);
    return [...byDrive.entries()].sort(([a], [b]) => a.localeCompare(b));
  });
  // Nach einem Auftrag sind manche Angebote weg, sie zählen dann nicht mehr als gewählt.
  const picked = $derived((cleanup ?? []).filter((offer) => chosen.includes(offer.key)));

  /** Ein Auftrag räumt immer nur ein Laufwerk auf. */
  function toggle(offer: CleanupOffer) {
    chosen = chosen.includes(offer.key)
      ? chosen.filter((key) => key !== offer.key)
      : [...picked.filter((other) => cleanupDrive(other) === cleanupDrive(offer)).map((other) => other.key), offer.key];
  }

  const files = (count: number) => (count === 1 ? "1 Datei" : `${integer(count)} Dateien`);
</script>

<section>
  <h2>Aufräumen</h2>
  <p class="einleitung">
    Alles geht in den Papierkorb und lässt sich von dort wiederherstellen. Angeboten wird nur, was sich aus den
    Einzelaufnahmen neu erzeugen lässt oder geprüft doppelt vorliegt.
  </p>
  <button class="knopf" disabled={storageData.searching || app.archiveRunning} onclick={() => storageData.search()}>
    {storageData.searching ? "Sucht …" : cleanup ? "Neu suchen" : "Nach Überflüssigem suchen"}
  </button>
  {#if cleanup && cleanup.length === 0}
    <p class="leise abstand">Nichts gefunden, das sich sicher aufräumen ließe.</p>
  {/if}
  {#each groups as [letter, items] (letter)}
    <h3>Laufwerk {letter}</h3>
    <ul>
      {#each items as offer (offer.key)}
        <li>
          <label>
            <input type="checkbox" checked={chosen.includes(offer.key)} onchange={() => toggle(offer)} />
            <span class="text">
              <span class="etikett">{CLEANUP_LABELS[offer.kind]}</span>
              <strong>{offer.title}</strong>
              <span class="leise">{offer.detail}</span>
            </span>
            <span class="zahl menge">{files(offer.files)}</span>
            <span class="zahl menge">{bytes(offer.bytes)}</span>
          </label>
        </li>
      {/each}
    </ul>
  {/each}
  {#if picked.length > 0}
    <div class="auswahl">
      <span class="zahl">{picked.length} ausgewählt, {bytes(picked.reduce((sum, offer) => sum + offer.bytes, 0))}</span>
      <button
        class="knopf voll"
        disabled={planner.busy || app.archiveRunning}
        onclick={() => planner.open(() => api.planCleanup(picked.map((offer) => offer.key)), { onstarted: () => (chosen = []) })}
      >
        In den Papierkorb …
      </button>
    </div>
  {/if}
</section>

<style>
  section {
    padding-bottom: 40px;
  }

  h2 {
    margin-bottom: 8px;
    font: 400 24px/1.2 var(--serif);
  }

  h3 {
    margin: 26px 0 10px;
    color: var(--grau);
    font: 400 17px/1.2 var(--serif);
  }

  .einleitung {
    max-width: 760px;
    margin-bottom: 18px;
    color: var(--grau);
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  .abstand {
    margin-top: 14px;
  }

  label {
    display: grid;
    grid-template-columns: 22px 1fr 110px 100px;
    gap: 14px;
    align-items: start;
    padding: 12px 0;
    border-top: 1px solid var(--linie);
    cursor: pointer;
  }

  input {
    margin-top: 3px;
    accent-color: var(--gold);
  }

  .text {
    display: grid;
    gap: 2px;
  }

  .text strong {
    font-weight: 500;
    word-break: break-all;
  }

  .menge {
    text-align: right;
  }

  .auswahl {
    position: sticky;
    bottom: 0;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 18px;
    margin-top: 16px;
    padding: 14px 0 20px;
    border-top: 1px solid var(--linie-hell);
    background: var(--nacht);
  }
</style>
