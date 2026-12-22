<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import Buehne from "../components/durchsicht/Buehne.svelte";
  import Lupe from "../components/durchsicht/Lupe.svelte";
  import * as api from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import { dialogOpen } from "../lib/dialog";
  import { SEVERITY, lightKey as key, reasons, rejectedList, reviewList, typicalFrame } from "../lib/durchsicht";
  import { duration, frameCount, integer, nightLabel } from "../lib/format";
  import { planner } from "../lib/planner.svelte";
  import { FLAG_HINTS, FLAG_LABELS, assess, type Assessed, type Flag } from "../lib/quality";
  import { actionOf } from "../lib/tasten";
  import type { LightQuality, Loupe } from "../lib/types";

  interface Props {
    projectId: number;
    flag: Flag | null;
    /** Nur diese Nacht */
    night: string | null;
    /** Aussortierte zeigen, um sie zurückzulegen */
    rejected: boolean;
  }

  let { projectId, flag, night, rejected }: Props = $props();

  type Decision = "move" | "leave";

  let lights = $state.raw<LightQuality[] | null>(null);
  let filter = $state<Flag | null>(untrack(() => flag));
  /** Entscheidungen dieser Durchsicht. „Verschieben“ gilt erst mit dem Auftrag, „Behalten“ merkt sich die App sofort. */
  let decisions = $state<Record<string, Decision>>({});
  /** Die gezeigte Aufnahme. `at` hilft, wenn sie aus der Liste verschwindet: Dann rückt die nächste nach. */
  let anchor = $state.raw<{ key: string; at: number }>({ key: "", at: 0 });
  let showTypical = $state(false);
  let loupe = $state.raw<{ key: string; data: Loupe } | null>(null);

  $effect(() => {
    void app.revision;
    void app.qualityRevision;
    void app.attempt(() => api.projectQuality(projectId)).then((result) => {
      if (result) lights = result;
    });
  });

  const project = $derived(app.projects.find((entry) => entry.id === projectId) ?? null);
  const name = $derived(project ? title(project).name : "Projekt");
  const assessed = $derived(lights ? assess(lights) : []);

  const open = $derived(assessed.filter((entry) => !night || entry.light.night === night));
  const decided = (light: LightQuality) => decisions[key(light)] !== undefined;
  const everything = $derived(rejected ? rejectedList(open) : reviewList(open, null, decided));
  const counts = $derived(
    SEVERITY.map((entry) => ({ flag: entry, count: everything.filter((item) => item.flags.includes(entry)).length })).filter(
      (entry) => entry.count > 0,
    ),
  );
  /** Ist zum gewählten Grund nichts mehr da, zeigt die Durchsicht wieder alle. Sonst sähe sie fertig aus. */
  const activeFilter = $derived(filter && counts.some((entry) => entry.flag === filter) ? filter : null);
  const list = $derived(activeFilter && !rejected ? reviewList(open, activeFilter, decided) : everything);

  // Kommen beim Messen neue Auffällige dazu, bleibt die gezeigte Aufnahme stehen, nur ihre Nummer ändert sich.
  const index = $derived.by(() => {
    const found = list.findIndex((entry) => key(entry.light) === anchor.key);
    return found >= 0 ? found : Math.min(anchor.at, Math.max(0, list.length - 1));
  });
  const current = $derived<Assessed | null>(list[index] ?? null);
  // Auch was ohne Blättern auf den Schirm kam, ist verankert: Sonst träfe die nächste Taste eine andere Aufnahme.
  $effect(() => {
    if (current && key(current.light) !== anchor.key) anchor = { key: key(current.light), at: index };
  });
  const typical = $derived(current ? typicalFrame(current, assessed) : null);
  const reference = $derived((typical ?? current)?.light.lightId ?? 0);
  const displayed = $derived(showTypical && typical ? typical : current);
  const decision = $derived(current ? decisions[key(current.light)] : undefined);
  const chosen = $derived(everything.filter((entry) => decisions[key(entry.light)] === "move"));
  const chosenSeconds = $derived(chosen.reduce((sum, entry) => sum + entry.light.exposureS, 0));
  const undecided = $derived(everything.filter((entry) => !decisions[key(entry.light)]).length);

  const numberInNight = $derived.by(() => {
    if (!current) return 0;
    const same = assessed
      .filter((entry) => entry.light.night === current.light.night)
      .toSorted((a, b) => (a.light.startMs ?? 0) - (b.light.startMs ?? 0));
    return same.findIndex((entry) => entry.light.lightId === current.light.lightId) + 1;
  });

  const time = (ms: number | null) =>
    ms === null ? "" : `, ${new Date(ms).toLocaleTimeString("de-DE", { hour: "2-digit", minute: "2-digit" })} Uhr`;
  const decimal = (value: number | null | undefined, digits: number, unit = "") =>
    value == null || !Number.isFinite(value)
      ? "–"
      : `${value.toLocaleString("de-DE", { minimumFractionDigits: digits, maximumFractionDigits: digits })}${unit}`;

  const rows = $derived.by(() => {
    const quality = current?.light.quality;
    const norm = current?.norm ?? null;
    if (!current || !quality) return [];
    const scale = quality.pixelScale ?? null;
    const unit = scale === null ? " px" : "″";
    const adu = (value: number | null | undefined) => (value == null ? null : value * 65535);
    const row = (label: string, mark: Flag, value: string, usual: string) => ({ label, value, usual, odd: current.flags.includes(mark) });
    return [
      row("Halbwertsbreite", "unscharf", decimal(current.fwhm, 1, unit), decimal(norm?.fwhm == null ? null : norm.fwhm * (scale ?? 1), 1, unit)),
      row("Sterne", "wolken", integer(quality.stars), norm?.stars == null ? "–" : integer(norm.stars)),
      row("Rundheit (0 = rund)", "laenglich", decimal(quality.eccentricity, 2), decimal(norm?.eccentricity, 2)),
      row("Himmelshelligkeit", "hell", decimal(adu(quality.background), 0), decimal(adu(norm?.background), 0)),
    ];
  });

  // ---- Lupe: kurz warten, damit schnelles Blättern nicht jede Aufnahme vermisst ----
  const loupeKey = $derived(current ? `${current.light.lightId}|${reference}` : "");
  const cache = new Map<string, Loupe>();

  async function fetchLoupe(wanted: string, lightId: number, referenceId: number): Promise<Loupe | null> {
    const known = cache.get(wanted);
    if (known) return known;
    const data = await api.lightLoupe(lightId, referenceId).catch(() => null);
    if (data) cache.set(wanted, data);
    if (cache.size > 40) cache.delete(cache.keys().next().value!);
    return data;
  }

  $effect(() => {
    const [wanted, light, referenceId] = [loupeKey, current?.light, reference];
    if (!light) return;
    const known = cache.get(wanted);
    if (known) {
      loupe = { key: wanted, data: known };
      return;
    }
    const timer = setTimeout(() => {
      void fetchLoupe(wanted, light.lightId, referenceId).then((data) => {
        // Ohne Daten lieber nichts als die Sterne der vorigen Aufnahme.
        if (wanted === loupeKey) loupe = data && { key: wanted, data };
      });
    }, 90);
    return () => clearTimeout(timer);
  });

  // Nachbarn vorladen, dann geht das Blättern sofort.
  const preloaded: HTMLImageElement[] = [];
  $effect(() => {
    const neighbours = [list[index + 1], list[index - 1], typical].filter((entry): entry is Assessed => Boolean(entry));
    const urls = neighbours.map((entry) => {
      const partner = entry === typical ? reference : (typicalFrame(entry, assessed) ?? entry).light.lightId;
      return api.lightUrl(entry.light, partner, 1920);
    });
    const timer = setTimeout(() => {
      preloaded.length = 0;
      for (const url of urls) {
        const picture = new Image();
        picture.src = url;
        preloaded.push(picture);
      }
    }, 120);
    return () => clearTimeout(timer);
  });

  const details = $derived(loupe?.key === loupeKey ? loupe.data : null);
  /** Spuren der gezeigten Aufnahme, Zeilen von oben gezählt. */
  const trails = $derived.by(() => {
    const found = showTypical ? [] : (current?.light.quality?.trails ?? []);
    if (!details || !details.bottomUp) return found;
    const flip = (y: number) => details.fileHeight - 1 - y;
    return found.map((trail) => ({ ...trail, y0: flip(trail.y0), y1: flip(trail.y1) }));
  });

  function show(at: number) {
    const entry = list[at];
    if (!entry) return;
    anchor = { key: key(entry.light), at };
    showTypical = false;
  }

  const go = (step: number) => show(Math.min(list.length - 1, Math.max(0, index + step)));

  function choose(reason: Flag | null) {
    filter = reason;
    anchor = { key: "", at: 0 };
    showTypical = false;
  }

  /** Zur nächsten Aufnahme ohne Entscheidung, sonst einfach eine weiter. */
  function advance() {
    const next = list.findIndex((entry, at) => at > index && !decisions[key(entry.light)]);
    if (next >= 0) show(next);
    else go(1);
  }

  /** Dieselbe Taste noch einmal nimmt die Entscheidung zurück. */
  function decide(choice: Decision) {
    if (!current) return;
    const { light } = current;
    const id = key(light);
    anchor = { key: id, at: index };
    const before = decisions[id];
    const next = before === choice ? undefined : choice;
    if (next) decisions[id] = next;
    else delete decisions[id];
    sent.delete(id);
    if (!rejected && (before === "leave") !== (next === "leave")) remember(light, before, next);
    if (next) advance();
  }

  let saving: Promise<void> = Promise.resolve();

  /** Merkt „Behalten“ sofort, eins nach dem anderen: Überholten sich zwei Aufrufe, bliebe der falsche Stand stehen. */
  function remember(light: LightQuality, before: Decision | undefined, next: Decision | undefined) {
    const id = key(light);
    saving = saving.then(async () => {
      const saved = await app.attempt(async () => {
        await api.setKept([light], next === "leave");
        return true;
      });
      if (saved || decisions[id] !== next) return;
      if (before) decisions[id] = before;
      else delete decisions[id];
    });
  }

  function move() {
    if (!chosen.length) return;
    const lights = chosen.map((entry) => entry.light);
    void planner.open(() => api.planSort(projectId, lights, !rejected), {
      onstarted: () => lights.forEach((light) => sent.add(key(light))),
    });
  }

  /** Schon an einen Auftrag übergeben. Bis zum nächsten Einlesen stehen sie hier noch in der Liste. */
  const sent = new Set<string>();
  // Beim Abbau der Ansicht sind die Props schon die der nächsten.
  const [ownProject, out] = untrack(() => [projectId, !rejected] as const);
  let waiting: LightQuality[] = [];
  $effect(() => {
    waiting = chosen.map((entry) => entry.light);
  });

  // Nicht in `close`: Auch ein Hinweis wie „Durchsehen“ für ein anderes Projekt führt von hier weg.
  onDestroy(() => {
    const left = waiting.filter((light) => !sent.has(key(light)));
    if (!left.length) return;
    app.say(`${frameCount(left.length)} ${left.length === 1 ? "ist" : "sind"} noch nicht verschoben.`, "info", {
      label: "Verschieben …",
      run: () => void planner.open(() => api.planSort(ownProject, left, out)),
    });
  });

  const close = () => (app.review = null);

  function onkeydown(event: KeyboardEvent) {
    if (planner.plan || dialogOpen()) return;
    if (event.key === "Escape") {
      event.stopPropagation();
      close();
      return;
    }
    const action = actionOf("durchsicht", event);
    if (!action) return;
    const run: Record<typeof action, () => void> = {
      zurueck: () => go(-1),
      vor: () => go(1),
      aussortieren: () => decide(rejected ? "leave" : "move"),
      behalten: () => decide(rejected ? "move" : "leave"),
      vergleich: () => (showTypical = !showTypical && typical !== null),
    };
    event.preventDefault();
    // Ohne das löste die Leertaste zusätzlich den zuletzt geklickten Knopf aus.
    event.stopPropagation();
    run[action]();
  }

  /** Hält die aktuelle Aufnahme im Filmstreifen sichtbar. */
  const reveal = (active: boolean) => (element: HTMLElement) => {
    if (active) element.scrollIntoView({ block: "nearest", inline: "center", behavior: "smooth" });
  };
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="durchsicht" role="dialog" aria-label={rejected ? "Aussortierte Aufnahmen" : "Auffällige Aufnahmen"}>
  <section class="links">
    {#if displayed}
      <Buehne
        src={api.lightUrl(displayed.light, reference, 1920)}
        {trails}
        file={details ? { width: details.fileWidth, height: details.fileHeight } : null}
        label={displayed.light.fileName}
      />
    {/if}

    <header>
      <button class="knopf" onclick={close}>← {name}</button>
      {#if current}
        <h1>
          {#if list.length === 1}
            1 {rejected ? "aussortierte" : "auffällige"} Aufnahme{night ? " dieser Nacht" : ""}
          {:else}
            {integer(index + 1)} von {integer(list.length)}
            {rejected ? "aussortierten" : "auffälligen"} Aufnahmen{night ? " dieser Nacht" : ""}
          {/if}
        </h1>
      {/if}
      {#if !rejected && counts.length > 1}
        <div class="filter" role="group" aria-label="Grund">
          <button class:an={activeFilter === null} aria-pressed={activeFilter === null} onclick={() => choose(null)}>
            alle <b class="zahl">{integer(everything.length)}</b>
          </button>
          {#each counts as entry (entry.flag)}
            <button
              class:an={activeFilter === entry.flag}
              aria-pressed={activeFilter === entry.flag}
              title={FLAG_HINTS[entry.flag]}
              onclick={() => choose(entry.flag)}
            >
              {FLAG_LABELS[entry.flag]} <b class="zahl">{integer(entry.count)}</b>
            </button>
          {/each}
        </div>
      {/if}
    </header>

    {#if showTypical && typical}
      <p class="vergleich">Typische Aufnahme zum Vergleich{time(typical.light.startMs)}</p>
    {/if}

    {#if list.length > 1}
      <div class="streifen">
        {#each list as entry, at (entry.light.lightId)}
          {@const choice = decisions[key(entry.light)]}
          <button
            class:aktiv={at === index}
            class:weg={choice === "move"}
            aria-label={`Aufnahme ${at + 1}${choice ? (choice === "move" ? ", wird verschoben" : ", bleibt") : ""}`}
            onclick={() => show(at)}
            {@attach reveal(at === index)}
          >
            <img
              src={api.lightUrl(entry.light, (typicalFrame(entry, assessed) ?? entry).light.lightId, 160)}
              alt=""
              loading="lazy"
              decoding="async"
            />
            {#if choice}<span class="marke">{choice === "move" ? (rejected ? "↩" : "✕") : "✓"}</span>{/if}
          </button>
        {/each}
      </div>
    {/if}

    {#if lights && !current}
      <div class="leer">
        <p>
          {rejected
            ? "In diesem Projekt ist nichts aussortiert."
            : "Nichts Auffälliges mehr. Was du behalten hast, legt dir die App nicht noch einmal vor."}
        </p>
        <button class="knopf" onclick={close}>Zurück zum Projekt</button>
      </div>
    {/if}
  </section>

  <aside>
    {#if current}
      <div class="inhalt">
        <p class="etikett">
          {current.light.night ? `Nacht ${nightLabel(current.light.night)}` : "Ohne Datum"}{time(current.light.startMs)}
        </p>
        <h2>Aufnahme {numberInNight}</h2>
        <button
          class="code datei"
          title="Im Explorer zeigen"
          onclick={() => app.attempt(() => api.revealLight(current.light.lightId))}>{current.light.fileName}</button
        >

        {#each reasons(current) as text, at (text)}
          <p class="grund" class:weiterer={at > 0}>{text}</p>
        {:else}
          <p class="grund unauffaellig">Nicht auffällig</p>
        {/each}

        <div class="lupe" class:wartet={!details}>
          {#if loupe}
            {#if typical}
              <p>{typical.light.night === current.light.night ? "Typisch für diese Nacht" : "Typisch für diese Reihe"}</p>
              <Lupe crops={loupe.data.reference} side={loupe.data.side} columns={3} />
            {/if}
            <p>Diese Aufnahme</p>
            {#if loupe.data.current.count > 0}
              <Lupe crops={loupe.data.current} side={loupe.data.side} columns={3} />
            {:else}
              <p class="leise">Kein brauchbarer Stern gefunden.</p>
            {/if}
            {#if typical && !loupe.data.same && loupe.data.current.count > 0}
              <p class="leise anmerkung">Hier sind es andere Sterne, die Felder ließen sich nicht zuordnen.</p>
            {/if}
          {/if}
        </div>

        <table class="zahl">
          <thead>
            <tr><th></th><th>diese</th><th>üblich</th></tr>
          </thead>
          <tbody>
            {#each rows as row (row.label)}
              <tr>
                <td>{row.label}</td>
                <td class:odd={row.odd}>{row.value}</td>
                <td>{row.usual}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      <div class="fuss">
        <div class="knoepfe">
          {#if rejected}
            <button class="wahl-knopf" class:an={decision === "move"} aria-pressed={decision === "move"} onclick={() => decide("move")}>
              Zurücklegen <kbd>B</kbd>
            </button>
            <button class="wahl-knopf" class:an={decision === "leave"} aria-pressed={decision === "leave"} onclick={() => decide("leave")}>
              Aussortiert lassen <kbd>A</kbd>
            </button>
          {:else}
            <button class="wahl-knopf" class:an={decision === "leave"} aria-pressed={decision === "leave"} onclick={() => decide("leave")}>
              Behalten <kbd>B</kbd>
            </button>
            <button
              class="wahl-knopf rot"
              class:an={decision === "move"}
              aria-pressed={decision === "move"}
              onclick={() => decide("move")}
            >
              Aussortieren <kbd>A</kbd>
            </button>
          {/if}
        </div>
        <p class="leise">
          ← → blättern{typical ? ", Leertaste wechselt zur typischen Aufnahme" : ""}, Mausrad zoomt, Doppelklick zeigt das
          ganze Bild
        </p>
        <div class="summe">
          <span class="zahl">
            {#if chosen.length}
              {integer(chosen.length)} {rejected ? "zum Zurücklegen" : "zum Aussortieren"}, {duration(chosenSeconds)}
            {:else}
              <span class="leise">{integer(undecided)} noch ohne Entscheidung</span>
            {/if}
          </span>
          <button class="knopf haupt" disabled={!chosen.length || app.archiveRunning || planner.busy} onclick={move}>
            {rejected ? "Zurücklegen …" : "Verschieben …"}
          </button>
        </div>
      </div>
    {/if}
  </aside>
</div>

<style>
  .durchsicht {
    position: fixed;
    inset: 0;
    z-index: 15;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 476px;
    background: var(--nacht);
  }

  .links {
    position: relative;
    min-width: 0;
    overflow: hidden;
  }

  header {
    position: absolute;
    inset: 0 0 auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 16px;
    padding: 18px 24px 40px;
    background: linear-gradient(to bottom, rgb(5 6 10 / 82%), transparent);
    pointer-events: none;
  }

  header > * {
    pointer-events: auto;
  }

  h1 {
    font: 400 20px/1.2 var(--serif);
  }

  .filter {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-left: auto;
  }

  .filter button {
    height: 26px;
    padding: 0 11px;
    border: 1px solid var(--linie-hell);
    border-radius: 13px;
    background: rgb(8 10 17 / 72%);
    color: var(--grau);
    font-size: 12.5px;
  }

  .filter button:hover,
  .filter button.an {
    border-color: var(--gold-matt);
    color: var(--creme);
  }

  .filter b {
    margin-left: 2px;
    color: var(--gold);
    font-weight: 500;
  }

  .vergleich {
    position: absolute;
    top: 76px;
    left: 24px;
    padding: 5px 12px;
    border-radius: 4px;
    background: var(--gold);
    color: #17130b;
    font-weight: 500;
  }

  .streifen {
    position: absolute;
    inset: auto 0 0;
    display: flex;
    gap: 7px;
    overflow-x: auto;
    padding: 46px 24px 14px;
    background: linear-gradient(to top, rgb(5 6 10 / 92%) 55%, transparent);
  }

  .streifen button {
    position: relative;
    flex: none;
    width: 56px;
    height: 78px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--flaeche);
    opacity: 0.75;
  }

  .streifen button:hover,
  .streifen button.aktiv {
    opacity: 1;
  }

  .streifen button.aktiv {
    outline: 2px solid var(--gold);
    outline-offset: 2px;
  }

  .streifen img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .streifen .weg img {
    filter: sepia(1) saturate(2.4) hue-rotate(-38deg) brightness(0.9);
  }

  .marke {
    position: absolute;
    right: 4px;
    bottom: 1px;
    color: var(--creme);
    font-size: 14px;
    text-shadow: 0 0 4px #000;
  }

  .weg .marke {
    color: var(--rot);
  }

  .leer {
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 18px;
    height: 100%;
    color: var(--grau);
  }

  aside {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-left: 1px solid var(--linie);
    background: linear-gradient(to right, var(--flaeche), var(--nacht) 70%);
  }

  .inhalt {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 26px 30px 10px;
  }

  h2 {
    margin: 2px 0;
    font: 400 32px/1.15 var(--serif);
  }

  .datei {
    font-size: 12px;
    text-align: left;
    user-select: text;
    word-break: break-all;
  }

  .datei:hover {
    color: var(--gold);
  }

  .grund {
    margin-top: 16px;
    color: var(--rot);
    font: 400 21px/1.25 var(--serif);
  }

  .grund.weiterer {
    margin-top: 3px;
    font-size: 16px;
  }

  .grund.unauffaellig {
    color: var(--grau);
  }

  .lupe {
    display: grid;
    grid-template-columns: 84px minmax(0, 1fr);
    gap: 8px 10px;
    align-items: center;
    min-height: 222px;
    margin: 16px 0 14px;
    transition: opacity 0.2s 0.15s;
  }

  .lupe.wartet {
    opacity: 0.4;
  }

  .lupe p {
    color: var(--grau);
    font-size: 12.5px;
    line-height: 1.35;
  }

  .lupe .anmerkung {
    grid-column: 1 / -1;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }

  th {
    padding: 0 0 6px;
    color: var(--grau);
    font-weight: 400;
    text-align: right;
  }

  td {
    padding: 6px 0;
    border-top: 1px solid var(--linie);
    text-align: right;
  }

  td:first-child {
    color: var(--grau);
    text-align: left;
  }

  .odd {
    color: var(--rot);
  }

  .fuss {
    display: grid;
    gap: 12px;
    padding: 14px 30px 20px;
  }

  .knoepfe {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }

  .wahl-knopf {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 46px;
    padding: 0 14px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    background: var(--flaeche);
  }

  .wahl-knopf:hover {
    border-color: var(--gold);
  }

  .wahl-knopf.an {
    border-color: var(--gold);
    background: rgb(210 174 109 / 18%);
  }

  .wahl-knopf.rot {
    border-color: var(--rot);
    color: var(--rot);
  }

  .wahl-knopf.rot.an {
    background: rgb(224 138 115 / 20%);
  }

  kbd {
    display: grid;
    place-items: center;
    width: 24px;
    height: 22px;
    border: 1px solid var(--linie-hell);
    border-radius: 4px;
    color: var(--grau);
    font: 12px var(--mono);
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  .summe {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--linie-hell);
  }

  @media (max-width: 1250px) {
    .durchsicht {
      grid-template-columns: minmax(0, 1fr) 400px;
    }

    .inhalt,
    .fuss {
      padding-inline: 22px;
    }
  }
</style>
