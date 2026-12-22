<script lang="ts">
  import { openWikipedia, type WikiSummary, wikipediaSummary } from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { angularSize, distance, magnitude } from "../lib/format";
  import type { Prepared } from "../lib/labels/prepare";
  import { wikipediaTitles } from "../lib/labels/wikipedia";
  import { SOURCES } from "../lib/quellen";

  let { item, onclose }: { item: Prepared; onclose: () => void } = $props();

  const { license } = SOURCES.wikipedia;

  let wiki = $state.raw<WikiSummary | null>(null);
  let wikiState = $state<"bereit" | "laedt" | "keiner" | "fehler">("bereit");
  let wikiError = $state("");

  $effect(() => {
    void item.id;
    wiki = null;
    wikiState = "bereit";
  });

  const object = $derived("object" in item.source ? item.source.object : null);
  const star = $derived("star" in item.source ? item.source.star : null);

  const facts = $derived.by(() => {
    const rows: [string, string][] = [];
    if (object?.distanceLy) rows.push(["Entfernung", distance(object.distanceLy)]);
    const mag = object?.magnitude ?? star?.magnitude;
    if (mag != null) rows.push(["Helligkeit", magnitude(mag)]);
    if (object?.sizeArcmin) rows.push(["Größe am Himmel", angularSize(object.sizeArcmin)]);
    const constellation = object?.constellation ?? star?.constellation;
    if (constellation) rows.push(["Sternbild", constellation]);
    return rows;
  });

  const codes = $derived(
    object ? [object.name ? object.code : null, ...object.aliases].filter((code): code is string => Boolean(code)) : (star?.designations ?? []),
  );

  const candidates = $derived(wikipediaTitles(item.source));

  async function loadWiki() {
    const asked = item;
    wikiState = "laedt";
    try {
      const found = await wikipediaSummary(candidates);
      // Inzwischen kann ein anderes Objekt angeklickt sein.
      if (item !== asked) return;
      wiki = found;
      wikiState = wiki ? "bereit" : "keiner";
    } catch (error) {
      if (item !== asked) return;
      wikiError = String(error);
      wikiState = "fehler";
    }
  }
</script>

<aside class="fenster" aria-label="Objekt">
  <button class="zu" onclick={onclose} aria-label="Schließen">×</button>
  <p class="art">{object?.kindLabel ?? "Stern"}</p>
  <h2>{item.name}</h2>
  {#if codes.length}<p class="code">{codes.slice(0, 5).join(" · ")}</p>{/if}
  <div class="strich"></div>

  {#if facts.length}
    <dl>
      {#each facts as [label, value] (label)}
        <div>
          <dt class="etikett">{label}</dt>
          <dd class="zahl">{value}</dd>
        </div>
      {/each}
    </dl>
  {/if}

  <div class="wiki">
    {#if wiki}
      <p class="text">{wiki.extract}</p>
      <p class="quelle">
        Auszug aus Wikipedia,
        <button class="link" onclick={() => app.attempt(() => openWikipedia(wiki!.url))}>Artikel „{wiki.title}“</button>
        (Autoren dort unter „Versionsgeschichte“),
        <button class="link" onclick={() => app.attempt(() => openWikipedia(license.url!))}>{license.name}</button>
      </p>
    {:else if wikiState === "laedt"}
      <p class="leise">Wikipedia wird gefragt …</p>
    {:else if wikiState === "keiner"}
      <p class="leise">Kein passender Artikel in der deutschen Wikipedia.</p>
    {:else if !candidates.length}
      <p class="leise">Für dieses Objekt ist kein Wikipedia-Artikel bekannt.</p>
    {:else}
      {#if wikiState === "fehler"}<p class="fehler">{wikiError}</p>{/if}
      <button class="knopf" onclick={loadWiki} title="Lädt den Kurztext einmal aus dem Internet und merkt ihn">
        Wikipedia-Text laden
      </button>
    {/if}
  </div>
</aside>

<style>
  .fenster {
    position: absolute;
    top: var(--fenster-oben, 48px);
    left: var(--fenster-links, 10px);
    width: 340px;
    max-height: calc(100% - var(--fenster-oben, 48px) - var(--fenster-unten, 48px));
    overflow-y: auto;
    padding: 18px 20px 20px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: rgb(8 10 17 / 92%);
    pointer-events: auto;
    user-select: text;
  }

  .zu {
    position: absolute;
    top: 8px;
    right: 12px;
    color: var(--grau);
    font-size: 20px;
  }

  .zu:hover {
    color: var(--gold);
  }

  h2 {
    margin: 4px 0 2px;
    font: 400 28px/1.1 var(--serif);
  }

  .code {
    font-size: 12px;
  }

  .strich {
    height: 2px;
    margin: 14px 0 16px;
    background: linear-gradient(to right, var(--gold) 40px, var(--linie) 40px);
  }

  dl {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px 16px;
    margin: 0 0 16px;
  }

  dd {
    margin: 2px 0 0;
    font-size: 15px;
  }

  .text {
    font-size: 13px;
    line-height: 1.55;
  }

  .quelle {
    margin-top: 8px;
    color: var(--grau);
    font-size: 11.5px;
  }

  .link {
    color: var(--gold);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  .fehler {
    margin-bottom: 8px;
    color: var(--rot);
    font-size: 12.5px;
  }
</style>
