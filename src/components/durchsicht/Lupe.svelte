<script lang="ts">
  import type { LoupeCrops } from "../../lib/types";

  /** Eine Reihe Sterne, jeder Bildpunkt als Quadrat, damit ihre Form sichtbar bleibt. */
  let { crops, side, columns }: { crops: LoupeCrops; side: number; columns: number } = $props();

  const draw = (index: number, data: LoupeCrops) => (canvas: HTMLCanvasElement) => {
    const context = canvas.getContext("2d");
    if (!context) return;
    const image = context.createImageData(side, side);
    for (let y = 0; y < side; y++) {
      for (let x = 0; x < side; x++) {
        const from = (y * data.width + index * side + x) * 3;
        const to = (y * side + x) * 4;
        image.data[to] = data.pixels[from] ?? 0;
        image.data[to + 1] = data.pixels[from + 1] ?? 0;
        image.data[to + 2] = data.pixels[from + 2] ?? 0;
        image.data[to + 3] = 255;
      }
    }
    context.putImageData(image, 0, 0);
  };
</script>

<div class="reihe">
  {#each { length: columns } as _, index (index)}
    {#if index < crops.count}
      <canvas width={side} height={side} {@attach draw(index, crops)}></canvas>
    {:else}
      <span></span>
    {/if}
  {/each}
</div>

<style>
  .reihe {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }

  canvas,
  span {
    width: 100%;
    aspect-ratio: 1;
    border-radius: 3px;
    background: var(--flaeche);
    image-rendering: pixelated;
  }
</style>
