<script lang="ts">
  import { previewUrl } from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import { hasFinishedImage } from "../lib/filters.svelte";
  import { duration } from "../lib/format";
  import type { Project } from "../lib/types";
  import LightsBadge from "./LightsBadge.svelte";

  interface Props {
    project: Project;
    /** Weitere Ordner auf dieser Karte */
    others?: Project[];
    /** Der Name kommt auf mehreren Karten vor */
    ambiguous?: boolean;
    /** Offene Projekte kennzeichnen */
    showOpen?: boolean;
  }

  let { project, others = [], ambiguous = false, showOpen = false }: Props = $props();

  const text = $derived(title(project));
  const seconds = $derived([project, ...others].reduce((sum, one) => sum + one.exposure.seconds, 0));
  const facts = $derived(
    [
      seconds > 0 ? duration(seconds) : null,
      others.length ? `${others.length + 1} Ordner` : project.nights > 1 ? `${project.nights} Nächte` : null,
    ].filter((fact) => fact !== null),
  );
  // Lange deutsche Namen wie „Elefantenrüsselnebel“ sollen ohne Trennung auf die Karte passen.
  const size = $derived(Math.min(27, 400 / Math.max(...text.name.split(/[\s-]/).map((word) => word.length))));
  const preview = $derived(project.mainImage ? previewUrl(project.mainImage, 720) : null);
  /** Adresse, die sich nicht laden ließ. Eine neue Fassung des Bildes hat eine andere und bekommt ihren eigenen Versuch. */
  let failed = $state<string | null>(null);
</script>

<button class="karte" class:stapel={others.length > 0} onclick={() => app.openProject(project.id)} title={project.name}>
  {#if preview && preview !== failed}
    <img src={preview} alt="" loading="lazy" decoding="async" onerror={() => (failed = preview)} />
  {:else}
    <div class="leer">{preview ? "Bild nicht lesbar" : "Noch kein Bild"}</div>
  {/if}
  <div class="marken">
    {#if project.mainImage && !hasFinishedImage(project)}<span>nur Stack</span>{/if}
    {#if showOpen && [project, ...others].some((one) => one.status === "open")}<span>offen</span>{/if}
    <LightsBadge state={project.lights} />
  </div>
  <div class="text">
    <p class="art">{text.kind}</p>
    <h3 style:font-size={`${size}px`}>{text.name}</h3>
    {#if ambiguous}
      <p class="code ordner">{project.name}</p>
    {:else if text.code}
      <p class="code">{text.code}</p>
    {/if}
    <p class="fakten zahl">{facts.join(" · ") || " "}</p>
  </div>
</button>

<style>
  .karte {
    position: relative;
    display: block;
    width: 100%;
    aspect-ratio: 4 / 5;
    overflow: hidden;
    border-radius: 4px;
    background: var(--flaeche);
    text-align: left;
    outline-offset: 4px;
  }

  .stapel {
    box-shadow:
      6px -6px 0 -1px var(--nacht),
      6px -6px 0 0 var(--linie-hell);
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    transition: transform 0.5s cubic-bezier(0.2, 0.7, 0.2, 1);
  }

  .karte:hover img {
    transform: scale(1.035);
  }

  .karte::after {
    content: "";
    position: absolute;
    inset: 0 0 -1px;
    border: 1px solid transparent;
    border-radius: inherit;
    background: linear-gradient(to top, rgb(8 10 17 / 94%) 4%, rgb(8 10 17 / 72%) 24%, transparent 52%);
    transition: border-color 0.2s;
  }

  .karte:hover::after {
    border-color: var(--gold-matt);
  }

  .leer {
    display: grid;
    place-items: center;
    height: 70%;
    color: var(--grau-dunkel);
  }

  .marken {
    position: absolute;
    top: 12px;
    right: 12px;
    z-index: 1;
    display: flex;
    gap: 6px;
  }

  .marken > span {
    padding: 3px 10px;
    border-radius: 12px;
    background: rgb(8 10 17 / 78%);
    color: var(--gold);
    font-size: 11.5px;
  }

  .text {
    position: absolute;
    inset: auto 20px 16px;
    z-index: 1;
  }

  h3 {
    margin: 3px 0 2px;
    font-family: var(--serif);
    font-weight: 400;
    line-height: 1.16;
    text-wrap: balance;
  }

  .code {
    font-size: 12.5px;
    color: var(--creme);
  }

  .ordner {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .fakten {
    margin-top: 6px;
    color: var(--grau);
    font-size: 12.5px;
  }
</style>
