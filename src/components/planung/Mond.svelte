<script lang="ts">
  /** Mondphase als kleine Scheibe, `share` ist der beleuchtete Anteil. */
  let { share, waxing, r = 7 }: { share: number; waxing: boolean; r?: number } = $props();

  const lit = $derived.by(() => {
    const k = Math.min(1, Math.max(0, share));
    return `M0,${-r} A${r},${r} 0 0 1 0,${r} A${Math.abs(1 - 2 * k) * r},${r} 0 0 ${k < 0.5 ? 0 : 1} 0,${-r} Z`;
  });
</script>

<svg width={2 * r + 2} height={2 * r + 2} viewBox={`${-r - 1} ${-r - 1} ${2 * r + 2} ${2 * r + 2}`} aria-hidden="true">
  <circle {r} />
  <path d={lit} transform={waxing ? undefined : "scale(-1,1)"} />
</svg>

<style>
  svg {
    display: block;
    flex: none;
  }

  circle {
    fill: #262b38;
    stroke: #55607a;
  }

  path {
    fill: var(--creme);
  }
</style>
