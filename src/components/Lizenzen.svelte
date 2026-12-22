<script lang="ts">
  // Lizenztexte aller Bibliotheken im Programm. Die Datei baut werkzeuge/lizenzen-bauen.mjs, geladen wird sie erst hier.
  import { app } from "../lib/app.svelte";
  import { dialogKey } from "../lib/dialog";
  import { integer } from "../lib/format";

  interface Library {
    name: string;
    version: string;
    license: string;
    url: string;
    /** Stellen in `texts` */
    texts: number[];
  }

  let { onclose }: { onclose: () => void } = $props();

  let packages = $state.raw<Library[]>([]);
  let texts = $state.raw<string[]>([]);
  let query = $state("");
  let picked = $state.raw<Library | null>(null);

  $effect(() => {
    void app.attempt(() => import("../lib/lizenzen/lizenzen.json")).then((file) => {
      if (!file) return;
      packages = file.default.packages;
      texts = file.default.texts;
    });
  });

  const shown = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return packages.filter((one) => {
      const text = `${one.name} ${one.license}`.toLowerCase();
      return words.every((word) => text.includes(word));
    });
  });
  /** Rechts steht immer ein Text aus der Liste links, auch nach dem Filtern. */
  const selected = $derived(picked && shown.includes(picked) ? picked : (shown[0] ?? null));
</script>

<svelte:window onkeydowncapture={(event) => dialogKey(event, onclose)} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="lizenzen-titel">
    <header>
      <div>
        <h2 id="lizenzen-titel">Lizenzen der Programmbibliotheken</h2>
        <p class="grau">{packages.length ? `${integer(packages.length)} Bibliotheken stecken in dieser App.` : "Wird geladen …"}</p>
      </div>
      <button class="knopf" onclick={onclose}>Schließen</button>
    </header>
    <div class="inhalt">
      <div class="liste">
        <input class="feld" type="search" placeholder="Name oder Lizenz" aria-label="Bibliotheken filtern" bind:value={query} />
        <ul>
          {#each shown as one (`${one.name} ${one.version}`)}
            <li>
              <button class:aktiv={selected === one} aria-pressed={selected === one} onclick={() => (picked = one)}>
                <b>{one.name} <span class="zahl">{one.version}</span></b>
                <small>{one.license}</small>
              </button>
            </li>
          {:else}
            {#if packages.length}<li class="grau leer">Nichts gefunden</li>{/if}
          {/each}
        </ul>
      </div>
      {#if selected}
        {#key selected}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div class="text" tabindex="0" role="region" aria-label={`Lizenz von ${selected.name}`}>
            <h3>{selected.name} <span class="grau">{selected.version}</span></h3>
            {#if selected.url}<p class="grau adresse">{selected.url}</p>{/if}
            {#each selected.texts as index (index)}<pre>{texts[index]}</pre>{/each}
          </div>
        {/key}
      {/if}
    </div>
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
    display: flex;
    flex-direction: column;
    width: min(1080px, calc(100vw - 48px));
    height: calc(100vh - 80px);
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
  }

  header {
    display: flex;
    align-items: start;
    justify-content: space-between;
    padding: 24px 32px 16px;
  }

  h2 {
    font: 400 24px/1.2 var(--serif);
  }

  .grau {
    color: var(--grau);
  }

  .inhalt {
    display: grid;
    flex: 1;
    grid-template-columns: 300px 1fr;
    min-height: 0;
    border-top: 1px solid var(--linie);
  }

  .liste {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--linie);
  }

  .liste input {
    margin: 14px 16px;
  }

  ul {
    flex: 1;
    overflow-y: auto;
  }

  li button {
    width: 100%;
    padding: 7px 16px;
    border-left: 2px solid transparent;
    text-align: left;
  }

  li button:hover {
    background: var(--flaeche-hell);
  }

  li .aktiv {
    border-color: var(--gold);
    background: var(--flaeche-hell);
  }

  li b {
    display: block;
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  small,
  li b span {
    color: var(--grau);
    font-size: 12.5px;
    font-weight: 400;
  }

  .leer {
    padding: 7px 18px;
  }

  .text {
    padding: 18px 28px 28px;
    overflow-y: auto;
    user-select: text;
  }

  h3 {
    margin-bottom: 4px;
    font: 400 18px/1.3 var(--serif);
    overflow-wrap: anywhere;
  }

  .adresse {
    margin-bottom: 14px;
    font-size: 13px;
  }

  pre {
    margin-bottom: 28px;
    font: 400 12.5px/1.55 ui-monospace, Consolas, monospace;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  pre + pre {
    padding-top: 24px;
    border-top: 1px solid var(--linie);
  }
</style>
