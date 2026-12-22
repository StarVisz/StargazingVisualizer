<script lang="ts">
  import { appVersion, checkUpdate, openUpdatePage } from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import type { UpdateInfo } from "../../lib/types";

  let current = $state("");
  let info = $state.raw<UpdateInfo | null>(null);
  let asking = $state(false);

  $effect(() => void app.attempt(appVersion).then((version) => (current = version ?? "")));

  async function check() {
    asking = true;
    info = (await app.attempt(checkUpdate)) ?? null;
    asking = false;
  }

  const answer = $derived.by(() => {
    if (!info) return "";
    if (info.newer) return `Version ${info.latest} ist da.`;
    return info.latest === null ? "Auf GitHub ist noch keine Version veröffentlicht." : "Du hast die neueste Version.";
  });
</script>

<p>StargazingVisualizer <span class="zahl">{current}</span></p>
<p class="grau">
  Von selbst sucht die App nie nach einer neuen Version. Der Knopf fragt einmal bei GitHub nach. Wie jede Internetseite
  sieht GitHub dabei deine IP-Adresse, sonst schickt die App nichts mit.
</p>
<div class="reihe">
  <button class="knopf" disabled={asking} onclick={check}>{asking ? "Fragt nach …" : "Nach neuer Version suchen"}</button>
  <span role="status" class:neu={info?.newer}>{answer}</span>
  {#if info?.newer && info.latest}
    {@const latest = info.latest}
    <button class="knopf haupt" onclick={() => void app.attempt(() => openUpdatePage(latest))}>Seite zum Herunterladen öffnen</button>
  {/if}
</div>

<style>
  .grau {
    margin: 4px 0 14px;
    color: var(--grau);
  }

  .reihe {
    display: flex;
    align-items: center;
    gap: 14px;
  }

  .neu {
    color: var(--gold);
  }
</style>
