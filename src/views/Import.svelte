<script lang="ts">
  import { untrack } from "svelte";
  import Zielwahl from "../components/import/Zielwahl.svelte";
  import * as api from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { PHASE_LABELS, share } from "../lib/auftraege";
  import { bytes, duration, fileCount, filterShort, frameCount, integer, nightLabel } from "../lib/format";
  import {
    clash,
    importTotals,
    isSelected,
    knownTitle,
    nextChoice,
    sameTarget,
    targetRequest,
    type Choice,
  } from "../lib/importieren";
  import { cancelRunning, planner } from "../lib/planner.svelte";
  import type { ImportChoice, ImportGroup, ImportTarget, ImportView, SeestarDevice } from "../lib/types";

  /** Gemessen am Seestar S30 Pro über USB, die Archivplatte aus dem ersten echten Lauf. */
  const SEESTAR_RATE = 38e6;
  const ARCHIVE_RATE = 75e6;
  const LIBRARY_RATE = 900e6;

  let devices = $state.raw<SeestarDevice[] | null>(null);
  let view = $state.raw<ImportView | null>(null);
  let reading = $state(false);
  let failure = $state<string | null>(null);
  let choices = $state<Record<string, Choice>>({});
  let showKnown = $state(false);
  /** „Holen“ ist gedrückt, der Plan steht noch nicht. */
  let fetching = $state(false);
  /** Laufende Prüfungen selbst gewählter Ziele. */
  const checks = new Set<Promise<boolean>>();
  /** Während des Lesens hat sich die Bibliothek oder das Gerät geändert: danach noch einmal lesen. */
  let outdated = false;
  let closed = false;

  const device = $derived(devices?.length === 1 ? devices[0]! : null);
  /** Windows vergibt sie bei jedem Anschließen neu. Als eigener Wert, damit die Suche alle paar Sekunden nichts auslöst. */
  const volume = $derived(device?.volume ?? null);
  const running = $derived(app.archiveProgress);

  async function read() {
    reading = true;
    outdated = false;
    failure = null;
    try {
      const result = await api.seestarRead();
      const verified = await verifyTargets(result.groups);
      const lost: string[] = [];
      choices = Object.fromEntries(
        result.groups.map((group) => {
          const before = choices[group.key];
          const check = verified.get(group.key);
          // Hat der Nutzer währenddessen noch einmal gewechselt, gilt seine letzte Wahl.
          const target = before && check && sameTarget(check.wanted, before.target) ? check.found : before?.target;
          const next = nextChoice(group, before, target);
          const renamed = before?.chosen && !next.chosen && before.target.folder.toLowerCase() !== next.target.folder.toLowerCase();
          if (renamed && isSelected(group, next)) lost.push(`${group.name} (${before.target.folder})`);
          return [group.key, next];
        }),
      );
      view = result;
      if (lost.length) app.say(`Dieses Ziel geht nicht mehr, es gilt wieder der Vorschlag: ${lost.join(", ")}.`, "info");
    } catch (error) {
      failure = String(error);
      view = null;
    }
    reading = false;
    if (closed) return;
    if (volume === null) forget();
    else if (outdated && !app.archiveRunning) void read();
  }

  /** Den neuen Ordner kann es inzwischen geben, das Projekt nicht mehr, und im Archiv kann anderes liegen. */
  async function verifyTargets(groups: ImportGroup[]) {
    const found = new Map<string, { wanted: ImportTarget; found: ImportTarget | null }>();
    await Promise.all(
      groups.map(async (group) => {
        const before = choices[group.key];
        if (!before?.chosen) return;
        const wanted = $state.snapshot(before.target);
        const current = sameTarget(wanted, group.target)
          ? group.target
          : await api.importTarget(targetRequest(wanted)).catch(() => null);
        found.set(group.key, { wanted, found: current });
      }),
    );
    return found;
  }

  function forget() {
    view = null;
    failure = null;
  }

  /** Gerät suchen, solange die Ansicht offen ist: Oft wird es erst jetzt angesteckt. */
  $effect(() => {
    const look = async () => {
      if (document.hidden || reading || app.archiveRunning) return;
      const found = await api.seestarDevices().catch(() => null);
      if (found) devices = found;
    };
    // Ohne `untrack` hinge die Suche am Lesezustand und bräche beim Aufräumen das Lesen ab, das sie gerade ausgelöst hat.
    untrack(() => void look());
    const timer = setInterval(look, 2500);
    return () => {
      closed = true;
      clearInterval(timer);
      void api.seestarCancel();
    };
  });

  // Neu lesen, wenn ein Gerät dazukommt und nach jedem Einlesen der Bibliothek, denn dann ist Geholtes bekannt.
  $effect(() => {
    void app.revision;
    const connected = volume !== null;
    untrack(() => {
      if (!connected) forget();
      else if (reading) outdated = true;
      else if (!app.archiveRunning) void read();
    });
  });

  const fresh = $derived(view?.groups.filter((group) => group.newCount > 0) ?? []);
  const known = $derived(view?.groups.filter((group) => group.newCount === 0 && group.knownCount + group.goneCount > 0) ?? []);
  const picked = $derived((view?.groups ?? []).filter((group) => isSelected(group, choices[group.key])));
  const totals = $derived(importTotals(picked, choices));
  const seconds = $derived(
    totals.bytes / SEESTAR_RATE + totals.restoreBytes / ARCHIVE_RATE + (totals.bytes + totals.restoreBytes) / LIBRARY_RATE,
  );

  const index = (group: ImportGroup) => view?.groups.indexOf(group) ?? -1;
  const night = (value: string) => nightLabel(value).replace(` ${new Date().getFullYear()}`, "");
  const facts = (group: ImportGroup) =>
    [
      `${integer(group.newCount)} neue`,
      group.exposures.map((exposure) => `${exposure.toLocaleString("de-DE")} s`).join(" und "),
      filterShort(group.filter),
      group.mosaic ? "Mosaik" : null,
      group.nights.length === 1 ? `Nacht ${night(group.nights[0]!)}` : group.nights.length > 1 ? `${group.nights.length} Nächte` : null,
      duration(group.newSeconds),
    ]
      .filter(Boolean)
      .join(" · ");

  /** Anderer Filter als bisher im gewählten Projekt: Beides zusammen lässt sich nicht stacken. */
  function otherFilter(group: ImportGroup, target: ImportTarget): string | null {
    if (target.kind !== "project") return null;
    const main = app.projects.find((project) => project.id === target.projectId)?.exposure.byFilter[0]?.filter;
    return main && main.toUpperCase() !== group.filter.toUpperCase() ? filterShort(main) : null;
  }

  function track(check: Promise<boolean>) {
    checks.add(check);
    void check.finally(() => checks.delete(check));
  }

  async function fetchAll() {
    fetching = true;
    // Ein Klick aus dem Namensfeld heraus kommt hier an, bevor der neue Name geprüft ist. Gilt er nicht, startet nichts.
    const valid = (await Promise.all(checks)).every(Boolean);
    if (valid && picked.length > 0) {
      const wanted: ImportChoice[] = picked.map((group) => {
        const choice = choices[group.key]!;
        return { key: group.key, target: targetRequest(choice.target), gone: choice.gone, restore: choice.restore };
      });
      await planner.run(() => api.planImport(wanted));
    }
    fetching = false;
  }
</script>

{#snippet ziel(group: ImportGroup, choice: Choice)}
  {@const other = otherFilter(group, choice.target)}
  {@const rival = clash(group, picked, choices)}
  <Zielwahl
    {group}
    target={choice.target}
    disabled={app.archiveRunning || fetching}
    onchange={(target) => Object.assign(choice, { target, chosen: true, restore: false })}
    oncheck={track}
  />
  {#if other}
    <p class="warnung">Dieses Projekt enthält bisher {other}</p>
  {:else if rival}
    <p class="warnung">In diesen Ordner kommt auch {rival.name}, {filterShort(rival.filter)}{rival.mosaic ? ", Mosaik" : ""}</p>
  {:else if choice.target.kind === "newFolder" && choice.target.otherFilter}
    <p class="leise">Eigener Ordner für {filterShort(group.filter)}</p>
  {:else if group.newCount > 0 && group.knownCount > 0}
    <p class="leise zahl">{integer(group.knownCount)} schon da</p>
  {/if}
  {#if choice.target.kind === "project" && choice.target.archivedCount > 0}
    <label>
      <input type="checkbox" bind:checked={choice.restore} disabled={app.archiveRunning} />
      <span class="zahl">
        {integer(choice.target.archivedCount)} ältere dazuholen ({bytes(choice.target.archivedBytes)})
      </span>
    </label>
  {/if}
{/snippet}

<div class="rahmen">
  <button class="zurueck" onclick={() => (app.importing = false)}>← Bibliothek</button>
  <div class="kopf">
    <h1>Vom Teleskop holen</h1>
    <p class="leise">Nur Einzelaufnahmen. Auf dem Teleskop wird nichts geändert oder gelöscht.</p>
    <p class="geraet leise">
      <i class:an={device !== null}></i>
      {#if device}
        {device.label} an {device.root.slice(0, 2)} verbunden
      {:else if devices && devices.length > 1}
        Mehrere Teleskope verbunden
      {:else}
        Kein Teleskop verbunden
      {/if}
    </p>
  </div>

  <div class="inhalt">
    {#if view}
      {#each fresh as group (group.key)}
        {@const choice = choices[group.key]!}
        <div class="gruppe" class:aus={!choice.picked}>
          <input
            type="checkbox"
            bind:checked={choice.picked}
            disabled={app.archiveRunning}
            aria-label={`${group.name} holen`}
          />
          {#if group.hasPreview}
            <img src={api.seestarPreviewUrl(view.reading, index(group))} alt="" />
          {:else}
            <span class="leer"></span>
          {/if}
          <div class="was">
            <p class="name">{group.name}{#if group.code !== group.name}<span class="code">{group.code}</span>{/if}</p>
            <p class="leise zahl">{facts(group)}</p>
            <p class="leise zahl">{bytes(group.newBytes)}</p>
          </div>
          <div class="wohin">
            {@render ziel(group, choice)}
            {#if group.goneCount > 0}
              <label>
                <input type="checkbox" bind:checked={choice.gone} disabled={app.archiveRunning} />
                <span class="zahl">{integer(group.goneCount)} früher gelöschte mitholen ({bytes(group.goneBytes)})</span>
              </label>
            {/if}
          </div>
        </div>
      {:else}
        <p class="stand">Nichts Neues auf dem Teleskop.</p>
      {/each}

      {#if known.length > 0}
        <button class="bekannt" aria-expanded={showKnown} onclick={() => (showKnown = !showKnown)}>
          {showKnown ? "▾" : "▸"} {knownTitle(known)}
          {#if !showKnown}({known.slice(0, 4).map((group) => group.name).join(", ")}{known.length > 4 ? " …" : ""}){/if}
        </button>
        {#if showKnown}
          <ul class="bekannte">
            {#each known as group (group.key)}
              {@const choice = choices[group.key]!}
              <li>
                <span>{group.name}{#if group.code !== group.name}&nbsp;<span class="code">{group.code}</span>{/if}</span>
                <span class="leise zahl">
                  {filterShort(group.filter)}, {group.knownCount > 0 ? frameCount(group.knownCount) : "nichts mehr da"}
                </span>
                {#if group.goneCount > 0}
                  <label>
                    <input
                      type="checkbox"
                      checked={choice.picked && choice.gone}
                      disabled={app.archiveRunning}
                      onchange={(event) => {
                        choice.gone = event.currentTarget.checked;
                        choice.picked = event.currentTarget.checked;
                      }}
                    />
                    <span class="zahl">{integer(group.goneCount)} früher gelöschte holen ({bytes(group.goneBytes)})</span>
                  </label>
                  {#if isSelected(group, choice)}<div class="wohin">{@render ziel(group, choice)}</div>{/if}
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
      {/if}

      {#if view.issues.length > 0}
        <details>
          <summary>{view.issues.length === 1 ? "1 Hinweis" : `${view.issues.length} Hinweise`} zum Gerät</summary>
          <ul>
            {#each view.issues as issue, at (at)}<li class="leise">{issue}</li>{/each}
          </ul>
        </details>
      {/if}
    {:else if reading}
      <p class="stand">Vergleicht die Aufnahmen auf dem Teleskop mit deiner Bibliothek …</p>
    {:else if failure}
      <div class="stand">
        <p>{failure}</p>
        <button class="knopf" onclick={read}>Noch einmal versuchen</button>
      </div>
    {:else if devices && devices.length > 1}
      <p class="stand">Es sind mehrere Teleskope angeschlossen. Lass nur eines dran.</p>
    {:else if devices}
      <div class="stand">
        <p>Schalte dein Teleskop ein und verbinde es per USB-Kabel mit dem Rechner.</p>
        <p class="leise">Windows zeigt dann ein neues Laufwerk, die App findet es von selbst. Beim DWARF II steckst du stattdessen seine Speicherkarte in einen Kartenleser.</p>
      </div>
    {/if}
  </div>

  {#if running}
    <footer>
      <div class="summe">
        <strong>{running.title}</strong>
        <div class="balken"><i style:width={`${share(running) * 100}%`}></i></div>
        <p class="leise zahl">
          {PHASE_LABELS[running.state]}{running.state === "cancelling"
            ? " …"
            : `: ${integer(running.filesDone)} von ${fileCount(running.filesTotal)}`}{running.queued > 1
            ? `, Auftrag ${running.position} von ${running.queued}`
            : ""}
        </p>
      </div>
      <button class="knopf" disabled={running.state === "cancelling"} onclick={cancelRunning}>Abbrechen</button>
    </footer>
  {:else if view && picked.length > 0}
    <footer>
      <div class="summe">
        <strong class="zahl">{frameCount(totals.frames)}, {bytes(totals.bytes)}</strong>
        <p class="leise zahl">
          {#if view.library}nach {view.library.letter} ({bytes(view.library.freeBytes)} frei),{/if}
          {#if totals.restoreBytes > 0}dazu {bytes(totals.restoreBytes)} aus dem Archiv,{/if}
          dauert rund {duration(Math.max(5, seconds))}. Jede Kopie wird zurückgelesen und geprüft.
        </p>
      </div>
      <button class="knopf voll" disabled={fetching || planner.busy || app.archiveRunning || reading} onclick={fetchAll}>Holen</button>
    </footer>
  {/if}
</div>

<style>
  .rahmen {
    display: flex;
    flex-direction: column;
    height: 100%;
    padding: 18px 28px 0;
  }

  .zurueck {
    align-self: start;
    margin-bottom: 10px;
    color: var(--grau);
  }

  .zurueck:hover {
    color: var(--gold);
  }

  .kopf {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 28px;
    padding-bottom: 14px;
    border-bottom: 1px solid var(--linie);
  }

  h1 {
    font: 400 34px/1.1 var(--serif);
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  .geraet {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  .geraet i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--grau-dunkel);
  }

  .geraet i.an {
    background: #8fc38f;
  }

  .inhalt {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding-bottom: 60px;
    scrollbar-gutter: stable;
  }

  .gruppe {
    display: grid;
    grid-template-columns: 18px 84px minmax(0, 1fr) minmax(0, 1fr);
    gap: 18px;
    align-items: center;
    padding: 13px 0;
    border-bottom: 1px solid var(--linie);
  }

  .gruppe.aus img,
  .gruppe.aus .was,
  .gruppe.aus .wohin {
    opacity: 0.45;
  }

  input[type="checkbox"] {
    width: 16px;
    height: 16px;
    accent-color: var(--gold);
  }

  img,
  .leer {
    width: 84px;
    height: 62px;
    border-radius: 3px;
    background: var(--flaeche);
    object-fit: cover;
  }

  .name {
    font: 400 20px/1.25 var(--serif);
  }

  .name .code {
    margin-left: 9px;
    font-size: 12.5px;
  }

  .wohin {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 5px;
  }

  .wohin label,
  .bekannte label {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--grau);
    font-size: 12.5px;
    cursor: pointer;
  }

  .wohin label input,
  .bekannte input {
    width: 14px;
    height: 14px;
  }

  .warnung {
    color: var(--rot);
    font-size: 12.5px;
  }

  .stand {
    display: grid;
    justify-items: center;
    gap: 14px;
    padding: 14vh 20px 8vh;
    color: var(--grau);
    font-size: 15px;
    text-align: center;
  }

  .bekannt {
    margin-top: 18px;
    color: var(--grau);
    text-align: left;
  }

  .bekannt:hover {
    color: var(--creme);
  }

  .bekannte {
    margin-top: 8px;
  }

  .bekannte li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 18px;
    padding: 5px 0 5px 16px;
  }

  .bekannte .wohin {
    flex: 0 1 460px;
    margin-left: auto;
  }

  details {
    margin-top: 18px;
    color: var(--grau);
    font-size: 13px;
  }

  footer {
    display: flex;
    align-items: center;
    gap: 24px;
    margin: 0 -28px;
    padding: 16px 28px 20px;
    border-top: 1px solid var(--linie-hell);
  }

  .summe {
    flex: 1;
  }

  .summe strong {
    font: 400 22px/1.2 var(--serif);
  }

  .balken {
    max-width: 640px;
    height: 6px;
    margin: 9px 0 7px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--flaeche-hell);
  }

  .balken i {
    display: block;
    height: 100%;
    background: var(--gold);
    transition: width 0.3s;
  }

  footer .knopf {
    height: 40px;
    padding: 0 22px;
  }
</style>
