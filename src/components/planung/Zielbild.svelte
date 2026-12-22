<script lang="ts">
  // Himmelsbild eines Ziels genau im Bildfeld des Teleskops. Ohne Internet (oder solange es lädt) steht hier eine
  // Skizze: das Objekt in richtiger Größe im Rahmen.
  import { targetImageUrl } from "../../lib/api";
  import { scopes } from "../../lib/teleskope.svelte";

  interface Props {
    ra: number;
    dec: number;
    sizeArcmin: [number, number] | null;
    width: number;
    height: number;
    /** Winzig in der Liste: heller, sonst ist nichts zu erkennen */
    small?: boolean;
    /** Kennung des Teleskops, ohne Angabe das aktive */
    scope?: string;
  }

  let { ra, dec, sizeArcmin, width, height, small = false, scope }: Props = $props();

  const used = $derived(scope === undefined ? scopes.active : scopes.byId(scope));
  const field = $derived(used.field);
  const url = $derived(targetImageUrl(ra, dec, used.id));
  let loaded = $state<string | null>(null);
  let failed = $state<string | null>(null);

  const rx = $derived(sizeArcmin ? Math.min(4, sizeArcmin[1] / 120) : 0.12);
  const ry = $derived(sizeArcmin ? Math.min(6, sizeArcmin[0] / 120) : 0.12);
</script>

<span class="bild" style:width={`${width}px`} style:height={`${height}px`}>
  {#if loaded !== url}
    <svg viewBox={`${-field.width / 2} ${-field.height / 2} ${field.width} ${field.height}`} aria-hidden="true">
      <ellipse {rx} {ry} />
    </svg>
  {/if}
  {#if failed !== url}
    <img
      src={url}
      alt=""
      loading="lazy"
      decoding="async"
      class:da={loaded === url}
      class:klein={small}
      onload={() => (loaded = url)}
      onerror={() => (failed = url)}
    />
  {/if}
</span>

<style>
  .bild {
    position: relative;
    display: block;
    flex: none;
    overflow: hidden;
    border-radius: 2px;
    background: #05070c;
  }

  svg,
  img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  ellipse {
    fill: rgb(210 174 109 / 14%);
    stroke: var(--gold-matt);
    stroke-width: 1;
    vector-effect: non-scaling-stroke;
  }

  img {
    object-fit: cover;
    opacity: 0;
    /* Der DSS2-Himmel ist dunkler als ein entwickeltes Foto. */
    filter: brightness(1.4) contrast(1.05);
    transition: opacity 0.25s;
  }

  img.klein {
    filter: brightness(2) contrast(1.1);
  }

  img.da {
    opacity: 1;
  }
</style>
