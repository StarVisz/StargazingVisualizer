<script lang="ts">
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import {
    cancelCatalogDownload,
    cancelScan,
    getRoots,
    qualityCancel,
    qualityCounts,
    qualityStart,
    removalImpact,
    setRoots,
  } from "../lib/api";
  import Himmelsspeicher from "../components/einstellungen/Himmelsspeicher.svelte";
  import Standorte from "../components/einstellungen/Standorte.svelte";
  import Teleskope from "../components/einstellungen/Teleskope.svelte";
  import Version from "../components/einstellungen/Version.svelte";
  import Wetter from "../components/einstellungen/Wetter.svelte";
  import Zielzeiten from "../components/einstellungen/Zielzeiten.svelte";
  import Lizenzen from "../components/Lizenzen.svelte";
  import { app, type SettingsSection } from "../lib/app.svelte";
  import { removalText } from "../lib/einstellungen";
  import { fileCount, integer } from "../lib/format";
  import { SETTINGS_SOURCES } from "../lib/quellen";
  import { credit } from "../lib/teilen/autor.svelte";
  import type { QualityCounts, RootRole, RootStatus } from "../lib/types";

  const SECTIONS: [SettingsSection, string][] = [
    ["teleskop", "Teleskop"],
    ["ordner", "Ordner"],
    ["standorte", "Standorte"],
    ["wetter", "Wetter"],
    ["zielzeiten", "Zielzeiten"],
    ["copyright", "Copyright"],
    ["himmel", "Himmelsspeicher"],
    ["einlesen", "Einlesen und Messen"],
    ["quellen", "Quellen und Lizenzen"],
    ["version", "Version"],
  ];
  let current = $state<SettingsSection>("teleskop");
  let page: HTMLDivElement;
  let licenses = $state(false);

  function jump(section: SettingsSection, smooth = true) {
    document.getElementById(`einstellung-${section}`)?.scrollIntoView({ behavior: smooth ? "smooth" : "instant" });
  }

  // Von anderswo geöffnet, zum Beispiel über „Einrichten“ in der Planung.
  $effect(() => {
    if (!app.settingsSection) return;
    jump(app.settingsSection, false);
    app.settingsSection = null;
  });

  function track() {
    const top = page.getBoundingClientRect().top + 120;
    const passed = SECTIONS.filter(([key]) => (document.getElementById(`einstellung-${key}`)?.getBoundingClientRect().top ?? Infinity) <= top);
    const end = page.scrollTop + page.clientHeight >= page.scrollHeight - 4;
    current = (end ? SECTIONS.at(-1) : passed.at(-1))?.[0] ?? "teleskop";
  }

  let roots = $state<RootStatus[]>([]);

  $effect(() => {
    void app.revision;
    void app.attempt(getRoots).then((result) => (roots = result ?? roots));
  });

  let counts = $state.raw<QualityCounts | null>(null);

  $effect(() => {
    void app.revision;
    void app.qualityRevision;
    void app.attempt(qualityCounts).then((result) => (counts = result ?? counts));
  });

  const GROUPS: [RootRole, string, string][] = [
    ["library", "Projektordner", "Jeder Unterordner wird zu einem Projekt."],
    ["archive", "Archiv", "Hier liegen ausgelagerte Einzelaufnahmen. Die App ordnet sie den Projekten zu."],
  ];

  async function save(next: { path: string; role: RootRole }[]) {
    const saved = await app.attempt(async () => {
      await setRoots(next.map(({ path, role }) => ({ path, role })));
      return true;
    });
    if (!saved) return;
    await app.refresh();
    await app.scan();
  }

  async function add(role: RootRole) {
    const title = role === "library" ? "Ordner mit Projekten wählen" : "Archivordner wählen";
    const path = await open({ directory: true, title });
    if (path) await save([...roots, { path, role }]);
  }

  /** Läuft eine Rückfrage, führt ein zweiter Klick nicht zu einer weiteren. */
  let removing = $state(false);
  const locked = $derived(app.scanning || app.archiveRunning || removing);

  async function remove(root: RootStatus) {
    removing = true;
    await app.attempt(() => askAndRemove(root));
    removing = false;
  }

  async function askAndRemove(root: RootStatus) {
    const rest = roots.filter((other) => other.id !== root.id);
    const impact = await removalImpact(rest.map(({ path, role }) => ({ path, role })));
    const sure = await ask(removalText(impact), {
      title: `${root.path} entfernen?`,
      kind: "warning",
      okLabel: "Aus der App entfernen",
      cancelLabel: "Zurück",
    });
    if (sure) await save(rest);
  }
</script>

<div class="rahmen">
  <nav aria-label="Abschnitte" data-tour="abschnitte">
    {#each SECTIONS as [key, label] (key)}
      <button class:aktiv={current === key} onclick={() => jump(key)}>{label}</button>
    {/each}
  </nav>
<div class="seite" bind:this={page} onscroll={track}>
  <section id="einstellung-teleskop" data-tour="teleskop">
    <h2>Teleskop</h2>
    <p class="leise">Womit fotografierst du? Danach richten sich das Bildfeld in der Planung und der Rahmen im Himmel. Mehrere sind möglich.</p>
    <Teleskope />
  </section>

  <div id="einstellung-ordner" data-tour="ordner">
  {#each GROUPS as [role, label, explanation] (role)}
    <section>
      <h2>{label}</h2>
      <p class="leise">{explanation}</p>
      <ul>
        {#each roots.filter((root) => root.role === role) as root (root.id)}
          <li>
            <span class="pfad">{root.path}</span>
            {#if !root.online}<span class="weg">nicht erreichbar</span>{/if}
            <button
              class="entfernen"
              disabled={locked}
              title="Nur aus der App entfernen. Auf der Platte ändert sich nichts."
              onclick={() => remove(root)}
            >
              Entfernen
            </button>
          </li>
        {/each}
      </ul>
      <button class="knopf" disabled={locked} onclick={() => add(role)}>Ordner hinzufügen</button>
    </section>
  {/each}
  </div>

  <section id="einstellung-standorte" class="breit" data-tour="standorte">
    <h2>Standorte</h2>
    <p class="leise">Von wo du fotografierst. Orte aus deinen Aufnahmen kommen von selbst dazu, andere legst du mit Ortsnamen, Koordinaten oder auf der Karte an. Sie bleiben auf deinem PC.</p>
    <Standorte />
  </section>

  <section id="einstellung-wetter" data-tour="wetter">
    <h2>Wetter</h2>
    <Wetter />
  </section>

  <section id="einstellung-zielzeiten">
    <h2>Zielzeiten</h2>
    <p class="leise">
      So viel Belichtung schlägt „Weiter belichten“ in der Planung je Filter vor. Die Werte gelten für alle Projekte ohne eigene Zielzeit, selbst
      eingetragene Zielzeiten bleiben, wie sie sind.
    </p>
    <Zielzeiten />
  </section>

  <section id="einstellung-copyright">
    <h2>Copyright</h2>
    <p class="leise">Dieser Name steht mit dem Jahr auf Infotafeln, Postern und Vergleichstafeln. Bleibt das Feld leer, fehlt die Zeile.</p>
    <input
      class="feld name"
      bind:value={credit.name}
      onchange={() => void credit.save()}
      onkeydown={(event) => event.key === "Enter" && event.currentTarget.blur()}
      maxlength="80"
      placeholder="Dein Name"
      aria-label="Name fürs Copyright"
    />
  </section>

  <section id="einstellung-himmel">
    <h2>Himmelsspeicher</h2>
    <Himmelsspeicher />
  </section>

  <section id="einstellung-einlesen">
    <h2>Einlesen</h2>
    <p class="leise">
      Beim Start prüft die App, was sich geändert hat. Sie liest deine Dateien nur und verändert sie nie.
      {#if app.report}
        Zuletzt: {integer(app.report.projects)} Projekte, {integer(app.report.images)} Bilder,
        {integer(app.report.lights)} Einzelaufnahmen in {(app.report.durationMs / 1000).toFixed(1).replace(".", ",")} s.
      {/if}
    </p>
    <div class="reihe">
      {#if app.scanning}
        <button class="knopf" onclick={() => app.attempt(cancelScan)}>Abbrechen</button>
      {:else}
        <button class="knopf" onclick={() => app.scan()}>Nach Änderungen suchen</button>
        <button class="knopf" onclick={() => app.scan(true)}>Alles neu lesen</button>
      {/if}
    </div>
    {#if app.report?.issues.length}
      <details>
        <summary>{fileCount(app.report.issues.length)} {app.report.issues.length === 1 ? "ließ" : "ließen"} sich nicht lesen</summary>
        <ul class="fehler">
          {#each app.report.issues as issue (issue.path)}
            <li><b>{issue.path}</b><br />{issue.message}</li>
          {/each}
        </ul>
      </details>
    {/if}
  </section>

  <section>
    <h2>Qualität der Einzelaufnahmen</h2>
    <p class="leise">
      Die App misst Schärfe, Sterne, Himmelshelligkeit und Spuren und findet so auffällige Aufnahmen. Neue misst sie nach
      dem Einlesen von selbst.
      {#if counts && counts.total > 0}
        {integer(counts.measured)} von {integer(counts.total)} sind gemessen.
      {/if}
    </p>
    {#if app.qualityProgress}
      <div class="reihe">
        <span class="zahl stand">
          {integer(app.qualityProgress.done)} von {integer(app.qualityProgress.total)} in diesem Durchgang
        </span>
        <button class="knopf" onclick={() => app.attempt(qualityCancel)}>Abbrechen</button>
      </div>
    {:else if counts && counts.pending > 0}
      <div class="reihe">
        <button class="knopf" disabled={app.archiveRunning} onclick={() => app.attempt(() => qualityStart(null))}>
          Alle übrigen messen ({integer(counts.pending)})
        </button>
      </div>
      <p class="leise danach">
        Bei vielen Aufnahmen dauert das eine Weile, vor allem von der Archivplatte. Du kannst dabei weiterarbeiten und
        jederzeit abbrechen, Gemessenes bleibt.
      </p>
    {/if}
  </section>

  <section id="einstellung-quellen">
    <h2>Quellen und Lizenzen</h2>
    {#if !app.catalogReady}
      <p class="weg">Der Objektkatalog fehlt. Namen, Entfernungen und Beschriftungen fehlen deshalb.</p>
      <div class="reihe">
        {#if app.catalogLoading}
          <span class="zahl">
            {app.catalogProgress
              ? `Geladen: ${Math.round(app.catalogProgress.done / 1e6)} von ${Math.round(app.catalogProgress.total / 1e6)} MB`
              : "Verbindung wird aufgebaut …"}
          </span>
          <button class="knopf" onclick={() => app.attempt(cancelCatalogDownload)}>Abbrechen</button>
        {:else}
          <button class="knopf" onclick={() => app.loadCatalogs()}>Kataloge laden (380 MB)</button>
        {/if}
      </div>
    {/if}
    <dl>
      {#each SETTINGS_SOURCES as { label, lines } (label)}
        <dt>{label}</dt>
        <dd>
          {#each lines as line (line)}<p>{line}</p>{/each}
        </dd>
      {/each}
    </dl>
    <button class="knopf lizenzen" onclick={() => (licenses = true)}>Lizenzen der Programmbibliotheken …</button>
  </section>

  <section id="einstellung-version">
    <h2>Version</h2>
    <Version />
  </section>
</div>
</div>

{#if licenses}<Lizenzen onclose={() => (licenses = false)} />{/if}

<style>
  .rahmen {
    display: flex;
    height: 100%;
  }

  nav {
    display: flex;
    flex: none;
    flex-direction: column;
    gap: 4px;
    width: 212px;
    padding: 36px 0 0 28px;
  }

  nav button {
    padding: 6px 14px;
    border-left: 2px solid var(--linie);
    color: var(--grau);
    text-align: left;
  }

  nav button:hover,
  nav button.aktiv {
    color: var(--creme);
  }

  nav button.aktiv {
    border-color: var(--gold);
  }

  .seite {
    flex: 1;
    min-width: 0;
    height: 100%;
    overflow-y: auto;
    padding: 36px 40px 60px;
  }

  section {
    max-width: 760px;
    margin: 0 0 52px;
    scroll-margin-top: 30px;
  }

  section.breit {
    max-width: 1160px;
  }

  h2 {
    margin-bottom: 6px;
    font: 400 24px/1.2 var(--serif);
  }

  .leise {
    margin-bottom: 14px;
    color: var(--grau);
  }

  ul {
    margin-bottom: 14px;
  }

  li {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 10px 0;
    border-top: 1px solid var(--linie);
  }

  .pfad {
    margin-right: auto;
    user-select: text;
  }

  .weg {
    color: var(--rot);
  }

  .entfernen {
    color: var(--grau);
  }

  .entfernen:hover:not(:disabled) {
    color: var(--rot);
  }

  .reihe {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .name {
    width: 320px;
  }

  .lizenzen {
    margin-top: 20px;
  }

  .stand {
    margin-right: 8px;
  }

  .danach {
    margin-top: 10px;
    font-size: 13px;
  }

  details {
    margin-top: 18px;
  }

  summary {
    cursor: pointer;
  }

  .fehler li {
    display: block;
    font-size: 12.5px;
    user-select: text;
  }

  dl {
    display: grid;
    grid-template-columns: 150px 1fr;
    gap: 8px 20px;
  }

  dt {
    color: var(--grau);
  }
</style>
