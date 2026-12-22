<script lang="ts" generics="T">
  import type { Snippet } from "svelte";
  import { squarify, type Tile } from "../../lib/treemap";

  interface Props {
    items: readonly T[];
    value: (item: T) => number;
    key: (item: T) => string | number;
    tile: Snippet<[Tile<T>]>;
  }

  let { items, value, key, tile }: Props = $props();

  /** Abstand zwischen den Kacheln */
  const GAP = 3;

  let width = $state(0);
  let height = $state(0);
  const tiles = $derived(squarify(items, value, width, height));
</script>

<div class="flaeche" bind:clientWidth={width} bind:clientHeight={height}>
  {#each tiles as entry (key(entry.item))}
    <div
      class="kachel"
      style:left={`${entry.x + GAP / 2}px`}
      style:top={`${entry.y + GAP / 2}px`}
      style:width={`${Math.max(0, entry.width - GAP)}px`}
      style:height={`${Math.max(0, entry.height - GAP)}px`}
    >
      {@render tile({ ...entry, width: entry.width - GAP, height: entry.height - GAP })}
    </div>
  {/each}
</div>

<style>
  .flaeche {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: hidden;
  }

  .kachel {
    position: absolute;
    overflow: hidden;
    border-radius: 3px;
    transition:
      left 0.35s cubic-bezier(0.2, 0.7, 0.2, 1),
      top 0.35s cubic-bezier(0.2, 0.7, 0.2, 1),
      width 0.35s cubic-bezier(0.2, 0.7, 0.2, 1),
      height 0.35s cubic-bezier(0.2, 0.7, 0.2, 1);
  }
</style>
