<script lang="ts">
  import { nightChart } from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { dialogKey } from "../lib/dialog";
  import { duration, filterShort, frameCount, integer, nightLabel } from "../lib/format";
  import { lightKey, reviewList } from "../lib/durchsicht";
  import { FLAG_HINTS, FLAG_LABELS, type Assessed } from "../lib/quality";
  import { actionOf } from "../lib/tasten";
  import type { CurvePoint, Darkness, NightChart } from "../lib/types";

  interface Props {
    projectId: number;
    /** Name des Objekts für die Legende */
    target: string;
    /** Alle Nächte des Projekts, neueste zuerst */
    nights: string[];
    night: string;
    /** Bewertete Einzelaufnahmen des Projekts, falls gemessen */
    assessed: Assessed[];
    onclose: () => void;
  }

  let { projectId, target, nights, night = $bindable(), assessed, onclose }: Props = $props();

  let chart = $state.raw<NightChart | null>(null);
  let hover = $state<number | null>(null);

  $effect(() => {
    const wanted = night;
    chart = null;
    void app.attempt(() => nightChart(projectId, wanted)).then((result) => {
      if (result && wanted === night) chart = result;
    });
  });

  const index = $derived(nights.indexOf(night));

  // Zeichenfläche
  const W = 920;
  const H = 270;
  const LEFT = 40;
  const RIGHT = 12;
  const TOP = 12;
  const BOTTOM = 40;
  const MIN_ALT = -15;
  const MAX_ALT = 90;
  const plotW = W - LEFT - RIGHT;
  const plotH = H - TOP - BOTTOM;

  const x = (ms: number) => (chart ? LEFT + ((ms - chart.fromMs) / (chart.toMs - chart.fromMs)) * plotW : LEFT);
  const y = (alt: number) => TOP + ((MAX_ALT - Math.max(MIN_ALT, Math.min(MAX_ALT, alt))) / (MAX_ALT - MIN_ALT)) * plotH;

  const darkness = (sun: number): Darkness =>
    sun >= -0.833 ? "day" : sun >= -6 ? "civil" : sun >= -12 ? "nautical" : sun >= -18 ? "astronomical" : "dark";
  const BANDS: Record<Darkness, string> = {
    day: "#2a3448",
    civil: "#1e2536",
    nautical: "#151b29",
    astronomical: "#0e121d",
    dark: "#07090f",
  };
  const DARKNESS_TEXT: Record<Darkness, string> = {
    day: "Tag",
    civil: "bürgerliche Dämmerung",
    nautical: "nautische Dämmerung",
    astronomical: "astronomische Dämmerung",
    dark: "Nacht",
  };
  const FILTER_COLORS: Record<string, string> = { LP: "var(--gold)", IRCUT: "#8fa6c4" };
  const filterColor = (filter: string) => FILTER_COLORS[filter.toUpperCase()] ?? "var(--grau)";

  const bands = $derived.by(() => {
    if (!chart || chart.curve.length < 2) return [];
    const out: { from: number; to: number; kind: Darkness }[] = [];
    for (let i = 0; i < chart.curve.length - 1; i++) {
      const a = chart.curve[i]!;
      const b = chart.curve[i + 1]!;
      const kind = darkness((a.sunAltitude + b.sunAltitude) / 2);
      const last = out.at(-1);
      if (last && last.kind === kind) last.to = b.unixMs;
      else out.push({ from: a.unixMs, to: b.unixMs, kind });
    }
    return out;
  });

  const line = (points: CurvePoint[], value: (point: CurvePoint) => number) =>
    points.map((point, i) => `${i ? "L" : "M"}${x(point.unixMs).toFixed(1)},${y(value(point)).toFixed(1)}`).join("");

  const hours = $derived.by(() => {
    if (!chart) return [];
    const out: number[] = [];
    const start = new Date(chart.fromMs);
    start.setMinutes(0, 0, 0);
    for (let t = start.getTime() + 3_600_000; t < chart.toMs; t += 3_600_000) out.push(t);
    return out;
  });

  const time = (ms: number) => new Date(ms).toLocaleTimeString("de-DE", { hour: "2-digit", minute: "2-digit" });
  const degrees = (value: number) => `${Math.round(value)}°`;

  /** Messwerte und Merkmale je Aufnahme dieser Nacht. */
  const byKey = $derived(new Map(assessed.map((entry) => [lightKey(entry.light), entry])));
  const frames = $derived(
    (chart?.frames ?? []).map((frame) => ({ frame, key: lightKey(frame), entry: byKey.get(lightKey(frame)) ?? null })),
  );
  const measured = $derived(frames.filter((item) => item.entry?.light.quality));
  const flagged = $derived(frames.filter((item) => item.entry?.flags.length));
  /** Filter dieser Nacht, die Legende nennt zu jedem die Farbe seiner Balken. */
  const filters = $derived([...new Set(frames.map(({ frame }) => frame.filter.toUpperCase()))]);
  /** Auffällige dieser Nacht, über die noch nicht entschieden ist. */
  const undecided = $derived(reviewList(assessed).filter((entry) => entry.light.night === night).length);
  const totalSeconds = $derived(frames.reduce((sum, item) => sum + item.frame.seconds, 0));
  const darkSpan = $derived(
    chart?.twilight?.astronomicalDusk && chart.twilight.astronomicalDawn
      ? `${time(chart.twilight.astronomicalDusk)} bis ${time(chart.twilight.astronomicalDawn)}`
      : null,
  );

  /** Kleine Verläufe der Messwerte über den Aufnahmezeitraum (die ganze Nacht würde die Punkte zusammendrücken). */
  const MINI_H = 74;
  const span = $derived.by(() => {
    if (!measured.length) return null;
    const from = Math.min(...measured.map((item) => item.frame.startMs));
    const to = Math.max(...measured.map((item) => item.frame.startMs + item.frame.seconds * 1000));
    const pad = Math.max(60_000, (to - from) * 0.02);
    return { from: from - pad, to: to + pad };
  });
  const xm = (ms: number) => (span ? LEFT + ((ms - span.from) / (span.to - span.from)) * plotW : LEFT);
  const miniTicks = $derived.by(() => {
    if (!span) return [];
    const step = [600_000, 1_800_000, 3_600_000, 7_200_000].find((s) => (span.to - span.from) / s <= 8) ?? 10_800_000;
    const out: number[] = [];
    for (let t = Math.ceil(span.from / step) * step; t < span.to; t += step) out.push(t);
    return out;
  });
  /** Ab 100 ohne Nachkommastelle, sonst passt die Zahl nicht an den Rand. */
  const axisValue = (value: number) => value.toLocaleString("de-DE", { maximumFractionDigits: value >= 100 ? 0 : 1 });
  const series = $derived.by(() => {
    if (!chart || measured.length < 2) return [];
    const make = (label: string, unit: string, value: (item: (typeof measured)[number]) => number | null) => {
      const values = measured.map(value).filter((v): v is number => v != null && Number.isFinite(v));
      if (!values.length) return null;
      const sorted = values.toSorted((a, b) => a - b);
      const low = sorted[Math.floor(sorted.length * 0.02)]!;
      const high = sorted[Math.ceil(sorted.length * 0.98) - 1]!;
      const pad = (high - low) * 0.15 || Math.abs(high) * 0.1 || 1;
      const [min, max] = [Math.max(0, low - pad), high + pad];
      const yOf = (v: number) => 6 + ((max - Math.min(max, Math.max(min, v))) / (max - min)) * (MINI_H - 12);
      return {
        label,
        unit,
        min,
        max,
        points: measured.flatMap((item) => {
          const v = value(item);
          return v == null || !Number.isFinite(v)
            ? []
            : [{ cx: xm(item.frame.startMs + item.frame.seconds * 500), cy: yOf(v), odd: Boolean(item.entry?.flags.length), v }];
        }),
      };
    };
    // Nie beide Einheiten in einer Kurve: Gibt es Bogensekunden, fehlen die Aufnahmen ohne Maßstab.
    const arcsec = measured.some((item) => item.entry?.fwhmArcsec && item.entry.fwhm != null);
    return [
      make("Halbwertsbreite", arcsec ? "″" : " px", (item) =>
        item.entry?.fwhmArcsec === arcsec ? item.entry.fwhm : null,
      ),
      make("Sterne", "", (item) => item.entry?.light.quality?.stars ?? null),
      make("Himmelshelligkeit", " ADU", (item) => {
        const background = item.entry?.light.quality?.background;
        return background == null ? null : background * 65535;
      }),
    ].filter((entry) => entry !== null);
  });

  const hoverPoint = $derived.by(() => {
    if (hover == null || !chart?.curve.length) return null;
    let best = chart.curve[0]!;
    for (const point of chart.curve) if (Math.abs(point.unixMs - hover) < Math.abs(best.unixMs - hover)) best = point;
    return best;
  });

  function move(event: PointerEvent) {
    if (!chart) return;
    const svg = event.currentTarget as SVGSVGElement;
    const rect = svg.getBoundingClientRect();
    const px = ((event.clientX - rect.left) / rect.width) * W;
    if (px < LEFT || px > W - RIGHT) {
      hover = null;
      return;
    }
    hover = chart.fromMs + ((px - LEFT) / plotW) * (chart.toMs - chart.fromMs);
  }

  async function copyFlagged() {
    const names = flagged.map((item) => item.frame.fileName).join("\n");
    await navigator.clipboard.writeText(names);
    app.say(flagged.length === 1 ? "1 Dateiname kopiert" : `${integer(flagged.length)} Dateinamen kopiert`, "info");
  }

  function onkeydown(event: KeyboardEvent) {
    dialogKey(event, onclose);
    const action = actionOf("nacht", event);
    if (action) event.preventDefault();
    if (action === "frueher" && index < nights.length - 1) night = nights[index + 1]!;
    if (action === "spaeter" && index > 0) night = nights[index - 1]!;
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="nacht-titel">
    <header>
      <div>
        <p class="art">Aufnahmenacht</p>
        <h2 id="nacht-titel">{nightLabel(night)}</h2>
      </div>
      <div class="blaettern">
        <button class="knopf" disabled={index >= nights.length - 1} onclick={() => (night = nights[index + 1]!)}>
          ← frühere
        </button>
        <button class="knopf" disabled={index <= 0} onclick={() => (night = nights[index - 1]!)}>spätere →</button>
        <button class="knopf" onclick={onclose} aria-label="Schließen">✕</button>
      </div>
    </header>

    {#if chart}
      <p class="fakten zahl">
        <span title="Beleuchteter Anteil zur mittleren Aufnahmezeit">
          Mond {Math.round(chart.moonIllumination * 100)} % {chart.moonWaxing ? "zunehmend" : "abnehmend"}
        </span>
        {#if darkSpan}<span>Nacht {darkSpan}</span>{:else if chart.twilight}<span>keine astronomische Nacht</span>{/if}
        <span>{frameCount(frames.length)}, {duration(totalSeconds)}</span>
      </p>
      {#if chart.siteCorrected > 0}
        <p class="erklaerung">
          {chart.siteCorrected === 1 ? "Bei 1 Aufnahme steht" : `Bei ${integer(chart.siteCorrected)} Aufnahmen steht`} ein offensichtlich
          falscher Ort im Dateikopf. Gerechnet ist mit dem Ort der übrigen Aufnahmen dieser Nacht.
        </p>
      {/if}

      {#if chart.curve.length}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <svg viewBox={`0 0 ${W} ${H}`} class="kurve" onpointermove={move} onpointerleave={() => (hover = null)}>
          {#each bands as band (band.from)}
            <rect x={x(band.from)} y={TOP} width={x(band.to) - x(band.from)} height={plotH} fill={BANDS[band.kind]}>
              <title>{DARKNESS_TEXT[band.kind]}</title>
            </rect>
          {/each}
          {#each [0, 30, 60, 90] as alt (alt)}
            <line x1={LEFT} x2={W - RIGHT} y1={y(alt)} y2={y(alt)} class:horizont={alt === 0} class="gitter" />
            <text x={LEFT - 8} y={y(alt) + 4} class="achse" text-anchor="end">{alt}°</text>
          {/each}
          {#each hours as hour (hour)}
            <line x1={x(hour)} x2={x(hour)} y1={TOP} y2={TOP + plotH} class="stunde" />
            <text x={x(hour)} y={H - 8} class="achse" text-anchor="middle">{new Date(hour).getHours()} Uhr</text>
          {/each}

          <path d={line(chart.curve, (p) => p.moonAltitude)} class="mond" />
          <path d={line(chart.curve, (p) => p.targetAltitude)} class="ziel" />
          {#each frames as { frame, key, entry } (key)}
            <rect
              x={x(frame.startMs)}
              y={H - BOTTOM + 6}
              width={Math.max(1, x(frame.startMs + frame.seconds * 1000) - x(frame.startMs))}
              height="8"
              fill={entry?.flags.length ? "var(--rot)" : filterColor(frame.filter)}
            />
          {/each}

          {#if hoverPoint}
            <line x1={x(hoverPoint.unixMs)} x2={x(hoverPoint.unixMs)} y1={TOP} y2={TOP + plotH} class="zeiger" />
            <circle cx={x(hoverPoint.unixMs)} cy={y(hoverPoint.targetAltitude)} r="3.5" class="punkt-ziel" />
            <circle cx={x(hoverPoint.unixMs)} cy={y(hoverPoint.moonAltitude)} r="3" class="punkt-mond" />
          {/if}
        </svg>
        <div class="legende">
          <span><i class="ziel"></i>{target}</span>
          <span><i class="mond"></i>Mond</span>
          <span><i class="band"></i>Dämmerung, je dunkler, desto tiefer die Sonne</span>
          {#each filters as filter (filter)}
            <span><i class="balken" style:background={filterColor(filter)}></i>Aufnahmen ({filterShort(filter)})</span>
          {/each}
          {#if flagged.length}
            <span><i class="balken" style:background="var(--rot)"></i>auffällig</span>
          {/if}
          {#if hoverPoint}
            <span class="zahl wert">
              {time(hoverPoint.unixMs)} · {target} {degrees(hoverPoint.targetAltitude)} · Mond
              {degrees(hoverPoint.moonAltitude)} · Sonne {degrees(hoverPoint.sunAltitude)}
            </span>
          {/if}
        </div>
      {:else}
        <p class="erklaerung">
          Für diese Aufnahmen ist kein Aufnahmeort bekannt, deshalb fehlen Höhen und Dämmerung.
        </p>
      {/if}

      {#if series.length}
        <h3>Einzelbilder dieser Nacht</h3>
        {#each series as entry (entry.label)}
          <div class="mini">
            <p class="etikett">{entry.label}</p>
            <svg viewBox={`0 0 ${W} ${MINI_H}`}>
              <line x1={LEFT} x2={W - RIGHT} y1={MINI_H - 6} y2={MINI_H - 6} class="gitter" />
              <text x={LEFT - 8} y="14" class="achse" text-anchor="end">{axisValue(entry.max)}</text>
              <text x={LEFT - 8} y={MINI_H - 4} class="achse" text-anchor="end">{axisValue(entry.min)}</text>
              {#each entry.points as point, i (i)}
                <circle cx={point.cx} cy={point.cy} r={point.odd ? 2.6 : 1.8} class:auffaellig={point.odd} class="messung">
                  <title>{Math.round(point.v * 100) / 100}{entry.unit}</title>
                </circle>
              {/each}
            </svg>
          </div>
        {/each}
        <svg viewBox={`0 0 ${W} 18`} class="zeitachse">
          {#each miniTicks as tick (tick)}
            <text x={xm(tick)} y="13" class="achse" text-anchor="middle">{time(tick)}</text>
          {/each}
        </svg>
      {:else if frames.length}
        <p class="erklaerung">
          Die Einzelbilder dieser Nacht sind noch nicht gemessen. „Einzelbilder prüfen“ auf der Projektseite misst
          Schärfe, Sterne, Himmelshelligkeit und Spuren.
        </p>
      {/if}

      {#if flagged.length}
        <h3>
          Auffällig: {flagged.length} von {measured.length}
          {#if undecided > 0}
            <button class="knopf haupt klein" onclick={() => app.openReview(projectId, { night })}>
              Durchsehen ({integer(undecided)})
            </button>
          {/if}
          <button class="knopf klein" onclick={copyFlagged} title="Dateinamen, etwa zum Aussortieren in Siril">
            Liste kopieren
          </button>
        </h3>
        <ul class="liste zahl">
          {#each flagged as { frame, key, entry } (key)}
            <li>
              <span>{time(frame.startMs)}</span>
              <span class="datei">{frame.fileName}</span>
              <span>
                {#each entry?.flags ?? [] as flag (flag)}<em title={FLAG_HINTS[flag]}>{FLAG_LABELS[flag]}</em>{/each}
              </span>
              <span class="leise">{filterShort(frame.filter)}</span>
            </li>
          {/each}
        </ul>
      {/if}
    {:else}
      <p class="erklaerung">Wird berechnet …</p>
    {/if}
  </div>
</div>

<style>
  .hintergrund {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: grid;
    place-items: center;
    background: rgb(8 10 17 / 72%);
  }

  .dialog {
    width: min(1000px, calc(100vw - 48px));
    max-height: calc(100vh - 60px);
    overflow-y: auto;
    padding: 24px 30px 26px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche-hell);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
  }

  header {
    display: flex;
    justify-content: space-between;
    align-items: start;
    gap: 16px;
  }

  h2 {
    margin-top: 4px;
    font: 400 30px/1.15 var(--serif);
  }

  h3 {
    display: flex;
    align-items: center;
    gap: 14px;
    margin: 22px 0 8px;
    font: 400 18px/1.2 var(--serif);
  }

  .blaettern {
    display: flex;
    gap: 8px;
  }

  .fakten {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 26px;
    margin: 14px 0 12px;
    color: var(--grau);
  }

  .kurve {
    display: block;
    width: 100%;
    border-radius: 4px;
    touch-action: none;
  }

  .gitter {
    stroke: rgb(236 230 218 / 10%);
    stroke-width: 1;
  }

  .gitter.horizont {
    stroke: var(--linie-hell);
    stroke-width: 1.5;
  }

  .stunde {
    stroke: rgb(236 230 218 / 5%);
  }

  .achse {
    fill: var(--grau);
    font: 11px var(--sans);
  }

  path {
    fill: none;
    stroke-linejoin: round;
  }

  path.ziel {
    stroke: var(--gold);
    stroke-width: 2.2;
  }

  path.mond {
    stroke: #8fa6c4;
    stroke-width: 1.6;
    stroke-dasharray: 5 4;
  }

  .zeiger {
    stroke: rgb(236 230 218 / 35%);
  }

  .punkt-ziel {
    fill: var(--gold);
  }

  .punkt-mond {
    fill: #8fa6c4;
  }

  .legende {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 20px;
    margin-top: 8px;
    color: var(--grau);
    font-size: 12px;
  }

  .legende i {
    display: inline-block;
    width: 18px;
    height: 3px;
    margin-right: 7px;
    vertical-align: middle;
  }

  .legende i.ziel {
    background: var(--gold);
  }

  .legende i.mond {
    background: repeating-linear-gradient(to right, #8fa6c4 0 5px, transparent 5px 9px);
  }

  .legende i.band {
    height: 10px;
    background: linear-gradient(to right, #2a3448, #07090f);
  }

  .legende i.balken {
    height: 8px;
  }

  .legende .wert {
    margin-left: auto;
    color: var(--creme);
  }

  .mini {
    display: grid;
    grid-template-columns: 1fr;
  }

  .mini p {
    margin: 6px 0 0 40px;
  }

  .mini svg {
    display: block;
    width: 100%;
  }

  .messung {
    fill: var(--gold-matt);
  }

  .zeitachse {
    display: block;
    width: 100%;
  }

  .messung.auffaellig {
    fill: var(--rot);
  }

  .erklaerung {
    margin: 12px 0;
    color: var(--grau);
    font-size: 13px;
  }

  .klein {
    height: 28px;
    font: 13px var(--sans);
  }

  .liste {
    max-height: 240px;
    overflow-y: auto;
    font-size: 12.5px;
    user-select: text;
  }

  .liste li {
    display: grid;
    grid-template-columns: 52px minmax(0, 1fr) auto 80px;
    gap: 14px;
    padding: 5px 0;
    border-top: 1px solid var(--linie);
  }

  .datei {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  em {
    margin-left: 6px;
    padding: 1px 7px;
    border-radius: 9px;
    background: rgb(224 138 115 / 14%);
    color: var(--rot);
    font-style: normal;
  }

  .leise {
    color: var(--grau);
    text-align: right;
  }
</style>
