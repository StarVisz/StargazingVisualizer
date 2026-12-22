<script lang="ts">
  import type { LightsState } from "../lib/types";

  let { state }: { state: LightsState } = $props();

  const TEXT: Partial<Record<LightsState, [string, string]>> = {
    archived: ["Lights im Archiv", "Die Einzelaufnahmen liegen auf dem Archivlaufwerk"],
    both: ["teils im Archiv", "Einzelaufnahmen liegen im Projektordner und im Archiv"],
    offline: ["Laufwerk offline", "Die Einzelaufnahmen liegen im Archiv, das Laufwerk ist nicht angeschlossen"],
    missing: ["Lights fehlen", "Der Ordner mit den Einzelaufnahmen wurde verschoben oder gelöscht. Die Statistik bleibt erhalten"],
  };
  const text = $derived(TEXT[state]);
</script>

{#if text}
  <span class={state} title={text[1]}>{text[0]}</span>
{/if}

<style>
  span {
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 10px;
    border-radius: 12px;
    background: rgb(8 10 17 / 78%);
    color: var(--creme);
    font: 400 11.5px/1 var(--sans);
    white-space: nowrap;
  }

  .offline,
  .missing {
    color: var(--rot);
  }
</style>
