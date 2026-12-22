<script lang="ts">
  /** Mondscheibe mit beleuchtetem Anteil `fraction` (0 bis 1). Zunehmend ist die rechte Seite hell. */
  let { fraction, waxing = true, size = 13 }: { fraction: number; waxing?: boolean; size?: number } = $props();

  const r = 10;
  const k = $derived(Math.min(1, Math.max(0, fraction)));
  const rx = $derived(Math.abs(1 - 2 * k) * r);
  const lit = $derived(`M0,${-r} A${r},${r} 0 0 1 0,${r} A${rx},${r} 0 0 ${k < 0.5 ? 0 : 1} 0,${-r} Z`);
</script>

<svg width={size} height={size} viewBox="-11 -11 22 22" aria-hidden="true">
  <circle r={r} class="scheibe" />
  {#if k > 0.005}<path d={lit} class="licht" transform={waxing ? undefined : "scale(-1,1)"} />{/if}
</svg>

<style>
  svg {
    flex: none;
    vertical-align: -2px;
  }

  .scheibe {
    fill: #262b38;
    stroke: #3a4152;
    stroke-width: 1;
  }

  .licht {
    fill: var(--creme);
  }
</style>
