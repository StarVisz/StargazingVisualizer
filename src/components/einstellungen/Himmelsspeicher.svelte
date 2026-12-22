<script lang="ts" module>
  import type { SkyStore } from "../../lib/types";

  // Verkleinern kann dauern. Wer solange den Bereich wechselt, findet die Knöpfe danach weiter gesperrt.
  let store = $state.raw<SkyStore | null>(null);
  let running = $state(0);
</script>

<script lang="ts">
  // Besuchte Gegenden des Fotohimmels liegen auf der Platte, damit sie beim nächsten Mal sofort und ohne Internet da sind.
  import { ask } from "@tauri-apps/plugin-dialog";
  import { untrack } from "svelte";
  import { skyStore, skyStoreClear, skyStoreLimit } from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import { bytes } from "../../lib/format";

  const busy = $derived(running > 0);
  const share = $derived(store ? Math.min(1, store.usedBytes / store.limitBytes) : 0);
  const gigabytes = (value: number) => `${Math.round(value / 1024 ** 3)} GB`;

  async function run(action: () => Promise<SkyStore>) {
    running += 1;
    // Scheitert nur das Freigeben des Platzes, gilt die neue Grenze trotzdem. Also nachsehen statt Altes zeigen.
    store = (await app.attempt(action)) ?? (await skyStore().catch(() => store));
    running -= 1;
  }

  $effect(() => untrack(() => void run(skyStore)));

  async function choose(limit: number) {
    if (!store || limit === store.limitBytes) return;
    if (store.usedBytes > limit) {
      const sure = await ask(
        `Belegt sind ${bytes(store.usedBytes)}. Was du am längsten nicht besucht hast, entfernt die App. Beim nächsten Besuch lädt sie es neu.`,
        { title: `Auf ${gigabytes(limit)} verkleinern?`, okLabel: "Verkleinern", cancelLabel: "Zurück" },
      );
      if (!sure) return;
    }
    await run(() => skyStoreLimit(limit));
  }

  async function clear() {
    const sure = await ask("Milchstraße, Sterne und deine Fotos bleiben. Besuchte Gegenden lädt die App beim nächsten Mal neu, dafür braucht sie Internet.", {
      title: "Himmelsspeicher leeren?",
      okLabel: "Leeren",
      cancelLabel: "Zurück",
    });
    if (sure) await run(skyStoreClear);
  }
</script>

<p class="grau">
  Gegenden, die du im Himmel besucht hast, hebt die App auf. Dann sind sie sofort da, auch ohne Internet. Ist der Platz voll, macht das am längsten
  nicht Besuchte Platz.
</p>
{#if store}
  <div class="balken" role="img" aria-label={`${bytes(store.usedBytes)} von ${gigabytes(store.limitBytes)} belegt`}>
    <i style:width={`${share * 100}%`}></i>
  </div>
  <p class="zahl">{bytes(store.usedBytes)} von {gigabytes(store.limitBytes)} belegt</p>
  <div class="reihe">
    <span class="grau">Höchstens</span>
    <div class="wahl" role="group" aria-label="Obergrenze">
      {#each store.choices as limit (limit)}
        <button class:aktiv={limit === store.limitBytes} aria-pressed={limit === store.limitBytes} disabled={busy} onclick={() => void choose(limit)}>
          {gigabytes(limit)}
        </button>
      {/each}
    </div>
    <button class="knopf" disabled={busy || store.tiles === 0} onclick={() => void clear()}>Leeren</button>
  </div>
{/if}

<style>
  .grau {
    color: var(--grau);
  }

  .balken {
    height: 6px;
    max-width: 480px;
    margin: 16px 0 8px;
    border-radius: 3px;
    background: var(--linie);
    overflow: hidden;
  }

  .balken i {
    display: block;
    height: 100%;
    background: var(--gold);
  }

  .reihe {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 14px;
  }

  .wahl {
    display: flex;
    margin-right: 12px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    overflow: hidden;
  }

  .wahl button {
    padding: 6px 14px;
    color: var(--grau);
  }

  .wahl button + button {
    border-left: 1px solid var(--linie-hell);
  }

  .wahl button:hover:not(:disabled) {
    color: var(--creme);
  }

  .wahl .aktiv {
    background: var(--flaeche-hell);
    color: var(--gold);
  }
</style>
