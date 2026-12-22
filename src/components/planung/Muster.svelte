<script lang="ts">
  // Farben der Höhenkurven, einmal je Ansicht. Jede Kurve verweist darauf, statt eigene Verläufe mitzubringen.
  // Gold steht für Dualband, Blau für Breitband, schraffiert für Richtungen ohne eigene Aufnahmen.
  const FILTERS = [
    ["LP", "#d2ae6d"],
    ["IRCUT", "#8fa6c4"],
  ] as const;
</script>

<svg width="0" height="0" aria-hidden="true">
  <defs>
    {#each FILTERS as [filter, color] (filter)}
      <linearGradient id={`plan-${filter}`} x1="0" x2="0" y1="0" y2="1">
        <stop offset="0" stop-color={color} stop-opacity="0.85" />
        <stop offset="1" stop-color={color} stop-opacity="0.16" />
      </linearGradient>
      <pattern id={`plan-neu-${filter}`} width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
        <line x1="0" y1="0" x2="0" y2="6" stroke={color} stroke-opacity="0.55" stroke-width="2" />
      </pattern>
    {/each}
  </defs>
</svg>

<style>
  svg {
    position: absolute;
  }
</style>
