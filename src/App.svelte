<script lang="ts">
  import { onMount, untrack } from "svelte";
  import Ersteinrichtung from "./components/Ersteinrichtung.svelte";
  import Hilfe from "./components/Hilfe.svelte";
  import PlanDialog from "./components/PlanDialog.svelte";
  import Rundgang from "./components/Rundgang.svelte";
  import Tasten from "./components/Tasten.svelte";
  import { getRoots } from "./lib/api";
  import { app, type Area } from "./lib/app.svelte";
  import { PHASE_LABELS, share as jobShareOf } from "./lib/auftraege";
  import { dialogOpen } from "./lib/dialog";
  import { fileCount, integer } from "./lib/format";
  import { planner } from "./lib/planner.svelte";
  import { guide } from "./lib/rundgang/rundgang.svelte";
  import { actionOf, typing } from "./lib/tasten";
  import { credit } from "./lib/teilen/autor.svelte";
  import { scopes } from "./lib/teleskope.svelte";
  import Import from "./views/Import.svelte";
  import Library from "./views/Library.svelte";
  import Planning from "./views/Planning.svelte";
  import Project from "./views/Project.svelte";
  import Review from "./views/Review.svelte";
  import Settings from "./views/Settings.svelte";
  import Sky from "./views/Sky.svelte";
  import Statistics from "./views/Statistics.svelte";
  import Storage from "./views/Storage.svelte";

  const AREAS: [Area, string][] = [
    ["bibliothek", "Bibliothek"],
    ["himmel", "Himmel"],
    ["planung", "Planung"],
    ["statistik", "Statistik"],
    ["speicher", "Speicher"],
    ["einstellungen", "Einstellungen"],
  ];
  const PHASES = {
    listing: "Ordner werden gelesen",
    images: "Bilder werden gelesen",
    lights: "Einzelaufnahmen werden gelesen",
    finishing: "Wird abgeschlossen",
  };

  onMount(() => {
    void scopes.load();
    void credit.load();
    const started = app.start().catch((error: unknown) => app.say(`Die App ist nicht vollständig gestartet: ${String(error)}`));
    void started.then(async () => {
      const roots = await app.attempt(getRoots);
      // Ohne Antwort lieber nichts zeigen, als jemanden mit voller Bibliothek neu einzurichten.
      if (roots) guide.begin(roots.length > 0);
    });
  });

  // Beim ersten Öffnen eines Bereichs bietet das Fragezeichen dessen Führung an.
  $effect(() => {
    void app.area;
    void app.projectId;
    void app.review;
    void app.importing;
    untrack(() => guide.visit());
  });

  const share = $derived(app.progress && app.progress.total ? app.progress.done / app.progress.total : 0);
  const catalogShare = $derived(app.catalogProgress ? app.catalogProgress.done / app.catalogProgress.total : 0);
  const skyShare = $derived(app.skyProgress ? app.skyProgress.done / app.skyProgress.total : 0);
  const jobShare = $derived(jobShareOf(app.archiveProgress));
  const measureShare = $derived(app.qualityProgress?.total ? app.qualityProgress.done / app.qualityProgress.total : 0);
  const skyVisible = $derived(app.area === "himmel" && app.projectId === null);
  const megabytes = (value: number) => `${Math.round(value / 1e6)} MB`;

  function onkeydown(event: KeyboardEvent) {
    const action = actionOf("ueberall", event);
    if (!action || planner.plan || dialogOpen() || (action !== "bereich" && typing(event))) return;
    if (action === "zurueck") return back();
    event.preventDefault();
    if (action === "uebersicht") app.keysShown = true;
    else if (action === "bereich") {
      // Felder speichern beim Verlassen. Verschwinden sie samt Ansicht, käme das zu spät.
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      app.open(AREAS[Number(event.key) - 1]![0]);
    } else if (!app.review) app.search();
  }

  function back() {
    if (app.review) app.review = null;
    else if (app.projectId !== null) app.projectId = null;
    else app.importing = false;
  }
</script>

<svelte:window {onkeydown} onfocus={() => void app.checkForChanges()} />

<header>
  <button class="marke" onclick={() => app.open("bibliothek")}>Stargazing</button>
  <nav aria-label="Bereiche">
    {#each AREAS as [area, label] (area)}
      <button class:aktiv={app.area === area} data-bereich={area} aria-current={app.area === area ? "page" : undefined} onclick={() => app.open(area)}>
        {label}
      </button>
    {/each}
  </nav>
  <div class="stand" role="status">
    {#if app.progress}
      <span>{PHASES[app.progress.phase]}</span>
      {#if app.progress.current}<span class="ordner">{app.progress.current}</span>{/if}
      {#if app.progress.total > 0}
        <span class="zahl">{integer(app.progress.done)} von {integer(app.progress.total)}</span>
      {/if}
    {:else if app.scanning}
      <span>Ordner werden gelesen</span>
    {:else if app.catalogLoading}
      <span>Objektkataloge werden geladen</span>
      {#if app.catalogProgress}
        <span class="zahl">{megabytes(app.catalogProgress.done)} von {megabytes(app.catalogProgress.total)}</span>
      {/if}
    {:else if app.skyProgress}
      <span>Milchstraße und Sterne werden geladen</span>
      <span class="zahl">{megabytes(app.skyProgress.done)} von {megabytes(app.skyProgress.total)}</span>
    {:else if app.archiveProgress}
      <button class="auftrag" onclick={() => app.open("speicher")}>{PHASE_LABELS[app.archiveProgress.state]}</button>
      {#if app.archiveProgress.state !== "cancelling"}
        <span class="zahl">
          {integer(app.archiveProgress.filesDone)} von {fileCount(app.archiveProgress.filesTotal)}
        </span>
      {/if}
      {#if app.archiveProgress.queued > 1}
        <span class="zahl">Auftrag {app.archiveProgress.position} von {app.archiveProgress.queued}</span>
      {/if}
    {:else if app.qualityProgress}
      <span>Einzelaufnahmen werden gemessen</span>
      <span class="zahl">{integer(app.qualityProgress.done)} von {integer(app.qualityProgress.total)}</span>
    {/if}
  </div>
  <Hilfe />
  {#if app.archiveProgress && !app.scanning}
    <div class="fortschritt" style:--anteil={jobShare}></div>
  {:else if app.scanning}
    <div class="fortschritt" class:unbestimmt={share === 0} style:--anteil={share}></div>
  {:else if app.catalogLoading}
    <div class="fortschritt" class:unbestimmt={!catalogShare} style:--anteil={catalogShare}></div>
  {:else if app.skyProgress}
    <div class="fortschritt" style:--anteil={skyShare}></div>
  {:else if app.qualityProgress}
    <div class="fortschritt leise" style:--anteil={measureShare}></div>
  {/if}
</header>

<main>
  {#if app.skyOpened}
    <div class="himmel-ebene" class:verdeckt={!skyVisible}><Sky active={skyVisible} /></div>
  {/if}
  {#if app.review}
    {#key app.review}<Review {...app.review} />{/key}
  {:else if app.projectId !== null}
    {#key app.projectId}<Project id={app.projectId} />{/key}
  {:else if app.area === "bibliothek"}
    {#if app.importing}<Import />{:else}<Library />{/if}
  {:else if app.area === "planung"}
    <Planning />
  {:else if app.area === "statistik"}
    <Statistics />
  {:else if app.area === "speicher"}
    <Storage />
  {:else if app.area === "einstellungen"}
    <Settings />
  {/if}
</main>

{#if planner.plan}<PlanDialog plan={planner.plan} />{/if}
{#if guide.settingUp}<Ersteinrichtung />{/if}
{#if app.keysShown}<Tasten onclose={() => (app.keysShown = false)} />{/if}
<Rundgang />

<div class="hinweise" class:durchsicht={app.review !== null}>
  {#each app.notices as notice (notice.id)}
    <div class="hinweis" class:info={notice.kind === "info"} role="alert">
      <span>{notice.text}</span>
      {#if notice.action}
        <button
          class="knopf haupt"
          onclick={() => {
            app.dismiss(notice.id);
            notice.action?.run();
          }}>{notice.action.label}</button
        >
      {/if}
      <button class="zu" aria-label="Hinweis schließen" onclick={() => app.dismiss(notice.id)}>×</button>
    </div>
  {/each}
</div>

<style>
  header {
    position: relative;
    display: flex;
    align-items: center;
    gap: 40px;
    height: var(--kopf);
    padding: 0 28px;
    border-bottom: 1px solid var(--linie);
  }

  .marke {
    font: 400 23px/1 var(--serif);
    letter-spacing: 0.01em;
  }

  nav {
    display: flex;
    gap: 26px;
    height: 100%;
  }

  nav button {
    position: relative;
    color: var(--grau);
    transition: color 0.15s;
  }

  nav button:hover,
  nav button.aktiv {
    color: var(--creme);
  }

  nav button.aktiv::after {
    content: "";
    position: absolute;
    inset: auto 0 -1px;
    height: 2px;
    background: var(--gold);
  }

  .stand {
    display: flex;
    gap: 14px;
    margin-left: auto;
    color: var(--grau);
    font-size: 12.5px;
    white-space: nowrap;
  }

  .ordner {
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--creme);
  }

  .auftrag {
    color: var(--gold);
  }

  .fortschritt {
    position: absolute;
    left: 0;
    bottom: -1px;
    width: 100%;
    height: 2px;
    background: var(--gold);
    transform: scaleX(var(--anteil));
    transform-origin: left;
    transition: transform 0.2s;
  }

  .fortschritt.leise {
    background: var(--gold-matt);
  }

  .fortschritt.unbestimmt {
    transform: none;
    animation: suchen 1.6s ease-in-out infinite;
  }

  @keyframes suchen {
    from {
      clip-path: inset(0 100% 0 0);
    }
    50% {
      clip-path: inset(0 30% 0 30%);
    }
    to {
      clip-path: inset(0 0 0 100%);
    }
  }

  main {
    position: relative;
    height: calc(100% - var(--kopf));
    overflow: hidden;
  }

  .himmel-ebene {
    position: absolute;
    inset: 0;
  }

  /* Versteckt statt entfernt: Der Himmel behält Ausschnitt und geladene Fotos, die Rückkehr geht sofort. */
  .himmel-ebene.verdeckt {
    visibility: hidden;
    pointer-events: none;
  }

  .hinweise {
    position: fixed;
    right: 28px;
    bottom: 28px;
    z-index: 40;
    display: flex;
    flex-direction: column;
    align-items: end;
    gap: 10px;
  }

  /* Rechts unten sitzen in der Durchsicht die Knöpfe. */
  .hinweise.durchsicht {
    right: auto;
    bottom: 124px;
    left: 24px;
    align-items: start;
  }

  .hinweis {
    display: flex;
    align-items: start;
    gap: 16px;
    max-width: 520px;
    padding: 14px 18px;
    border: 1px solid var(--linie-hell);
    border-left: 3px solid var(--rot);
    border-radius: 6px;
    background: var(--flaeche-hell);
    box-shadow: 0 12px 40px rgb(0 0 0 / 50%);
    user-select: text;
  }

  /* Ein langer Pfad schöbe sonst die Knöpfe aus dem Fenster. */
  .hinweis span {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .hinweis button {
    flex: none;
  }

  .hinweis.info {
    border-left-color: var(--gold);
  }

  .hinweis .zu {
    color: var(--grau);
    font-size: 18px;
    line-height: 1;
  }
</style>
