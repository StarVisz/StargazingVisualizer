<script lang="ts">
  // Welche Karten auf dem PC liegen und welche es noch gibt.
  import { ask } from "@tauri-apps/plugin-dialog";
  import { bytes, integer, monthLabel } from "../../lib/format";
  import { map, type MapPackage } from "../../lib/karte/karte.svelte";

  const packages = $derived(map.status?.packages ?? []);
  const present = $derived(packages.filter((one) => one.state === "ready"));
  /** Am Anfang offen, wenn noch keine Karte da ist. Danach entscheidet nur der Nutzer: Beim Laden darf nichts zuklappen. */
  let open = $state(!map.status?.packages.some((one) => one.state === "ready"));
  const used = $derived(present.reduce((sum, one) => sum + (one.bytes ?? 0), 0));

  async function remove(one: MapPackage) {
    const sure = await ask("Deine Standorte bleiben. Du kannst die Karte jederzeit wieder laden.", {
      title: `Karte „${one.name}“ vom PC löschen?`,
      kind: "warning",
      okLabel: "Löschen",
      cancelLabel: "Zurück",
    });
    if (sure) await map.remove(one.id);
  }

  /** `20261222` oder `2026-12-22…`, je nachdem, was in der Datei steht */
  function dataDate(text: string | null): string {
    const parts = text?.match(/^(\d{4})-?(\d{2})/);
    return parts ? `, Stand ${monthLabel(`${parts[1]}-${parts[2]}`, true)}` : "";
  }
</script>

<details class="pakete" bind:open>
  <summary>
    Karten
    <span class="grau">{present.length ? `${present.length} von ${integer(packages.length)} auf diesem PC, ${bytes(used)}` : "noch keine auf diesem PC"}</span>
  </summary>
  <p class="grau">
    Lade nur, was du brauchst. Jede Karte wird einmal geladen und liegt dann auf deinem PC, so erfährt niemand, welche Gegend du dir ansiehst.
  </p>
  <ul>
    {#each packages as one (one.id)}
      <li class:da={one.state === "ready"}>
        <div>
          <strong>{one.name}</strong>
          <small>
            {#if one.state === "loading" && map.progress?.id === one.id}
              {bytes(map.progress.done)} von {bytes(map.progress.total)}
            {:else if one.state === "broken"}
              <span class="rot">Nicht lesbar: {one.problem}</span>
            {:else}
              {one.detail} {one.bytes === null ? "" : bytes(one.bytes)}{dataDate(one.dataDate)}
            {/if}
          </small>
          {#if one.state === "loading"}
            <progress max={map.progress?.total ?? 1} value={map.progress?.id === one.id ? map.progress.done : 0} aria-label={`${one.name} wird geladen`}></progress>
          {/if}
        </div>
        {#if one.state === "loading"}
          <button class="knopf" onclick={() => void map.cancel(one.id)}>Abbrechen</button>
        {:else if one.state === "waiting"}
          <button class="knopf" onclick={() => void map.cancel(one.id)}>Wartet, abbrechen</button>
        {:else if one.state === "ready"}
          <button class="knopf" onclick={() => void remove(one)}>Löschen</button>
        {:else if one.bytes === null}
          <span class="grau">noch nicht verfügbar</span>
        {:else}
          <button class="knopf haupt" onclick={() => void map.download(one.id)}>{one.state === "broken" ? "Neu laden" : "Laden"}</button>
        {/if}
      </li>
    {/each}
  </ul>
</details>

<style>
  .pakete {
    margin-top: 18px;
  }

  summary {
    font: 400 18px/1.3 var(--serif);
    cursor: pointer;
  }

  summary .grau {
    margin-left: 8px;
    font: 13px var(--sans);
  }

  p {
    max-width: 860px;
    margin: 8px 0 14px;
  }

  ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(420px, 1fr));
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 10px 14px;
    border: 1px solid var(--linie);
    border-radius: 6px;
    background: var(--flaeche);
  }

  li.da {
    border-color: var(--gold-matt);
  }

  li > div {
    flex: 1;
    min-width: 0;
  }

  li > button,
  li > span {
    flex: none;
  }

  strong {
    font-weight: 500;
  }

  small {
    display: block;
    color: var(--grau);
    font-size: 12.5px;
  }

  progress {
    display: block;
    width: 100%;
    height: 4px;
    margin-top: 6px;
    accent-color: var(--gold);
  }

  .grau {
    color: var(--grau);
  }

  .rot {
    color: var(--rot);
  }
</style>
