<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import AngenommenerOrt from "../components/AngenommenerOrt.svelte";
  import AstrobinDialog from "../components/AstrobinDialog.svelte";
  import CompareDialog from "../components/CompareDialog.svelte";
  import ExportDialog from "../components/ExportDialog.svelte";
  import GalaxyTableDialog from "../components/GalaxyTableDialog.svelte";
  import InfoPanelDialog from "../components/InfoPanelDialog.svelte";
  import LightsBadge from "../components/LightsBadge.svelte";
  import Labels from "../components/Labels.svelte";
  import MoonIcon from "../components/MoonIcon.svelte";
  import NightDialog from "../components/NightDialog.svelte";
  import Viewer from "../components/Viewer.svelte";
  import {
    getProject,
    linkLocation,
    openInSiril,
    projectQuality,
    qualityCancel,
    qualityStart,
    revealImage,
    revealProject,
    setMainImage,
    setNotes,
    setStatus,
    setTitle,
    previewUrl,
  } from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import {
    angularSize,
    bytes,
    distance,
    duration,
    filterLabel,
    filterShort,
    integer,
    longDate,
    magnitude,
    nightLabel,
  } from "../lib/format";
  import { SEVERITY, reviewList } from "../lib/durchsicht";
  import { openDraft, type NoteView } from "../lib/notizen";
  import { FLAG_HINTS, FLAG_LABELS, assess, countFlags, typicalFwhm } from "../lib/quality";
  import type { ImageRole, ImageRow, LightQuality, ProjectDetail, ProjectStatus, SessionRow } from "../lib/types";

  let { id }: { id: number } = $props();
  // Beim Verlassen steht in `id` schon das nächste Projekt.
  const own = untrack(() => id);

  let detail = $state.raw<ProjectDetail | null>(null);
  let chosen = $state<number | null>(null);
  let showAll = $state(false);
  let note = $state.raw<NoteView>({ text: "", state: "saved", problem: null });
  const draft = openDraft(own, (text) => setNotes(own, text), (view) => (note = view));
  let renaming = $state(false);
  let expanded = $state(false);

  $effect(() => {
    void app.revision;
    void load();
  });

  /** Messwerte der Einzelaufnahmen, neu nach jeder Messung. */
  let lights = $state.raw<LightQuality[] | null>(null);
  let night = $state<string | null>(null);
  let astrobin = $state(false);
  let exporting = $state(false);
  let panel = $state(false);
  let comparing = $state(false);
  let galaxyTable = $state(false);
  /** Vorschlag für Exporte: der Projektordner in der Bibliothek. */
  const projectFolder = $derived(detail?.locations.find((location) => location.role === "library")?.path ?? null);

  $effect(() => {
    void app.revision;
    void app.qualityRevision;
    const wanted = id;
    void projectQuality(wanted)
      .then((result) => {
        if (wanted === id) lights = result;
      })
      .catch((error) => app.say(String(error)));
  });

  /** Zwischenstand während der Messung alle paar Sekunden nachladen, damit die Zahlen wachsen. */
  $effect(() => {
    // Nur ob gemessen wird, nicht der Fortschritt: Sonst begänne das Warten mit jeder Meldung von vorn.
    if (!isMeasuring) return;
    const timer = setInterval(() => {
      void projectQuality(id).then((result) => (lights = result)).catch(() => {});
    }, 4000);
    return () => clearInterval(timer);
  });

  let loads = 0;
  async function load() {
    const turn = ++loads;
    const ticket = draft.ticket;
    const result = await app.attempt(() => getProject(id));
    if (!result || turn !== loads) return;
    detail = result;
    draft.loaded(result.notes, ticket);
  }

  async function keepNote(name: string, saved: Promise<boolean>) {
    if (await saved) return;
    app.say(`Die Notiz zu ${name} ließ sich nicht speichern: ${draft.problem}`, "fehler", {
      label: "Noch einmal",
      run: () => void keepNote(name, draft.flush()),
    });
  }

  onDestroy(() => void keepNote(text?.name ?? "diesem Projekt", draft.leave()));

  const project = $derived(detail ? { ...detail.card, object: detail.object } : null);
  const text = $derived(project ? title(project) : null);
  const object = $derived(detail?.object ?? null);

  const FINISHED: ImageRole[] = ["final", "derived", "sequence"];
  const ROLES: Record<ImageRole, string> = {
    final: "Fertiges Bild",
    stack: "Stack",
    masterstack: "Original-Stack",
    starless: "ohne Sterne",
    starmask: "nur Sterne",
    channel: "Einzelkanal",
    intermediate: "Zwischenstand",
    derived: "Ableitung",
    sequence: "Bildserie",
  };

  const finished = $derived(detail?.images.filter((image) => FINISHED.includes(image.role)) ?? []);
  const others = $derived(detail?.images.filter((image) => !FINISHED.includes(image.role)) ?? []);
  const strip = $derived(showAll || !finished.length ? [...finished, ...others] : finished);
  const current = $derived(
    detail?.images.find((image) => image.id === (chosen ?? detail?.card.mainImage?.id)) ?? strip[0] ?? null,
  );

  const facts = $derived.by(() => {
    if (!project) return [];
    const rows: [string, string][] = [];
    if (object?.distanceLy) rows.push(["Entfernung", distance(object.distanceLy)]);
    if (object?.magnitude != null) rows.push(["Helligkeit", magnitude(object.magnitude)]);
    if (object) rows.push(["Sternbild", object.constellation]);
    if (object?.sizeArcmin) rows.push(["Größe am Himmel", angularSize(object.sizeArcmin)]);
    if (project.exposure.seconds > 0) rows.push(["Belichtung", duration(project.exposure.seconds)]);
    if (project.nights === 1 && project.firstNight) rows.push(["Nacht", longDate(project.firstNight)]);
    if (project.nights > 1) rows.push(["Nächte", String(project.nights)]);
    return rows;
  });

  /** Das Observatorium zeigt das Hauptbild, wenn es Himmelskoordinaten hat. */
  const onSky = $derived(
    detail?.card.kind !== "solarsystem" &&
      Boolean(detail?.images.find((image) => image.id === detail?.card.mainImage?.id)?.wcs),
  );

  const siblings = $derived(
    object ? app.projects.filter((other) => other.id !== id && other.object?.id === object.id) : [],
  );
  const mixed = $derived((project?.exposure.byFilter.length ?? 0) > 1);
  const synthetic = $derived(detail?.images.some((image) => /s2_synt/i.test(image.relPath)) ?? false);
  const fileName = (image: ImageRow) => image.relPath.split("/").at(-1) ?? image.relPath;

  const nights = $derived([...new Set(detail?.sessions.map((row) => row.night).filter(Boolean) ?? [])].toSorted().reverse());
  const assessed = $derived(lights ? assess(lights) : []);
  /** Aussortierte zählen nirgends mit. */
  const used = $derived(lights?.filter((light) => !light.rejected) ?? []);
  const measured = $derived(assessed.filter((entry) => entry.light.quality && !entry.light.rejected));
  /** Auffällige, über die der Nutzer noch nicht entschieden hat. */
  const odd = $derived(reviewList(assessed));
  const flagCounts = $derived(countFlags(odd));
  const pending = $derived(used.filter((light) => !light.quality && !light.error && light.reachable).length);
  const unreachable = $derived(used.filter((light) => !light.quality && !light.error && !light.reachable).length);
  const failedCount = $derived(used.filter((light) => light.error).length);
  /**
   * Eine Messung, die (auch) dieses Projekt betrifft. Was die App von selbst misst, gehört meist zu einem anderen: Dann
   * bleibt der Knopf, denn „Einzelbilder prüfen“ zieht dieses Projekt vor.
   */
  const measuring = $derived.by(() => {
    const progress = app.qualityProgress;
    if (!progress) return null;
    const all = progress.projectId === null && !progress.automatic && pending > 0;
    return progress.projectId === id || all ? progress : null;
  });
  const isMeasuring = $derived(measuring !== null);
  const siteCorrected = $derived(detail?.sessions.reduce((sum, row) => sum + (row.sky?.siteCorrected ?? 0), 0) ?? 0);
  const sharpness = $derived.by(() => {
    const usual = typicalFwhm(measured);
    return usual && `${usual.value.toFixed(1).replace(".", ",")}${usual.arcsec ? "″" : " px"}`;
  });
  /** Nächte mit auffälligen Aufnahmen, die meisten zuerst. */
  const oddNights = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const entry of odd) {
      if (entry.light.night) counts.set(entry.light.night, (counts.get(entry.light.night) ?? 0) + 1);
    }
    return [...counts].toSorted((a, b) => b[1] - a[1] || b[0].localeCompare(a[0]));
  });

  async function startQuality() {
    const total = await app.attempt(() => qualityStart(id));
    if (total === 0) app.say("Alle erreichbaren Einzelaufnahmen sind schon gemessen.", "info");
  }

  async function changeStatus(status: ProjectStatus) {
    const saved = await app.attempt(async () => {
      await setStatus([{ projectId: id, status }]);
      return true;
    });
    if (saved) await app.refresh();
  }

  function moonText(row: SessionRow): string {
    const sky = row.sky;
    if (!sky) return "";
    const parts = [`Mond ${Math.round(sky.moonIllumination * 100)} % beleuchtet`];
    if (sky.moonUp != null) parts.push(`bei ${Math.round(sky.moonUp * 100)} % der Aufnahmen über dem Horizont`);
    parts.push(`mindestens ${Math.round(sky.moonSeparation)}° vom Objekt entfernt`);
    if (sky.dark != null) parts.push(`${Math.round(sky.dark * 100)} % der Aufnahmen in echter Nacht`);
    return parts.join(", ");
  }

  function altitudeText(row: SessionRow): string {
    const { altitudeMin: low, altitudeMax: high } = row.sky ?? {};
    if (low == null || high == null) return "";
    const [a, b] = [Math.round(low), Math.round(high)];
    return a === b ? `${a}°` : `${a}–${b}°`;
  }

  function sessionTitle(row: SessionRow): string {
    return [
      row.camera,
      row.gain != null ? `Gain ${row.gain}` : null,
      row.tempMinC != null && row.tempMaxC != null ? `Sensor ${temperature(row.tempMinC, row.tempMaxC)}` : null,
      moonText(row),
      "Klick: Höhenkurve und Einzelbilder dieser Nacht",
    ]
      .filter(Boolean)
      .join("\n");
  }

  const degrees = (value: number) => `${value.toFixed(1).replace(".", ",")}°`;

  function temperature(min: number, max: number): string {
    const [from, to] = [Math.round(min), Math.round(max)];
    return from === to ? `${from} °C` : `${from} bis ${to} °C`;
  }

  function describe(image: ImageRow): string {
    return [
      ROLES[image.role],
      image.width && image.height ? `${integer(image.width)} × ${integer(image.height)} px` : null,
      bytes(image.sizeBytes),
      image.field ? `${degrees(image.field[0])} × ${degrees(image.field[1])}` : null,
      image.isLinear ? "noch linear, Vorschau gestretcht" : null,
      image.error,
    ]
      .filter(Boolean)
      .join(" · ");
  }

  async function rename(value: string) {
    renaming = false;
    if (!text || value.trim() === text.name) return;
    await app.attempt(() => setTitle(id, value.trim() === text.automatic ? null : value));
    await app.refresh();
  }

  let relinking = $state<number | null>(null);
  const otherProjects = $derived(
    app.projects.filter((other) => other.id !== id).toSorted((a, b) => title(a).name.localeCompare(title(b).name, "de")),
  );

  /** Ordnet einen Archivordner einem anderen Projekt zu. Der Scan überschreibt das nie. */
  async function relink(locationId: number, projectId: number) {
    relinking = null;
    const done = await app.attempt(async () => {
      await linkLocation(locationId, projectId);
      return true;
    });
    if (!done) return;
    // Mit seinem letzten Ordner geht dieses Projekt im gewählten auf.
    if (detail?.locations.length === 1) app.openProject(projectId);
    const target = app.projects.find((other) => other.id === projectId);
    app.say(`Archivordner gehört jetzt zu ${target ? title(target).name : "dem gewählten Projekt"}`, "info");
    await app.refresh();
  }

  async function choose(imageId: number | null) {
    await app.attempt(() => setMainImage(id, imageId));
    await app.refresh();
  }
</script>

{#if detail && project && text}
  <article class:gross={expanded}>
    <section class="buehne">
      {#if !expanded}<button class="zurueck" onclick={() => (app.projectId = null)}>← Zurück</button>{/if}
      <div class="bild">
        {#if current}
          <Viewer image={current} bind:expanded>
            {#snippet overlay(state)}<Labels image={current} view={state} projectId={id} />{/snippet}
          </Viewer>
        {:else}
          <p class="leer">In diesem Ordner liegt noch kein Bild.</p>
        {/if}
      </div>

      {#if current && !expanded}
        <div class="leiste">
          <div class="angaben">
            <p class="datei">{current.relPath}</p>
            <p class="zahl">{describe(current)}</p>
          </div>
          {#if current.id !== detail.card.mainImage?.id}
            <button class="knopf" onclick={() => choose(current.id)}>Als Hauptbild</button>
          {:else if detail.card.mainImagePinned}
            <button class="knopf" onclick={() => choose(null)} title="Die App wählt das Hauptbild wieder selbst">
              Festlegung aufheben
            </button>
          {/if}
          <button class="knopf" onclick={() => app.attempt(() => revealImage(current.id))}>Im Explorer zeigen</button>
          <button class="knopf" onclick={() => app.attempt(() => openInSiril(current.id))}>In Siril öffnen</button>
          <button class="knopf" onclick={() => (exporting = true)} title="Als PNG oder JPG, wahlweise beschriftet">
            Exportieren …
          </button>
          <button class="knopf" onclick={() => (panel = true)} title="Infotafel im Stil deiner Vorlagen, Seitenleiste, Datenblatt oder Übersicht">
            Infotafel …
          </button>
          {#if current.wcs}
            <button class="knopf" onclick={() => (galaxyTable = true)} title="Galaxien im Bildfeld mit Rotverschiebung">
              Galaxien …
            </button>
            <button class="knopf" onclick={() => (comparing = true)} title="Mit einer anderen Fassung deckungsgleich vergleichen">
              Vergleichen …
            </button>
          {/if}
          {#if onSky}
            <button class="knopf" onclick={() => app.showOnSky(id)} title="Das Hauptbild an seiner Stelle am Himmel">
              Am Himmel zeigen
            </button>
          {/if}
        </div>
      {/if}

      {#if detail.images.length > 1 && !expanded}
        <div class="streifen">
          {#each strip as image (image.id)}
            <button
              class:aktiv={image.id === current?.id}
              onclick={() => (chosen = image.id)}
              title={`${image.relPath} (${ROLES[image.role]})`}
            >
              <img src={previewUrl(image, 320)} alt={fileName(image)} loading="lazy" />
              {#if image.id === detail.card.mainImage?.id}<span>Hauptbild</span>{/if}
            </button>
          {/each}
          {#if others.length && finished.length}
            <button class="mehr" onclick={() => (showAll = !showAll)}>
              {showAll ? "nur fertige Bilder" : `${others.length} weitere ${others.length === 1 ? "Datei" : "Dateien"}`}
            </button>
          {/if}
        </div>
      {/if}
    </section>

    <aside hidden={expanded}>
      <p class="art">{text.kind}</p>
      {#if renaming}
        <input
          class="feld titel"
          value={text.name}
          placeholder={text.automatic}
          aria-label="Anzeigename"
          {@attach (input: HTMLInputElement) => input.select()}
          onblur={(event) => rename(event.currentTarget.value)}
          onkeydown={(event) => {
            if (event.key === "Enter") event.currentTarget.blur();
            if (event.key === "Escape") renaming = false;
          }}
        />
      {:else}
        <h1><button onclick={() => (renaming = true)} title="Anzeigenamen ändern">{text.name}</button></h1>
      {/if}
      <p class="code">{[text.code, ...(object?.aliases.slice(0, 4) ?? [])].filter(Boolean).join(" · ")}</p>
      <div class="projektstand">
        <div class="wahl" role="group" aria-label="Stand des Projekts">
          <button class:an={project.status === "open"} aria-pressed={project.status === "open"} onclick={() => changeStatus("open")}>
            Offen
          </button>
          <button
            class="gold"
            class:an={project.status === "done"}
            aria-pressed={project.status === "done"}
            title="Abgeschlossene Projekte schlägt die App zum Archivieren vor"
            onclick={() => changeStatus("done")}
          >
            Abgeschlossen
          </button>
        </div>
        {#if project.status === "open" && project.reopenedMs !== null}
          <span class="leise">Neue Aufnahmen haben es wieder geöffnet</span>
        {/if}
      </div>
      <div class="strich"></div>

      <dl class="fakten">
        {#each facts as [label, value] (label)}
          <div>
            <dt class="etikett">{label}</dt>
            <dd class="zahl">{value}</dd>
          </div>
        {/each}
      </dl>

      {#if detail.sessions.length}
        <h2>Belichtung</h2>
        <ul class="filter zahl">
          {#each project.exposure.byFilter as entry (entry.filter)}
            <li style:--anteil={entry.seconds / project.exposure.seconds}>
              <span>{filterLabel(entry.filter)}</span>
              <span>{duration(entry.seconds)}</span>
              <span class="leise">{integer(entry.count)} Aufnahmen</span>
            </li>
          {/each}
        </ul>
        {#if project.exposure.byFilter.some((entry) => entry.filter === "LP")}
          <p class="erklaerung">
            Der Dualband-Filter nimmt Hα und OIII gleichzeitig auf, die Zeit zählt deshalb nur einmal.
            {#if synthetic}SII wurde nicht belichtet, der SII-Kanal in diesem Projekt ist berechnet.{/if}
          </p>
        {/if}
        <table class="zahl">
          <thead>
            <tr>
              <th>Nacht</th>{#if mixed}<th>Filter</th>{/if}<th>Aufnahmen</th><th>Zeit</th><th>Mond</th>
              <th title="Höhe des Objekts über dem Horizont während der Aufnahmen">Höhe</th>
            </tr>
          </thead>
          <tbody>
            {#each detail.sessions as row (`${row.night}|${row.filter}|${row.exposureS}|${row.gain}|${row.camera}`)}
              <tr title={sessionTitle(row)} class="nacht" onclick={() => row.night && (night = row.night)}>
                <td>{nightLabel(row.night)}</td>
                {#if mixed}<td>{filterShort(row.filter)}</td>{/if}
                <td>{integer(row.count)} × {row.exposureS} s</td>
                <td>{duration(row.seconds)}</td>
                <td>
                  {#if row.sky}
                    <MoonIcon fraction={row.sky.moonIllumination} />
                    {Math.round(row.sky.moonIllumination * 100)} %{#if row.sky.moonUp === 0}{" "}<span class="leise">unter</span
                      >{/if}
                  {/if}
                </td>
                <td>{altitudeText(row)}{#if row.sky?.siteCorrected}<span class="stern" title="Ort berichtigt">*</span>{/if}</td>
              </tr>
            {/each}
          </tbody>
        </table>
        <p class="erklaerung">
          Klick auf eine Nacht zeigt Höhenkurve, Mond, Dämmerung und die Einzelbilder. „unter“: Der Mond stand die ganze
          Zeit unter dem Horizont.
        </p>
        {#if siteCorrected > 0}
          <p class="erklaerung">
            * Bei {siteCorrected === 1 ? "1 Aufnahme" : `${integer(siteCorrected)} Aufnahmen`} steht ein offensichtlich falscher Ort
            im Dateikopf. Gerechnet ist mit dem Ort der übrigen Aufnahmen dieser Nacht.
          </p>
        {/if}
        <AngenommenerOrt {id} />

        <h2>Einzelbilder</h2>
        {#if lights}
          <p class="stand zahl">
            {#if measured.length}
              {integer(measured.length)} von {integer(used.length)} gemessen{#if sharpness}, Halbwertsbreite im Mittel
                {sharpness}{/if}.
            {:else}
              Noch nicht gemessen. Die App misst Schärfe, Sterne, Himmelshelligkeit und Spuren von Satelliten, ohne
              etwas an den Dateien zu ändern.
            {/if}
            {#if unreachable}{integer(unreachable)} liegen auf einem Laufwerk, das gerade fehlt.{/if}
            {#if failedCount}{integer(failedCount)} ließen sich nicht lesen.{/if}
          </p>
          {#if odd.length}
            <p class="merkmale">
              {#each SEVERITY.filter((flag) => flagCounts[flag]) as flag (flag)}
                <button title={FLAG_HINTS[flag]} onclick={() => app.openReview(id, { flag })}>
                  <b class="zahl">{integer(flagCounts[flag])}</b> {FLAG_LABELS[flag]}
                </button>
              {/each}
            </p>
            <ul class="auffaellig">
              {#each oddNights as [oddNight, count] (oddNight)}
                <li>
                  <button onclick={() => (night = oddNight)}>{nightLabel(oddNight)}</button>
                  <span class="leise zahl">{integer(count)} auffällig</span>
                </li>
              {/each}
            </ul>
          {/if}
          {#if project.rejected.count > 0}
            <p class="aussortiert">
              <span class="zahl">
                {integer(project.rejected.count)} aussortiert ({duration(project.rejected.seconds)}), zählen nirgends mit
              </span>
              <button class="link" onclick={() => app.openReview(id, { rejected: true })}>Ansehen</button>
            </p>
          {/if}
          <div class="knoepfe">
            {#if odd.length}
              <button class="knopf haupt" onclick={() => app.openReview(id)}>Durchsehen ({integer(odd.length)})</button>
            {/if}
            {#if measuring}
              <div class="messung">
                <span class="zahl">{integer(measuring.done)} von {integer(measuring.total)} gemessen</span>
                <i style:--anteil={measuring.total ? measuring.done / measuring.total : 0}></i>
              </div>
              <button class="knopf" onclick={() => app.attempt(qualityCancel)}>Abbrechen</button>
            {:else if pending}
              <button
                class="knopf"
                onclick={startQuality}
                disabled={app.archiveRunning || (app.qualityProgress !== null && !app.qualityProgress.automatic)}
              >
                {measured.length ? `${integer(pending)} weitere prüfen` : `Einzelbilder prüfen (${integer(pending)})`}
              </button>
            {/if}
            {#if detail.sessions.length}
              <button class="knopf" onclick={() => (astrobin = true)} title="Belichtungstabelle für AstroBin">
                AstroBin-Tabelle
              </button>
            {/if}
          </div>
        {/if}
      {/if}

      <h2>Dateien <LightsBadge state={project.lights} /></h2>
      {#each detail.locations as location (location.id)}
        <div class="ort" class:weg={!location.available}>
          <button
            disabled={!location.available}
            onclick={() => app.attempt(() => revealProject(id, location.id))}
            title="Im Explorer öffnen"
          >
            {location.path}
          </button>
          <span class="zahl">{bytes(location.sizeBytes)}</span>
        </div>
        {#if !location.online}<p class="erklaerung">Laufwerk nicht angeschlossen</p>{/if}
        {#if location.role === "archive"}
          <p class="erklaerung">
            Archiv, {location.linkSource === "user" ? "von dir zugeordnet" : "automatisch zugeordnet"} ·
            <button class="link" onclick={() => (relinking = relinking === location.id ? null : location.id)}>
              Zuordnung ändern
            </button>
          </p>
          {#if relinking === location.id}
            <select
              class="feld zuordnung"
              aria-label="Projekt für diesen Archivordner"
              onchange={(event) => relink(location.id, Number(event.currentTarget.value))}
            >
              <option value="" selected disabled>Gehört zu Projekt …</option>
              {#each otherProjects as other (other.id)}
                <option value={other.id}>{title(other).name} ({other.name})</option>
              {/each}
            </select>
          {/if}
        {/if}
      {/each}

      {#if siblings.length}
        <h2>Weitere Ordner dieses Objekts</h2>
        <ul class="geschwister">
          {#each siblings as other (other.id)}
            <li><button onclick={() => app.openProject(other.id)}>{other.name}</button></li>
          {/each}
        </ul>
      {/if}

      {#if current?.history.length}
        <h2>Bearbeitung laut Siril</h2>
        <ol class="schritte">
          {#each current.history as step, index (index)}<li>{step}</li>{/each}
        </ol>
      {/if}

      <h2>Notizen</h2>
      <textarea
        class="feld"
        rows="4"
        placeholder="Nur in der App gespeichert"
        value={note.text}
        oninput={(event) => draft.edit(event.currentTarget.value)}
        onblur={() => void draft.flush()}
      ></textarea>
      <p class="notizstand" class:rot={note.state === "failed"} role="status">
        {#if note.state === "failed"}
          Nicht gespeichert: {note.problem}
          <button class="link" onclick={() => void draft.flush()}>Noch einmal</button>
        {:else if note.state === "open"}wird gespeichert …{/if}
      </p>
    </aside>
  </article>

  {#if night}
    <NightDialog
      projectId={id}
      target={text.name}
      {nights}
      bind:night
      {assessed}
      onclose={() => (night = null)}
    />
  {/if}
  {#if exporting && current}
    <ExportDialog image={current} name={text.name} folder={projectFolder} onclose={() => (exporting = false)} />
  {/if}
  {#if panel && current}
    <InfoPanelDialog {project} detail={{ ...detail, notes: note.text }} image={current} folder={projectFolder} {sharpness} onclose={() => (panel = false)} />
  {/if}
  {#if galaxyTable && current}
    <GalaxyTableDialog image={current} name={text.name} code={object?.code ?? ""} folder={projectFolder} onclose={() => (galaxyTable = false)} />
  {/if}
  {#if comparing && current}
    <CompareDialog {project} images={detail.images} image={current} {siblings} folder={projectFolder} onclose={() => (comparing = false)} />
  {/if}
  {#if astrobin}
    <AstrobinDialog sessions={detail.sessions} lights={lights ?? []} onclose={() => (astrobin = false)} />
  {/if}
{/if}

<style>
  /* Feste Höhe: Sonst rückte beim Tippen alles darunter. */
  .notizstand {
    min-height: 18px;
    margin-top: 4px;
    color: var(--grau);
    font-size: 12px;
  }

  .notizstand.rot {
    color: var(--rot);
  }

  article {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 476px;
    height: 100%;
  }

  .buehne {
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 18px 28px;
  }

  .zurueck {
    align-self: start;
    padding: 4px 0 12px;
    color: var(--grau);
  }

  .zurueck:hover {
    color: var(--gold);
  }

  .bild {
    flex: 1;
    display: grid;
    place-items: center;
    min-height: 0;
  }

  article.gross {
    grid-template-columns: minmax(0, 1fr);
  }

  article.gross .buehne {
    padding: 8px;
  }

  .leiste {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    padding: 16px 0 14px;
  }

  .angaben {
    flex: 1 1 280px;
    min-width: 0;
    color: var(--grau);
    font-size: 12.5px;
  }

  .datei {
    overflow: hidden;
    color: var(--creme);
    font-size: 13.5px;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: text;
  }

  .streifen {
    display: flex;
    gap: 8px;
    overflow-x: auto;
    padding: 3px 3px 8px;
  }

  .streifen button {
    position: relative;
    flex: none;
    width: 74px;
    height: 92px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--flaeche);
    opacity: 0.62;
    transition: opacity 0.15s;
  }

  .streifen button:hover,
  .streifen button.aktiv {
    opacity: 1;
  }

  .streifen button.aktiv {
    outline: 2px solid var(--gold);
    outline-offset: 1px;
  }

  .streifen img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .streifen span {
    position: absolute;
    inset: auto 0 0;
    padding: 2px 0;
    background: rgb(8 10 17 / 82%);
    color: var(--gold);
    font-size: 10px;
  }

  .streifen .mehr {
    width: 92px;
    padding: 8px;
    border: 1px solid var(--linie-hell);
    font-size: 12px;
    opacity: 1;
  }

  aside {
    overflow: hidden auto;
    padding: 44px 32px 48px 36px;
    border-left: 1px solid var(--linie);
    background: linear-gradient(to right, var(--flaeche), var(--nacht) 70%);
  }

  h1 {
    margin: 6px 0;
    font: 400 44px/1.08 var(--serif);
    text-wrap: balance;
    user-select: text;
  }

  h1 button {
    text-align: left;
  }

  h1 button:hover {
    color: var(--gold);
  }

  .titel {
    width: 100%;
    height: 60px;
    margin: 4px 0;
    font: 400 34px/1 var(--serif);
  }

  aside > .code {
    font-size: 13px;
    user-select: text;
  }

  .strich {
    height: 2px;
    margin: 22px 0 24px;
    background: linear-gradient(to right, var(--gold) 48px, var(--linie) 48px);
  }

  .fakten {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 20px 24px;
  }

  .fakten dd {
    margin-top: 2px;
    font-size: 18.5px;
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 38px 0 12px;
    font: 400 21px/1.2 var(--serif);
  }

  .filter li {
    position: relative;
    display: grid;
    grid-template-columns: 1fr auto 122px;
    gap: 14px;
    padding: 7px 0 10px;
  }

  .filter li::after {
    content: "";
    position: absolute;
    inset: auto 0 3px;
    height: 2px;
    background: var(--gold);
    transform: scaleX(var(--anteil));
    transform-origin: left;
  }

  .leise {
    color: var(--grau);
    text-align: right;
    white-space: nowrap;
  }

  .erklaerung {
    margin: 6px 0 12px;
    color: var(--grau);
    font-size: 12.5px;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12.5px;
  }

  th {
    padding: 8px 8px 6px 0;
    color: var(--grau);
    font-weight: 450;
    text-align: left;
  }

  td {
    padding: 6px 8px 6px 0;
    border-top: 1px solid var(--linie);
    white-space: nowrap;
  }

  tr.nacht {
    cursor: pointer;
  }

  tr.nacht:hover td {
    color: var(--gold);
  }

  .stand {
    color: var(--grau);
    font-size: 13px;
  }

  .merkmale {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin: 10px 0 6px;
    font-size: 13px;
  }

  .merkmale b {
    color: var(--rot);
    font-weight: 500;
  }

  .merkmale button:hover {
    color: var(--gold);
  }

  .aussortiert {
    display: flex;
    justify-content: space-between;
    margin-top: 10px;
    color: var(--grau);
    font-size: 13px;
  }

  .projektstand {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
    margin-top: 16px;
  }

  .stern {
    color: var(--gold);
  }

  .auffaellig li {
    display: flex;
    justify-content: space-between;
    padding: 4px 0;
    border-top: 1px solid var(--linie);
    font-size: 13px;
  }

  .auffaellig button:hover {
    color: var(--gold);
  }

  .knoepfe {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-top: 14px;
  }

  .messung {
    flex: 1;
    display: grid;
    gap: 6px;
    font-size: 12.5px;
  }

  .messung i {
    height: 3px;
    background: linear-gradient(to right, var(--gold) calc(var(--anteil) * 100%), var(--linie) 0);
  }

  .ort {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    padding: 6px 0;
  }

  .ort button {
    overflow: hidden;
    text-align: left;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ort span {
    white-space: nowrap;
  }

  .ort button:hover:not(:disabled),
  .geschwister button:hover {
    color: var(--gold);
  }

  .weg {
    color: var(--grau-dunkel);
  }

  .link {
    color: var(--gold);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .zuordnung {
    width: 100%;
    margin: 0 0 10px;
  }

  .geschwister li {
    padding: 4px 0;
  }

  .schritte {
    margin: 0;
    padding-left: 20px;
    color: var(--grau);
    font-size: 12.5px;
    user-select: text;
  }

  .schritte li {
    padding: 2px 0;
  }

  textarea {
    width: 100%;
    height: auto;
    padding: 10px 12px;
    resize: vertical;
  }

  .leer {
    color: var(--grau);
  }
</style>
