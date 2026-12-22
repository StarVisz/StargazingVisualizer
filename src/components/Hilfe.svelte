<script lang="ts">
  // Fragezeichen oben rechts: startet Rundgänge. Beim ersten Öffnen eines Bereichs bietet es dessen Führung an.
  import { app } from "../lib/app.svelte";
  import { guide } from "../lib/rundgang/rundgang.svelte";
  import { tourFor, TOURS } from "../lib/rundgang/schritte";

  let menu = $state(false);
  let host: HTMLDivElement;

  const here = $derived(TOURS[tourFor(app.area, app.projectId !== null)]);

  function start(id: Parameters<typeof guide.start>[0]) {
    menu = false;
    void guide.start(id);
  }

  /** Wer einfach weiterarbeitet, braucht die Führung nicht. Hinter dem Fragezeichen bleibt sie erreichbar. */
  function outside(event: PointerEvent) {
    if (host.contains(event.target as Node)) return;
    menu = false;
    if (guide.offered) guide.decline();
  }

  function key(event: KeyboardEvent) {
    if (event.key !== "Escape" || !menu) return;
    // Sonst schlösse dieselbe Taste auch, was unter dem Menü offen ist.
    event.stopImmediatePropagation();
    menu = false;
  }
</script>

<svelte:window onkeydowncapture={key} onpointerdown={outside} />

<div class="hilfe" bind:this={host}>
  <button class="frage" class:an={menu} data-tour="hilfe" aria-label="Hilfe" aria-expanded={menu} title="Hilfe und Rundgang" onclick={() => (menu = !menu)}>?</button>
  {#if menu}
    <div class="menue">
      {#if !app.review && !app.importing}
        <button onclick={() => start(here.id)}>„{here.label}“ erklären</button>
      {/if}
      <button onclick={() => start("haupt")}>Rundgang durch die App</button>
      <button class="mit-taste" onclick={() => { menu = false; app.keysShown = true; }}>Tastenkürzel <kbd>?</kbd></button>
    </div>
  {:else if guide.offered}
    <div class="angebot" role="status">
      <p>{TOURS[guide.offered].offer}</p>
      <div>
        <button class="knopf" onclick={() => guide.decline()}>Nein danke</button>
        <button class="knopf haupt" onclick={() => guide.offered && start(guide.offered)}>Zeigen</button>
      </div>
    </div>
  {/if}
</div>

<style>
  .hilfe {
    position: relative;
    /* Über der Durchsicht (15), aber unter jedem Dialog (ab 20): Dort gehört Escape dem Dialog. */
    z-index: 16;
    flex: none;
  }

  .frage {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border: 1px solid var(--linie-hell);
    border-radius: 50%;
    color: var(--grau);
  }

  .frage:hover,
  .frage.an {
    border-color: var(--gold);
    color: var(--gold);
  }

  .menue,
  .angebot {
    position: absolute;
    top: 40px;
    right: 0;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche-hell);
    box-shadow: 0 16px 50px rgb(0 0 0 / 55%);
  }

  .menue {
    display: flex;
    flex-direction: column;
    min-width: 230px;
    padding: 6px;
  }

  .menue button {
    padding: 8px 12px;
    border-radius: 5px;
    text-align: left;
    white-space: nowrap;
  }

  .menue button:hover {
    background: rgb(255 255 255 / 5%);
    color: var(--gold);
  }

  .mit-taste {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 18px;
  }

  .angebot {
    width: 300px;
    padding: 14px 16px;
  }

  .angebot::before {
    content: "";
    position: absolute;
    top: -7px;
    right: 8px;
    width: 11px;
    height: 11px;
    border: 1px solid var(--linie-hell);
    border-right: 0;
    border-bottom: 0;
    background: var(--flaeche-hell);
    rotate: 45deg;
  }

  .angebot div {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 12px;
  }
</style>
