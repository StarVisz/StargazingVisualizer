<script lang="ts">
  // Ein Feld für beides: Ortsname mit Vorschlägen (aus der eingebauten Liste, ohne Internet) oder Koordinaten.
  import { tick } from "svelte";
  import { addPlace, addTown, searchTowns } from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { parseCoordinates, type TownHit } from "../lib/karte/karte.svelte";

  interface Props {
    /** Legt den Standort über `create` an. `town` ist der gewählte Ort, `null` bei Koordinaten. `true`: hat geklappt. */
    onadd: (create: () => Promise<number>, town: TownHit | null) => Promise<boolean>;
  }

  let { onadd }: Props = $props();

  const uid = $props.id();
  let text = $state("");
  let hits = $state.raw<TownHit[]>([]);
  /** Eingabe, zu der `hits` gehört. Wer schnell tippt und Enter drückt, soll nicht den Vorschlag von eben bekommen. */
  let answered = $state("");
  let active = $state(0);
  let problem = $state<string | null>(null);
  let busy = $state(false);
  let input: HTMLInputElement;
  let turn = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const position = $derived(parseCoordinates(text));
  /** Zahlen sind Koordinaten, dafür braucht es keine Vorschläge. */
  const isName = $derived(/^\s*\p{L}/u.test(text));

  $effect(() => () => clearTimeout(timer));

  function typed() {
    problem = null;
    clearTimeout(timer);
    if (isName) timer = setTimeout(() => void search(), 150);
    else close();
  }

  function close() {
    turn += 1;
    clearTimeout(timer);
    hits = [];
    answered = "";
  }

  async function search() {
    clearTimeout(timer);
    const mine = ++turn;
    const query = text;
    const found = (await app.attempt(() => searchTowns(query))) ?? [];
    if (mine !== turn) return;
    hits = found;
    answered = query;
    active = 0;
    await tick();
    reveal();
  }

  /** Wer in der Liste nach unten geblättert hat, soll auch danach sehen, was Enter nimmt. */
  function reveal() {
    document.getElementById(`${uid}-${active}`)?.scrollIntoView({ block: "nearest" });
  }

  async function add(create: () => Promise<number>, town: TownHit | null): Promise<boolean> {
    if (busy) return false;
    busy = true;
    close();
    const done = await onadd(create, town);
    busy = false;
    if (done) text = "";
    return done;
  }

  const pick = (town: TownHit) => add(() => addTown(town.id), town);

  async function enter() {
    if (position || !isName) return void submit();
    if (answered !== text) await search();
    const town = hits[active];
    if (town) await pick(town);
    else await submit();
  }

  /** `true`: Das Feld ist leer oder der Standort angelegt. Von selbst wählt es keinen Ort aus, „Neustadt“ gibt es oft. */
  export async function submit(): Promise<boolean> {
    if (!text.trim()) return true;
    if (position) {
      const { latitude, longitude } = position;
      return add(() => addPlace(latitude, longitude, null), null);
    }
    if (isName && answered !== text) await search();
    input.focus();
    problem = hits.length
      ? "Wähl deinen Ort aus der Liste."
      : isName
        ? "Diesen Ort kennt die App nicht. Nimm den nächstgrößeren oder Koordinaten wie 50.123, 10.456."
        : "So nicht lesbar. Beispiel: 50.123, 10.456 (erst Breite, dann Länge)";
    return false;
  }

  function key(event: KeyboardEvent) {
    if (event.key === "Enter") void enter();
    else if (event.key === "Escape" && hits.length) {
      event.stopPropagation();
      close();
    } else if ((event.key === "ArrowDown" || event.key === "ArrowUp") && hits.length) {
      event.preventDefault();
      active = (active + (event.key === "ArrowDown" ? 1 : hits.length - 1)) % hits.length;
      void tick().then(reveal);
    }
  }
</script>

<div class="ortseingabe">
  <input
    bind:this={input}
    class="feld"
    class:falsch={problem}
    disabled={busy}
    placeholder="Fulda oder 50.123, 10.456"
    aria-label="Ort oder Breite und Länge"
    role="combobox"
    aria-expanded={hits.length > 0}
    aria-controls="{uid}-orte"
    aria-activedescendant={hits.length ? `${uid}-${active}` : undefined}
    autocomplete="off"
    spellcheck="false"
    bind:value={text}
    oninput={typed}
    onkeydown={key}
    onblur={close}
  />
  {#if hits.length}
    <ul id="{uid}-orte" role="listbox" aria-label="Gefundene Orte">
      {#each hits as town, at (town.id)}
        <!-- Beim Drücken statt beim Loslassen: Sonst nähme `onblur` die Liste vorher weg. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li
          id="{uid}-{at}"
          role="option"
          aria-selected={at === active}
          class:an={at === active}
          onpointermove={(event) => {
            // Nur wer die Maus bewegt, wählt damit. Klappt die Liste unter dem ruhenden Zeiger auf, gilt weiter der erste Treffer.
            if (event.movementX || event.movementY) active = at;
          }}
          onpointerdown={(event) => {
            event.preventDefault();
            if (event.button === 0) void pick(town);
          }}
        >
          {town.name}
          <small>{[town.region, town.country].filter(Boolean).join(", ")}</small>
        </li>
      {/each}
    </ul>
  {/if}
  {#if problem}<p class="rot">{problem}</p>
  {:else if position}<button class="knopf" disabled={busy} onclick={() => void submit()}>Hier anlegen</button>{/if}
</div>

<style>
  .ortseingabe {
    position: relative;
    width: 100%;
    max-width: 320px;
  }

  .feld {
    width: 100%;
  }

  .falsch {
    border-color: var(--rot);
  }

  ul {
    position: absolute;
    z-index: 5;
    top: 38px;
    left: 0;
    min-width: 100%;
    width: max-content;
    max-width: 420px;
    max-height: 330px;
    overflow-y: auto;
    margin: 0;
    padding: 4px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    background: var(--flaeche);
    box-shadow: 0 12px 30px rgb(0 0 0 / 55%);
    list-style: none;
  }

  li {
    padding: 6px 10px;
    border-radius: 4px;
    cursor: pointer;
  }

  li.an {
    background: rgb(210 174 109 / 14%);
    color: var(--gold);
  }

  small {
    display: block;
    color: var(--grau);
    font-size: 12px;
  }

  .rot {
    margin-top: 8px;
    color: var(--rot);
    font-size: 12.5px;
  }

  .knopf {
    margin-top: 10px;
  }
</style>
