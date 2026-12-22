<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { addPlace, movePlace, placePositions, planDefaultPlace, planPlace, planSavePlace, removePlace } from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import { bytes, frameCount, integer } from "../../lib/format";
  import { map, type PlacePosition, type TownHit } from "../../lib/karte/karte.svelte";
  import { privacy } from "../../lib/orte.svelte";
  import { DIRECTION_NAMES } from "../../lib/planung/nacht";
  import { PlaceWriter } from "../../lib/planung/ortsschreiber";
  import { plan, placeName } from "../../lib/planung/planung.svelte";
  import type { DirectionChoice, PlaceCard, PlaceDetail, PlaceSettings } from "../../lib/planung/types";
  import Ortseingabe from "../Ortseingabe.svelte";
  import Sichtfenster from "../planung/Sichtfenster.svelte";
  import Kartenpakete from "./Kartenpakete.svelte";
  import StandortKarte from "./StandortKarte.svelte";

  const NEXT: Record<DirectionChoice, DirectionChoice> = { learned: "free", free: "blocked", blocked: "learned" };

  let chosen = $state<number | null>(null);
  let detail = $state.raw<PlaceDetail | null>(null);
  let turn = 0;
  let positions = $state.raw<PlacePosition[]>([]);
  /** Der nächste Klick auf die Karte setzt einen neuen Standort */
  let placing = $state(false);
  /** Gerade angelegt: Sobald seine Nadel da ist, springt die Karte dorthin. */
  let fresh = $state<number | null>(null);
  let view = $state<StandortKarte | null>(null);

  // Einmal beim Öffnen, nicht als Effekt: Ohne Standort liefert jedes Laden eine neue leere Liste und stieße das nächste an.
  onMount(() => {
    void map.load();
    // In den Einstellungen kann man landen, ohne je in der Planung gewesen zu sein.
    if (!plan.places.length) void plan.load();
  });

  // Die genauen Orte holt nur diese Ansicht, und nur, solange sie nicht verborgen sind.
  $effect(() => {
    void plan.places;
    if (privacy.hidden) {
      positions = [];
      return;
    }
    let current = true;
    void app.attempt(placePositions).then((found) => {
      if (current) positions = found ?? [];
    });
    return () => (current = false);
  });

  const pins = $derived(
    positions.flatMap((position) => {
      const place = plan.places.find((one) => one.id === position.id);
      return place ? [{ ...position, label: placeName(place), manual: place.manual, isDefault: place.isDefault }] : [];
    }),
  );

  $effect(() => {
    if (fresh === null || !view || !pins.some((pin) => pin.id === fresh)) return;
    view.show(fresh);
    fresh = null;
  });

  const known = (wanted: number | null | undefined) => plan.places.find((place) => place.id === wanted)?.id;
  const id = $derived(known(chosen) ?? known(plan.tonight?.place.id) ?? plan.places[0]?.id ?? null);
  /** Karte, die für den gewählten Standort noch fehlt */
  const suggested = $derived.by(() => {
    const wanted = positions.find((one) => one.id === id)?.package;
    return map.status?.packages.find((one) => one.id === wanted && one.state === "missing" && one.bytes !== null) ?? null;
  });

  $effect(() => {
    void plan.places;
    if (id !== null) void load(id);
    else {
      turn += 1;
      detail = null;
    }
  });

  const writer = new PlaceWriter({
    save: (place, settings) => app.attempt(() => planSavePlace(place, settings)),
    move: (place, latitude, longitude) => app.attempt(() => movePlace(place, latitude, longitude)),
  });

  async function load(place: number) {
    const mine = ++turn;
    const result = await app.attempt(() => planPlace(place));
    if (mine === turn && result) detail = withWanted(result);
  }

  /** Zeigt schon, was noch gespeichert wird. */
  function withWanted(view: PlaceDetail): PlaceDetail {
    const settings = writer.pending(view.card.id);
    if (!settings) return view;
    return {
      ...view,
      card: { ...view.card, ...settings },
      directions: view.directions.map((state, index) => ({ ...state, choice: settings.directions[index] ?? state.choice })),
    };
  }

  async function change(card: PlaceCard, changes: Partial<PlaceSettings>) {
    const written = writer.change(card, changes);
    if (detail && writer.current(detail.card.id) === writer.current(card.id)) detail = withWanted(detail);
    if (!(await written)) return;
    const now = writer.current(card.id);
    if (id === now) await load(now);
    await plan.load();
  }

  /**
   * Getippter, noch nicht gespeicherter Name. Beim Ziehen einer Nadel verliert das Feld den Fokus nicht, deshalb reicht
   * `onblur` allein nicht.
   */
  let draft: { card: PlaceCard; text: string } | null = null;

  function commitName() {
    const open = draft;
    draft = null;
    if (!open) return;
    const name = open.text.trim() || null;
    if (name !== open.card.name) void change(open.card, { name });
  }

  onDestroy(commitName);

  function select(place: number) {
    commitName();
    chosen = place;
  }

  async function prefer(card: PlaceCard) {
    commitName();
    const done = await writer.run(() => app.attempt(() => planDefaultPlace(writer.current(card.id)).then(() => true)));
    if (!done) return;
    plan.place = null;
    // Nach dem Wetter fragt erst die Planung, hier in den Einstellungen geht nichts hinaus.
    await plan.load();
  }

  async function place(create: () => Promise<number>): Promise<number | undefined> {
    commitName();
    placing = false;
    const added = await writer.run(() => app.attempt(create));
    if (added === undefined) return undefined;
    writer.added(added);
    chosen = added;
    await plan.load();
    return added;
  }

  async function enter(create: () => Promise<number>, town: TownHit | null): Promise<boolean> {
    const added = await place(create);
    if (added === undefined) return false;
    if (map.info) fresh = added;
    if (town) app.say(`${town.name} ist angelegt.${map.info ? " Zieh die Nadel auf der Karte dorthin, wo du wirklich stehst." : ""}`, "info");
    return true;
  }

  async function move(from: number, latitude: number, longitude: number) {
    commitName();
    const next = await writer.move(from, latitude, longitude);
    if (next !== undefined) {
      if (plan.place !== null) plan.place = writer.current(plan.place);
      chosen = next;
    }
    // Auch nach einem Fehler neu laden: Die Nadel muss zurück an ihren Platz.
    await plan.load();
  }

  async function remove(card: PlaceCard) {
    const sure = await ask("Name und Himmelsrichtungen dieses Standorts gehen verloren. Aufnahmen sind nicht betroffen.", {
      title: `${placeName(card)} löschen?`,
      kind: "warning",
      okLabel: "Löschen",
      cancelLabel: "Zurück",
    });
    if (!sure) return;
    draft = null;
    const gone = await writer.run(async () => {
      const now = writer.current(card.id);
      const done = await app.attempt(() => removePlace(now).then(() => true));
      if (done) writer.removed(now);
      return done ? now : undefined;
    });
    if (gone === undefined) return;
    chosen = null;
    if (plan.place === gone) plan.place = null;
    await plan.load();
  }

  const days = (card: PlaceCard) => (card.nights === 1 ? "1 Nacht" : `${integer(card.nights)} Nächte`);
  const distance = (card: PlaceCard) =>
    `${card.distanceKm.toLocaleString("de-DE", { maximumFractionDigits: card.distanceKm < 10 ? 1 : 0 })} km entfernt`;

  /** Darüber ist nur ein kleiner Fleck nahe am Zenit belegt, das ist noch keine freie Richtung. */
  const HIGH_DEG = 55;
  const isSeen = (index: number) => (detail?.directions[index]?.seenFrom ?? 90) <= HIGH_DEG;

  function directionText(index: number): string {
    const state = detail?.directions[index];
    if (!state) return "";
    if (state.choice === "blocked") return state.seenFrom === null ? "verdeckt" : `sonst verdeckt, frei ab ${Math.round(state.seenFrom)}°`;
    if (state.choice === "free") return "frei, sagst du";
    if (state.seenFrom === null) return "noch nie fotografiert";
    return isSeen(index) ? `frei ab ${Math.round(state.seenFrom)}°` : `nur weit oben, ab ${Math.round(state.seenFrom)}°`;
  }
</script>

<div class="standorte">
  <div class="uebersicht">
    <div class="karten">
      {#each plan.places as place (place.id)}
        <button
          class="karte"
          class:an={place.id === id}
          aria-pressed={place.id === id}
          onclick={() => {
            select(place.id);
            view?.show(place.id);
          }}
        >
          <h3 class:ohne={!place.name}>{privacy.hidden ? placeName(place) : (place.name ?? (place.isDefault ? "Hauptstandort" : "Ohne Namen"))}</h3>
          <p class="grau">
            {place.manual && !place.nights ? "selbst gesetzt" : days(place)}{place.isDefault ? ", voreingestellt" : privacy.hidden ? "" : `, ${distance(place)}`}
          </p>
        </button>
      {:else}
        <p class="grau">
          Noch kein Standort. Sobald du Aufnahmen mit Ortsangabe in der App hast, kommt er von selbst. Du kannst auch gleich einen setzen.
        </p>
      {/each}
      <div class="neu">
        {#if map.info && !privacy.hidden}
          <button class="knopf" class:haupt={placing} onclick={() => (placing = !placing)}>
            {placing ? "Klick auf die Karte …" : "Standort auf der Karte setzen"}
          </button>
        {/if}
        {#if !privacy.hidden}
          <div class="eingabe">
            <span class="grau">{map.info ? "oder tipp einen Ort oder Koordinaten ein" : "Tipp einen Ort oder Koordinaten ein"}</span>
            <Ortseingabe onadd={enter} />
          </div>
        {/if}
      </div>
    </div>

    <div class="kartenplatz" data-tour="karte">
      {#if privacy.hidden}
        <div class="statt">
          <p>Deine Orte sind verborgen.</p>
          <button class="knopf" onclick={() => privacy.set(false)}>Wieder zeigen</button>
        </div>
      {:else if map.info}
        <StandortKarte
          bind:this={view}
          info={map.info}
          {pins}
          selected={id}
          {placing}
          onselect={select}
          onplace={(latitude, longitude) => void place(() => addPlace(latitude, longitude, null))}
          onmove={(place, latitude, longitude) => void move(place, latitude, longitude)}
        />
      {:else if map.status}
        <div class="statt">
          <p>Mit einer Karte siehst du, wo deine Standorte liegen.</p>
          <p class="grau">Wähl unten, welche Gegend du brauchst. Standorte lassen sich auch ohne Karte anlegen.</p>
        </div>
      {/if}
    </div>
  </div>
  {#if !privacy.hidden && map.status}
    {#if suggested}
      <p class="passend">
        Für diese Gegend gibt es eine genaue Karte: {suggested.name}.
        <button class="knopf" onclick={() => suggested && void map.download(suggested.id)}>Laden ({bytes(suggested.bytes ?? 0)})</button>
      </p>
    {/if}
    <Kartenpakete />
  {/if}
  <label class="schalter">
    <input type="checkbox" checked={privacy.hidden} onchange={(event) => privacy.set(event.currentTarget.checked)} />
    <span>Orte verbergen <span class="grau">Blendet die Karte und die Namen deiner Standorte in der ganzen App aus, zum Beispiel für Screenshots.</span></span>
  </label>

  {#if detail}
    {@const card = detail.card}
    <div class="kopf">
      <div>
        <h2>Dein Himmel: {placeName(card)}</h2>
        <p class="grau">
          {#if card.frames}
            Gelernt aus {frameCount(card.frames)}. Jede helle Linie ist eine Aufnahmereihe: Wo schon eine verläuft, ist der Himmel frei (gold).
            Schraffiert heißt, dorthin hast du von hier noch nie fotografiert.
          {:else}
            Von hier gibt es keine Aufnahmen in der App. Bis welche da sind, gilt jede Richtung als unbekannt, außer du klickst sie unten an.
          {/if}
        </p>
      </div>
      <div class="rechts">
        {#if !privacy.hidden}
        <label>
          <span class="grau">Name</span>
          {#key `${card.id} ${card.name}`}
            <input
              class="feld"
              maxlength="60"
              placeholder="Garten, Feldweg …"
              value={card.name ?? ""}
              oninput={(event) => (draft = { card, text: event.currentTarget.value })}
              onblur={commitName}
              onkeydown={(event) => event.key === "Enter" && event.currentTarget.blur()}
            />
          {/key}
        </label>
        {/if}
        {#if !card.isDefault}<button class="knopf" onclick={() => void prefer(card)}>Voreinstellen</button>{/if}
        {#if card.manual}<button class="knopf" onclick={() => void remove(card)}>Löschen</button>{/if}
      </div>
    </div>

    <Sichtfenster {detail} />

    <p class="frage">Weißt du es besser als deine Fotos? Ein Klick auf eine Richtung wechselt zwischen <span class="grau">weiß nicht, frei und verdeckt.</span></p>
    <div class="richtungen">
      {#each detail.directions as state, index (index)}
        <button
          class={["richtung", state.choice]}
          class:gesehen={isSeen(index)}
          onclick={() => void change(card, { directions: card.directions.map((one, at) => (at === index ? NEXT[one] : one)) })}
        >
          {DIRECTION_NAMES[index]}
          <small>{directionText(index)}</small>
        </button>
      {/each}
    </div>
    <label class="schalter">
      <input type="checkbox" checked={card.roof} onchange={(event) => void change(card, { roof: event.currentTarget.checked })} />
      <span>Über mir ist ein Dach oder Balkon <span class="grau">Dann plant die App nur bis zu der Höhe, in der du je Richtung schon fotografiert hast.</span></span>
    </label>
  {/if}
</div>

<style>
  .uebersicht {
    display: grid;
    grid-template-columns: 270px minmax(0, 1fr);
    gap: 18px;
  }

  .karten {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .kartenplatz {
    min-height: 420px;
  }

  .statt {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    height: 100%;
    padding: 30px 60px;
    border: 1px dashed var(--linie-hell);
    border-radius: 8px;
    text-align: center;
  }

  .neu {
    display: flex;
    flex-direction: column;
    align-items: start;
    gap: 10px;
    margin-top: 6px;
  }

  .neu .grau {
    display: block;
    margin-bottom: 4px;
    font-size: 12.5px;
  }

  .eingabe {
    width: 100%;
  }

  .passend {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-top: 14px;
  }

  .karte {
    padding: 12px 16px;
    border: 1px solid var(--linie);
    border-radius: 6px;
    background: var(--flaeche);
    text-align: left;
  }

  .karte:hover {
    border-color: var(--linie-hell);
  }

  .karte.an {
    border-color: var(--gold-matt);
  }

  h3 {
    font: 400 18px/1.3 var(--serif);
  }

  h3.ohne {
    color: var(--grau);
    font-style: italic;
  }

  .karte p {
    font-size: 12.5px;
  }

  h2 {
    font: 400 22px/1.25 var(--serif);
  }

  .grau {
    color: var(--grau);
  }

  .kopf {
    display: flex;
    align-items: end;
    gap: 40px;
    margin: 24px 0 16px;
  }

  .kopf > div:first-child {
    max-width: 820px;
  }

  .rechts {
    display: flex;
    flex: none;
    align-items: center;
    gap: 12px;
    margin-left: auto;
  }

  .rechts label {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .frage {
    margin: 22px 0 12px;
  }

  .richtungen {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    gap: 10px;
  }

  .richtung {
    min-width: 0;
    padding: 10px 12px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    background: var(--flaeche);
    text-align: left;
  }

  .richtung:hover {
    border-color: var(--gold);
  }

  .richtung small {
    display: block;
    color: var(--grau);
    font-size: 12px;
    line-height: 1.35;
  }

  .richtung.gesehen:not(.blocked),
  .richtung.free {
    border-color: var(--gold-matt);
    background: rgb(210 174 109 / 9%);
  }

  .richtung.gesehen:not(.blocked) small,
  .richtung.free small {
    color: var(--gold);
  }

  .richtung.blocked {
    border-style: dashed;
    color: var(--grau);
  }

  .schalter {
    display: flex;
    align-items: start;
    gap: 12px;
    max-width: 860px;
    margin-top: 20px;
    cursor: pointer;
  }

  .schalter input {
    flex: none;
    width: 16px;
    height: 16px;
    margin-top: 3px;
    accent-color: var(--gold);
  }

  .schalter .grau {
    display: block;
    font-size: 13px;
  }

  @media (max-width: 1250px) {
    .richtungen {
      grid-template-columns: repeat(4, 1fr);
    }
  }
</style>
