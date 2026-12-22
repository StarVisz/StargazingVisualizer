<script lang="ts">
  // Übersicht der Tastenkürzel. Der Inhalt kommt aus derselben Liste, nach der die App die Tasten auswertet.
  import { onMount } from "svelte";
  import { dialogKey } from "../lib/dialog";
  import { actionOf, caps, SHORTCUTS } from "../lib/tasten";

  let { onclose }: { onclose: () => void } = $props();

  const groups = Object.values(SHORTCUTS).map(({ label, keys }) => ({ label, keys: Object.values(keys) }));
  let close: HTMLButtonElement;

  onMount(() => {
    const before = document.activeElement;
    close.focus({ preventScroll: true });
    return () => before instanceof HTMLElement && before.focus({ preventScroll: true });
  });

  function onkeydown(event: KeyboardEvent) {
    dialogKey(event, onclose);
    // „Schließen“ ist der einzige Knopf, sonst wanderte der Fokus in die Seite dahinter.
    if (event.key === "Tab") event.preventDefault();
    if (actionOf("ueberall", event) !== "uebersicht") return;
    event.preventDefault();
    event.stopImmediatePropagation();
    onclose();
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="tasten-titel">
    <header>
      <h2 id="tasten-titel">Tastenkürzel</h2>
      <button class="knopf" bind:this={close} onclick={onclose}>Schließen</button>
    </header>
    <div class="gruppen">
      {#each groups as { label, keys } (label)}
        <section>
          <h3 class="etikett">{label}</h3>
          <dl>
            {#each keys as entry (entry.text)}
              <div>
                <dt>{#each caps(entry) as cap (cap)}<kbd>{cap}</kbd>{/each}</dt>
                <dd>{entry.text}</dd>
              </div>
            {/each}
          </dl>
        </section>
      {/each}
    </div>
  </div>
</div>

<style>
  .hintergrund {
    position: fixed;
    inset: 0;
    z-index: 35;
    display: grid;
    place-items: center;
    background: rgb(8 10 17 / 72%);
  }

  .dialog {
    display: flex;
    flex-direction: column;
    width: min(980px, calc(100vw - 48px));
    max-height: calc(100vh - 60px);
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 24px 32px 12px;
  }

  h2 {
    font: 400 24px/1.2 var(--serif);
  }

  .gruppen {
    columns: 2;
    column-gap: 48px;
    padding: 12px 32px 28px;
    overflow-y: auto;
  }

  section {
    break-inside: avoid;
    margin-bottom: 26px;
  }

  h3 {
    margin-bottom: 8px;
  }

  dl div {
    display: grid;
    grid-template-columns: 116px 1fr;
    gap: 14px;
    align-items: baseline;
    padding: 6px 0;
    border-top: 1px solid var(--linie);
  }

  dt {
    display: flex;
    gap: 5px;
    white-space: nowrap;
  }
</style>
