<script lang="ts">
  // Bildausschnitt fürs Teleskop: Felder, Drehung und die Werte zum Abtippen. Verschoben und gedreht wird der
  // Rahmen mit der Maus im Himmel (Sky.svelte), hier stehen die Zahlen dazu.
  import { planSaveWish, planUpdateWish } from "../../lib/api";
  import { app, type Framing } from "../../lib/app.svelte";
  import { plan } from "../../lib/planung/planung.svelte";
  import { scopes } from "../../lib/teleskope.svelte";
  import { formatDec, formatRa, panels, parsePosition, planSize, type FramePlan } from "../../lib/planung/rahmen";

  interface Props {
    framing: Framing;
    /** Holt den Himmel zur Mitte des Ausschnitts zurück */
    oncenter: () => void;
  }

  let { framing, oncenter }: Props = $props();

  const MAX = 4;
  const frame = $derived(framing.plan);
  const scope = $derived(scopes.ofPlan(frame));
  /** Eigene Teleskope, dazu das des Ausschnitts, falls der Nutzer es nicht mehr hat */
  const choices = $derived(scopes.own.some((one) => one.id === scope.id) ? scopes.own : [...scopes.own, scope]);
  const list = $derived(panels(frame, scope.field));
  const size = $derived(planSize(frame, scope.field));
  /**
   * Ein einzelner Rahmen sieht nach einer halben Drehung gleich aus, da genügt −90 bis 90. Beim Mosaik bestimmt die
   * Drehung auch, welches Feld die Nummer 1 trägt.
   */
  const range = $derived(list.length > 1 ? 180 : 90);
  const turn = $derived.by(() => {
    const folded = ((((frame.rotation + range) % (2 * range)) + 2 * range) % (2 * range)) - range;
    return Math.round((folded === -range ? range : folded) * 10) / 10;
  });
  const degrees = (value: number) => value.toLocaleString("de-DE", { minimumFractionDigits: 1, maximumFractionDigits: 1 });

  let wrong = $state(false);

  const change = (changes: Partial<FramePlan>) => (app.framing = { ...framing, plan: { ...frame, ...changes } });

  function typed(text: string) {
    const position = parsePosition(text);
    wrong = position === null;
    if (!position) return;
    change({ center: position });
    oncenter();
  }

  async function save() {
    const started = framing;
    const title = started.title.trim() || "Eigene Stelle";
    const known = framing.wishId === null ? undefined : plan.wishes.find((wish) => wish.id === framing.wishId);
    const id = await app.attempt(async () => {
      if (known) {
        // Eine eigene Stelle ist ihr Ausschnitt: Verschiebt er sich, wandert sie mit.
        const own = known.objectId ? {} : { title, ra: frame.center[0], dec: frame.center[1] };
        await planUpdateWish({ ...known, ...own, frame });
        return known.id;
      }
      return planSaveWish({
        objectId: framing.objectId,
        title,
        code: framing.code,
        ra: frame.center[0],
        dec: frame.center[1],
        note: null,
        frame,
      });
    });
    if (id === undefined) return;
    // Inzwischen kann weitergeschoben oder ein anderes Ziel geöffnet worden sein.
    const now = app.framing;
    if (now && now.objectId === started.objectId && now.wishId === started.wishId) app.framing = { ...now, title, wishId: id };
    await plan.reloadWishes();
    app.say(`${title} steht mit Ausschnitt auf der Merkliste.`, "info");
  }

  async function copy() {
    const text = list
      .map((panel, index) => `${list.length > 1 ? `${framing.title} ${index + 1}` : framing.title}\t${formatRa(panel.center[0])}\t${formatDec(panel.center[1])}`)
      .join("\n");
    if ((await app.attempt(() => navigator.clipboard.writeText(text).then(() => true))) === true) {
      app.say(list.length > 1 ? `Werte von ${list.length} Feldern kopiert.` : "Werte kopiert.", "info");
    }
  }
</script>

<aside>
  <button class="schliessen" aria-label="Ausschnitt schließen" onclick={() => (app.framing = null)}>×</button>
  <p class="etikett">Ausschnitt für {scope.name}</p>
  {#if framing.objectId}
    <h2>{framing.title}</h2>
  {:else}
    <input
      class="feld titel"
      maxlength="120"
      aria-label="Name des Ausschnitts"
      value={framing.title}
      oninput={(event) => (app.framing = { ...framing, title: event.currentTarget.value })}
    />
  {/if}

  <div class="einstellungen">
    {#if choices.length > 1}
      <div class="zeile">
        <label for="teleskop">Teleskop</label>
        <select id="teleskop" class="feld" value={scope.id} onchange={(event) => change({ scope: event.currentTarget.value })}>
          {#each choices as one (one.id)}<option value={one.id}>{one.name}</option>{/each}
        </select>
      </div>
    {/if}
    <div class="zeile">
      <span>Felder quer</span>
      <span class="stufen zahl">
        <button class="knopf" aria-label="Weniger Felder quer" disabled={frame.columns <= 1} onclick={() => change({ columns: frame.columns - 1 })}>−</button>
        {frame.columns}
        <button class="knopf" aria-label="Mehr Felder quer" disabled={frame.columns >= MAX} onclick={() => change({ columns: frame.columns + 1 })}>+</button>
      </span>
    </div>
    <div class="zeile">
      <span>Felder hoch</span>
      <span class="stufen zahl">
        <button class="knopf" aria-label="Weniger Felder hoch" disabled={frame.rows <= 1} onclick={() => change({ rows: frame.rows - 1 })}>−</button>
        {frame.rows}
        <button class="knopf" aria-label="Mehr Felder hoch" disabled={frame.rows >= MAX} onclick={() => change({ rows: frame.rows + 1 })}>+</button>
      </span>
    </div>
    <div class="zeile">
      <label for="drehung">Drehung</label>
      <input id="drehung" type="range" min={-range} max={range} step="1" value={turn} oninput={(event) => change({ rotation: (Number(event.currentTarget.value) + 360) % 360 })} />
      <button class="zahl drehwert" title="Auf 0° zurück" onclick={() => change({ rotation: 0 })}>
        {Math.abs(turn) < 0.05 ? "0°" : `${degrees(Math.abs(turn))}° ${turn > 0 ? "nach Osten" : "nach Westen"}`}
      </button>
    </div>
    {#if list.length > 1}
      <div class="zeile">
        <label for="ueberlappung">Überlappung</label>
        <select id="ueberlappung" class="feld" value={Math.round(frame.overlap * 100)} onchange={(event) => change({ overlap: Number(event.currentTarget.value) / 100 })}>
          {#each [...new Set([10, 15, 20, 30, Math.round(frame.overlap * 100)])].toSorted((a, b) => a - b) as percent (percent)}
            <option value={percent}>{percent} %</option>
          {/each}
        </select>
      </div>
    {/if}
    <p class="grau klein">Zusammen {degrees(size[0])}° × {degrees(size[1])}°. Rahmen mit der Maus verschieben, am Griff drehen.</p>
  </div>

  <div class="werte">
    <p class="etikett">In der {scope.app} eintragen</p>
    <ol>
      {#each list as panel, index (index)}
        <li>
          {#if list.length > 1}<span class="nummer">{index + 1}</span>{/if}
          <span class="zahl">{formatRa(panel.center[0])}<br />{formatDec(panel.center[1])}</span>
        </li>
      {/each}
    </ol>
    {#if list.length > 1}<p class="grau klein">Jedes Feld ist in der {scope.app} ein eigenes Ziel. Zusammengesetzt wird das Mosaik später in Siril.</p>{/if}
  </div>

  <label class="mitte">
    <span class="grau klein">Mitte selbst eingeben</span>
    <input
      class="feld"
      class:falsch={wrong}
      placeholder="20h 58m 47s +44° 19′ 48″"
      onkeydown={(event) => event.key === "Enter" && typed(event.currentTarget.value)}
      oninput={() => (wrong = false)}
    />
    {#if wrong}<span class="klein rot">So nicht lesbar. Beispiel: 20 58 47 +44 19 48</span>{/if}
  </label>

  <div class="knoepfe">
    <button class="knopf haupt" onclick={() => void save()}>Plan merken</button>
    <button class="knopf" onclick={() => void copy()}>Werte kopieren</button>
    <button class="knopf" onclick={oncenter}>Zur Mitte</button>
  </div>
</aside>

<style>
  aside {
    position: absolute;
    inset: 0 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 18px;
    width: 360px;
    padding: 22px 24px;
    overflow-y: auto;
    border-left: 1px solid var(--linie);
    background: rgb(14 17 25 / 96%);
  }

  .schliessen {
    position: absolute;
    top: 14px;
    right: 18px;
    color: var(--grau);
    font-size: 22px;
    line-height: 1;
  }

  .schliessen:hover {
    color: var(--creme);
  }

  h2 {
    margin-top: -12px;
    font: 400 25px/1.2 var(--serif);
  }

  .titel {
    margin-top: -8px;
    font: 400 18px/1 var(--serif);
  }

  .grau {
    color: var(--grau);
  }

  .klein {
    font-size: 12.5px;
  }

  .rot {
    color: var(--rot);
  }

  .einstellungen {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
  }

  .zeile {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 30px;
  }

  .stufen {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .stufen .knopf {
    width: 30px;
    height: 30px;
    justify-content: center;
    padding: 0;
  }

  input[type="range"] {
    flex: 1;
    width: 0;
    min-width: 0;
    accent-color: var(--gold);
  }

  .drehwert {
    flex: none;
    width: 128px;
    text-align: right;
  }

  .drehwert:hover {
    color: var(--gold);
  }

  .werte {
    padding-top: 16px;
    border-top: 1px solid var(--linie);
  }

  ol {
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: grid;
    grid-template-columns: auto 1fr;
    align-items: baseline;
    gap: 12px;
    padding: 8px 0;
    font: 400 24px/1.3 var(--serif);
    user-select: text;
  }

  li + li {
    border-top: 1px solid #1c1c20;
  }

  .nummer {
    width: 20px;
    color: var(--gold);
    font-size: 18px;
  }

  .mitte {
    display: grid;
    gap: 5px;
  }

  .falsch {
    border-color: var(--rot);
  }

  .knoepfe {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    margin-top: auto;
  }
</style>
