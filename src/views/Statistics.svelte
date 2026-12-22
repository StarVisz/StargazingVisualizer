<script lang="ts">
  import { getStatistics } from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import { bytes, duration, filterLabel, hours, integer, monthLabel, nightLabel } from "../lib/format";
  import type { Darkness, Exposure, PeriodRow, Statistics } from "../lib/types";

  let stats = $state.raw<Statistics | null>(null);

  $effect(() => {
    void app.revision;
    void app.attempt(getStatistics).then((result) => (stats = result ?? stats));
  });

  const COLORS: Record<string, string> = { LP: "var(--gold)", IRCUT: "#8fa6c4", ASTRO: "#6f7f78" };
  const color = (filter: string) => COLORS[filter.toUpperCase()] ?? "var(--grau-dunkel)";
  /** Gestapelte Balken immer in derselben Reihenfolge, sonst springen die Farben von Zeile zu Zeile. */
  const ORDER = ["LP", "IRCUT", "ASTRO"];
  const rank = (filter: string) => {
    const index = ORDER.indexOf(filter.toUpperCase());
    return index < 0 ? ORDER.length : index;
  };
  const stacked = (exposure: Exposure) => exposure.byFilter.toSorted((a, b) => rank(a.filter) - rank(b.filter));

  const peak = $derived(Math.max(1, ...(stats?.months.map((month) => month.exposure.seconds) ?? [])));
  const strongest = $derived(Math.max(1, ...(stats?.byNight.map((night) => night.exposure.seconds) ?? [])));
  const top = $derived(
    app.projects
      .filter((project) => project.exposure.seconds > 0)
      .toSorted((a, b) => b.exposure.seconds - a.exposure.seconds)
      .slice(0, 12),
  );
  const best = $derived(
    stats?.byNight.reduce<PeriodRow | null>((a, b) => (a && a.exposure.seconds >= b.exposure.seconds ? a : b), null),
  );

  /** Die letzten zwölf Monate: je Monat eine Zeile, je Nacht ein Feld. */
  const calendar = $derived.by(() => {
    if (!stats) return [];
    const nights = new Map(stats.byNight.map((night) => [night.period, night]));
    return stats.months.slice(-12).map(({ period }) => {
      const [year, month] = period.split("-").map(Number) as [number, number];
      const length = new Date(year, month, 0).getDate();
      const days = Array.from(
        { length },
        (_, day) => nights.get(`${period}-${String(day + 1).padStart(2, "0")}`) ?? null,
      );
      return { period, days };
    });
  });

  const titles = $derived(new Map(app.projects.map((project) => [project.name, title(project).name])));
  const names = (row: PeriodRow) => [...new Set(row.projects.map((name) => titles.get(name) ?? name))].join(", ");
  const tooltip = (row: PeriodRow, label: string) =>
    `${label}: ${duration(row.exposure.seconds)}${row.moon != null ? `, Mond ${Math.round(row.moon * 100)} %` : ""}${
      row.projects.length ? `\n${names(row)}` : ""
    }`;

  const MOON_LABELS = ["Mond bis 25 % beleuchtet", "25 bis 50 %", "50 bis 75 %", "ab 75 %"];
  const DARKNESS_LABELS: Record<Darkness, string> = {
    dark: "Nacht (Sonne unter −18°)",
    astronomical: "astronomische Dämmerung",
    nautical: "nautische Dämmerung",
    civil: "bürgerliche Dämmerung",
    day: "Tag",
  };

  const moonRows = $derived(
    stats
      ? [
          { label: "Mond unter dem Horizont", exposure: stats.sky.moonDown },
          ...stats.sky.moonUp.map((exposure, index) => ({ label: MOON_LABELS[index]!, exposure })),
        ]
      : [],
  );
  const darknessRows = $derived(
    stats?.sky.darkness.map((entry) => ({ label: DARKNESS_LABELS[entry.darkness], exposure: entry.exposure })) ?? [],
  );
  const skyPeak = $derived(Math.max(1, ...[...moonRows, ...darknessRows].map((row) => row.exposure.seconds)));
  const placed = $derived(moonRows.reduce((sum, row) => sum + row.exposure.seconds, 0));
  const share = (part: number, whole: number) => `${Math.round((part / Math.max(whole, 1)) * 100)} %`;
  const seconds = (exposures: Exposure[], filter?: string) =>
    exposures.reduce(
      (sum, exposure) =>
        sum +
        (filter === undefined
          ? exposure.seconds
          : (exposure.byFilter.find((entry) => entry.filter.toUpperCase() === filter)?.seconds ?? 0)),
      0,
    );
  const brightMoon = $derived(stats ? stats.sky.moonUp.slice(2) : []);
  const filtersUsed = $derived(stats?.exposure.byFilter.map((entry) => entry.filter) ?? []);
</script>

{#if stats}
  <div class="seite">
    <section>
      <p class="gross"><span class="zahl">{hours(stats.exposure.seconds)}</span> Stunden Licht</p>
      <p class="erklaerung zahl">
        {integer(stats.exposure.count)} Aufnahmen in {integer(stats.nights)} Nächten, verteilt auf
        {stats.projectsWithLights} Projekte
      </p>
    </section>

    {#if stats.exposure.byFilter.length}
      <section>
        <h2>Filter</h2>
        <ul class="balken zahl">
          {#each stats.exposure.byFilter as entry (entry.filter)}
            <li>
              <span>{filterLabel(entry.filter)}</span>
              <i
                style:width={`${(entry.seconds / stats.exposure.byFilter[0]!.seconds) * 100}%`}
                style:background={color(entry.filter)}
              ></i>
              <b>{hours(entry.seconds)} h</b>
            </li>
          {/each}
        </ul>
        <p class="erklaerung">
          Dualband liefert Hα und OIII in derselben Belichtung, die Zeit zählt einmal. SII lässt dieser Filter nicht
          durch, die SII-Kanäle in deinen Bildern sind berechnet.
        </p>
      </section>

      <section>
        <h2>Monate</h2>
        <div class="monate">
          {#each stats.months as month, index (month.period)}
            <div class="monat" title={tooltip(month, monthLabel(month.period, true))}>
              <div class="flaeche">
                <span class="zahl">{month.exposure.seconds ? hours(month.exposure.seconds) : ""}</span>
                <div class="saeule" style:height={`${(month.exposure.seconds / peak) * 88}%`}>
                  {#each month.exposure.byFilter as part (part.filter)}
                    <i style:flex={part.seconds} style:background={color(part.filter)}></i>
                  {/each}
                </div>
              </div>
              <p>
                {monthLabel(month.period)}
                {#if index === 0 || month.period.endsWith("-01")}<br />{month.period.slice(0, 4)}{/if}
              </p>
            </div>
          {/each}
        </div>
      </section>

      <section class="zwei">
        <div>
          <h2>Längste Belichtungen</h2>
          <ol class="zahl">
            {#each top as project (project.id)}
              <li>
                <button onclick={() => app.openProject(project.id)}>{title(project).name}</button>
                <b>{duration(project.exposure.seconds)}</b>
                <i style:width={`${(project.exposure.seconds / top[0]!.exposure.seconds) * 100}%`}></i>
              </li>
            {/each}
          </ol>
        </div>
        <div>
          <h2>Nächte</h2>
          <div class="kalender">
            {#each calendar as month (month.period)}
              <span>{monthLabel(month.period, true)}</span>
              <div class="tage">
                {#each month.days as night, day (day)}
                  <i
                    class:an={night}
                    style:opacity={night ? 0.3 + 0.7 * Math.sqrt(night.exposure.seconds / strongest) : null}
                    title={night ? tooltip(night, nightLabel(night.period)) : null}
                  ></i>
                {/each}
              </div>
            {/each}
          </div>
          {#if best}
            <p class="erklaerung">
              Ergiebigste Nacht: {nightLabel(best.period)} mit {duration(best.exposure.seconds)} ({names(best)}).
            </p>
          {/if}
        </div>
      </section>
    {/if}

    {#if placed > 0}
      <section>
        <h2>Mond und Dunkelheit</h2>
        <div class="zwei">
          <ul class="balken schmal zahl">
            {#each moonRows as row (row.label)}
              <li>
                <span>{row.label}</span>
                <div class="stapel" style:width={`${(row.exposure.seconds / skyPeak) * 100}%`}>
                  {#each stacked(row.exposure) as part (part.filter)}
                    <i style:flex={part.seconds} style:background={color(part.filter)} title={filterLabel(part.filter)}
                    ></i>
                  {/each}
                </div>
                <b>{hours(row.exposure.seconds)} h</b>
              </li>
            {/each}
          </ul>
          <ul class="balken schmal zahl">
            {#each darknessRows as row (row.label)}
              <li>
                <span>{row.label}</span>
                <div class="stapel" style:width={`${(row.exposure.seconds / skyPeak) * 100}%`}>
                  {#each stacked(row.exposure) as part (part.filter)}
                    <i style:flex={part.seconds} style:background={color(part.filter)} title={filterLabel(part.filter)}
                    ></i>
                  {/each}
                </div>
                <b>{hours(row.exposure.seconds)} h</b>
              </li>
            {/each}
          </ul>
        </div>
        <p class="legende">
          {#each filtersUsed as filter (filter)}<span><i style:background={color(filter)}></i>{filterLabel(filter)}</span
            >{/each}
        </p>
        <p class="erklaerung">
          {#if seconds(brightMoon) > 0}
            Bei mehr als halb beleuchtetem Mond über dem Horizont hast du {hours(seconds(brightMoon))} Stunden belichtet,
            {share(seconds(brightMoon, "LP"), seconds(brightMoon))} davon mit dem Dualband-Filter.
          {/if}
          {#if darknessRows.length}
            {share(darknessRows.find((row) => row.label === DARKNESS_LABELS.dark)?.exposure.seconds ?? 0, placed)} der
            Belichtung fiel in echte Nacht.
          {/if}
          {#if stats.sky.unknown.seconds > 0}
            {hours(stats.sky.unknown.seconds)} Stunden ohne Aufnahmeort (etwa vom DWARF II) sind nicht eingeordnet.
          {/if}
          Gerechnet für den Aufnahmeort aus den Dateiköpfen, der die App nicht verlässt.
        </p>
      </section>
    {/if}

    {#if stats.duplicateFiles}
      <section>
        <h2>Doppelt gespeichert</h2>
        <p>
          {integer(stats.duplicateFiles)} Einzelaufnahmen liegen mehrfach auf deinen Laufwerken und belegen zusätzlich
          {bytes(stats.duplicateBytes)}. In der Statistik zählen sie nur einmal.
        </p>
      </section>
    {/if}
  </div>
{/if}

<style>
  .seite {
    height: 100%;
    overflow-y: auto;
    padding: 36px 28px 60px;
  }

  section {
    max-width: 1180px;
    margin: 0 auto 52px;
  }

  .gross {
    font: 400 54px/1.1 var(--serif);
  }

  .erklaerung {
    max-width: 74ch;
    margin-top: 12px;
    color: var(--grau);
  }

  h2 {
    margin-bottom: 18px;
    font: 400 24px/1.2 var(--serif);
  }

  i {
    display: block;
  }

  b {
    font-weight: 500;
    text-align: right;
  }

  .balken li {
    display: grid;
    grid-template-columns: 190px 1fr 80px;
    align-items: center;
    gap: 18px;
    padding: 7px 0;
  }

  .balken i {
    height: 10px;
    border-radius: 2px;
  }

  .balken.schmal li {
    grid-template-columns: 170px 1fr 64px;
    gap: 14px;
    font-size: 13px;
  }

  .stapel {
    display: flex;
    gap: 2px;
    min-width: 2px;
  }

  .legende {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 22px;
    margin-top: 14px;
    color: var(--grau);
    font-size: 12.5px;
  }

  .legende i {
    display: inline-block;
    width: 12px;
    height: 10px;
    margin-right: 8px;
    border-radius: 2px;
    vertical-align: -1px;
  }

  .monate {
    display: flex;
    gap: 10px;
  }

  .monat {
    flex: 1;
    max-width: 92px;
    color: var(--grau);
    font-size: 12px;
    text-align: center;
  }

  .flaeche {
    display: flex;
    flex-direction: column;
    justify-content: end;
    height: 210px;
    border-bottom: 1px solid var(--linie-hell);
  }

  .flaeche span {
    margin-bottom: 6px;
    color: var(--creme);
  }

  .saeule {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .saeule i {
    border-radius: 2px;
  }

  .monat p {
    margin-top: 8px;
  }

  .zwei {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 64px;
  }

  ol {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  ol li {
    position: relative;
    display: grid;
    grid-template-columns: 1fr auto;
    padding: 7px 0 9px;
  }

  ol i {
    position: absolute;
    bottom: 2px;
    height: 2px;
    background: var(--gold-matt);
  }

  ol button {
    text-align: left;
  }

  ol button:hover {
    color: var(--gold);
  }

  .kalender {
    display: grid;
    grid-template-columns: 74px 1fr;
    align-items: center;
    gap: 7px 12px;
    color: var(--grau);
    font-size: 12px;
  }

  .tage {
    display: grid;
    grid-template-columns: repeat(31, 1fr);
    gap: 3px;
  }

  .tage i {
    aspect-ratio: 1;
    border-radius: 2px;
    background: var(--flaeche-hell);
  }

  .tage i.an {
    background: var(--gold);
  }
</style>
