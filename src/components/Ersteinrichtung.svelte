<script lang="ts">
  // Erster Start: Was die App nicht selbst wissen kann, fragt sie hier einmal ab. Alles steht später in den Einstellungen.
  import { open } from "@tauri-apps/plugin-dialog";
  import { addPlace, getRoots, setRoots } from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { parseCoordinates } from "../lib/karte/karte.svelte";
  import { plan } from "../lib/planung/planung.svelte";
  import { guide } from "../lib/rundgang/rundgang.svelte";
  import { scopes } from "../lib/teleskope.svelte";
  import type { RootRole, RootStatus } from "../lib/types";
  import Teleskope from "./einstellungen/Teleskope.svelte";
  import Wetter from "./einstellungen/Wetter.svelte";

  const STEPS = ["Willkommen", "Teleskop", "Ordner", "Standort", "Wetter", "Fertig"] as const;
  let index = $state(0);
  let roots = $state.raw<RootStatus[]>([]);
  let typed = $state("");
  let placed = $state(false);
  let wrong = $state(false);
  let dialog: HTMLDivElement;

  const step = $derived(STEPS[index]!);
  const library = $derived(roots.filter((root) => root.role === "library"));
  const archive = $derived(roots.filter((root) => root.role === "archive"));
  /** DWARF-Teleskope schreiben den Ort nicht in ihre Aufnahmen. */
  const needsPlace = $derived(scopes.chosen && scopes.own.every((one) => one.maker === "dwarflab"));

  $effect(() => {
    void app.attempt(getRoots).then((found) => (roots = found ?? roots));
  });

  $effect(() => {
    void index;
    dialog.querySelector<HTMLButtonElement>(".weiter")?.focus({ preventScroll: true });
  });

  async function add(role: RootRole) {
    const path = await open({ directory: true, title: role === "library" ? "Ordner mit Projekten wählen" : "Archivordner wählen" });
    if (!path) return;
    await save([...roots, { path, role }]);
  }

  async function save(next: { path: string; role: RootRole }[]) {
    await app.attempt(() => setRoots(next.map(({ path, role }) => ({ path, role }))));
    roots = (await app.attempt(getRoots)) ?? roots;
  }

  let busy = false;

  /** Ein Doppelklick soll keinen Schritt überspringen: Der Knopf bleibt stehen, nur seine Beschriftung wechselt. */
  async function next(event?: MouseEvent) {
    if (busy || (event && event.detail > 1)) return;
    busy = true;
    await advance();
    busy = false;
  }

  /** Dahinter liegt schon die App. Mit der Tabulatortaste darf man nicht unbemerkt hineingeraten. */
  function trap(event: KeyboardEvent) {
    if (event.key !== "Tab") return;
    const all = [...dialog.querySelectorAll<HTMLElement>("button:not(:disabled), input:not(:disabled)")];
    const at = all.indexOf(document.activeElement as HTMLElement);
    const last = event.shiftKey ? 0 : all.length - 1;
    if (at !== -1 && at !== last) return;
    event.preventDefault();
    all[event.shiftKey ? all.length - 1 : 0]?.focus();
  }

  async function advance() {
    if (step === "Standort" && typed.trim() && !placed) {
      const position = parseCoordinates(typed);
      wrong = position === null;
      if (!position) return;
      if ((await app.attempt(() => addPlace(position.latitude, position.longitude, null))) === undefined) return;
      placed = true;
    }
    index += 1;
  }

  function finish(tour: boolean) {
    // Erst jetzt einlesen: Vorher standen die Ordner noch nicht fest.
    if (roots.length) void app.scan();
    void plan.load();
    guide.finishSetup(tour);
  }
</script>

<svelte:window onkeydown={trap} />

<div class="decke">
  <div class="einrichtung" role="dialog" aria-modal="true" aria-labelledby="einrichtung-titel" bind:this={dialog}>
    <ol>
      {#each STEPS as name, at (name)}<li class:an={at === index} class:fertig={at < index}>{name}</li>{/each}
    </ol>

    <div class="inhalt">
      {#if step === "Willkommen"}
        <h1 id="einrichtung-titel">Willkommen bei Stargazing</h1>
        <p>Diese App ordnet deine Astrofotos: als Bibliothek mit Belichtungszeiten, an ihrer echten Stelle am Himmel und mit Vorschlägen für die nächste klare Nacht.</p>
        <p>Ein paar Dinge kann sie nicht erraten. Die fragt sie jetzt kurz ab, danach zeigt sie dir in einer Minute, wo alles steht.</p>
        <ul>
          <li>Deine Fotos bleiben, wie sie sind. Die App ändert sie nie.</li>
          <li>Alles bleibt auf deinem PC. Bilder und Aufnahmeorte lädt sie nirgends hoch.</li>
          <li>Jede Angabe lässt sich später in den Einstellungen ändern.</li>
        </ul>
      {:else if step === "Teleskop"}
        <h1 id="einrichtung-titel">Womit fotografierst du?</h1>
        <p class="grau">Wähl alle Teleskope aus, die du hast. Danach richten sich das Bildfeld in der Planung und der Rahmen im Himmel.</p>
        <Teleskope />
      {:else if step === "Ordner"}
        <h1 id="einrichtung-titel">Wo liegen deine Aufnahmen?</h1>
        <p>Gib den Ordner an, der für jedes Objekt einen Unterordner enthält. Er darf auch noch leer sein, dann legt die App neue Aufnahmen vom Teleskop dort ab.</p>
        <pre aria-label="Beispiel">Astrobilder
├─ Rosettennebel_NGC2244
│   ├─ lights        die Einzelaufnahmen
│   └─ final_Rosette.jpg
└─ Andromedagalaxie_M31</pre>
        {#each [["library", "Projektordner", library], ["archive", "Archiv auf einer anderen Platte, nur falls du eines hast", archive]] as const as [role, label, list] (role)}
          <p class="etikett">{label}</p>
          {#each list as root (root.id)}
            <p class="pfad">
              {root.path}
              <button onclick={() => void save(roots.filter((other) => other.id !== root.id))}>Entfernen</button>
            </p>
          {/each}
          <button class="knopf" class:haupt={role === "library" && !library.length} onclick={() => void add(role)}>
            {list.length ? "Weiteren Ordner wählen" : "Ordner wählen"}
          </button>
        {/each}
      {:else if step === "Standort"}
        <h1 id="einrichtung-titel">Von wo fotografierst du?</h1>
        <p>
          {#if needsPlace}
            DWARF-Teleskope speichern den Aufnahmeort nicht. Damit die Planung rechnen kann, gib ihn hier an.
          {:else}
            Das Seestar speichert den Ort in jeder Aufnahme, die App übernimmt ihn dann von selbst. Hast du noch keine Aufnahmen, gib ihn hier an.
          {/if}
        </p>
        <p class="grau">In Google Maps oder OpenStreetMap findest du die Koordinaten mit einem Rechtsklick auf die Stelle. Sie bleiben auf deinem PC.</p>
        <input
          class="feld"
          class:falsch={wrong}
          disabled={placed}
          placeholder="50,123 10,456"
          aria-label="Breite und Länge"
          bind:value={typed}
          oninput={() => (wrong = false)}
          onkeydown={(event) => event.key === "Enter" && void next()}
        />
        {#if wrong}<p class="rot">So nicht lesbar. Beispiel: 50,123 10,456 (erst Breite, dann Länge)</p>{/if}
        {#if placed}<p class="gold">Standort angelegt. Einen Namen gibst du ihm in den Einstellungen.</p>{/if}
      {:else if step === "Wetter"}
        <h1 id="einrichtung-titel">Soll die Planung klare Nächte zeigen?</h1>
        <Wetter />
      {:else}
        <h1 id="einrichtung-titel">Das war’s</h1>
        {#if roots.length}
          <p>Die App liest jetzt deine Ordner ein. Beim ersten Mal kann das einige Minuten dauern, du siehst den Stand oben rechts.</p>
        {:else}
          <p>Ohne Ordner bleibt die Bibliothek leer. Du kannst ihn jederzeit in den Einstellungen nachtragen.</p>
        {/if}
        <p class="grau">
          Im Hintergrund lädt sie außerdem einmalig die Objektkataloge (380 MB). Bis sie da sind, fehlen Namen und Vorschläge.
        </p>
        <p>Der Rundgang führt dich in sieben Schritten durch das Menü.</p>
      {/if}
    </div>

    <div class="fuss">
      {#if index > 0}<button class="knopf" onclick={() => (index -= 1)}>Zurück</button>{/if}
      {#if step === "Fertig"}
        <button class="knopf" onclick={() => finish(false)}>Ohne Rundgang loslegen</button>
        <button class="knopf voll weiter" onclick={() => finish(true)}>Rundgang starten</button>
      {:else}
        {#if step === "Willkommen"}<button class="still" onclick={() => finish(false)}>Überspringen</button>{/if}
        <button class="knopf voll weiter" onclick={(event) => void next(event)}>{step === "Willkommen" ? "Los geht’s" : "Weiter"}</button>
      {/if}
    </div>
  </div>
</div>

<style>
  .decke {
    position: fixed;
    z-index: 50;
    inset: 0;
    display: grid;
    place-items: center;
    background: rgb(4 5 9 / 82%);
  }

  .einrichtung {
    display: flex;
    flex-direction: column;
    width: min(860px, calc(100vw - 60px));
    height: min(690px, calc(100vh - 50px));
    border: 1px solid var(--linie-hell);
    border-radius: 12px;
    background: var(--nacht);
    box-shadow: 0 30px 90px rgb(0 0 0 / 70%);
  }

  ol {
    display: flex;
    flex: none;
    gap: 8px;
    margin: 0;
    padding: 20px 34px 0;
    list-style: none;
  }

  ol li {
    flex: 1;
    padding-top: 8px;
    border-top: 2px solid var(--linie);
    color: var(--grau-dunkel);
    font-size: 12px;
  }

  ol li.fertig {
    border-color: var(--gold-matt);
    color: var(--grau);
  }

  ol li.an {
    border-color: var(--gold);
    color: var(--creme);
  }

  .inhalt {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 28px 34px 20px;
  }

  h1 {
    margin-bottom: 12px;
    font: 400 28px/1.2 var(--serif);
  }

  .inhalt > p {
    max-width: 660px;
    margin-bottom: 12px;
  }

  .inhalt > .etikett {
    margin: 18px 0 8px;
  }

  .inhalt ul {
    margin-top: 18px;
  }

  .inhalt ul li {
    position: relative;
    margin-bottom: 9px;
    padding-left: 20px;
  }

  .inhalt ul li::before {
    content: "";
    position: absolute;
    left: 2px;
    top: 8px;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--gold);
  }

  pre {
    margin: 14px 0 0;
    padding: 14px 18px;
    border-radius: 6px;
    background: var(--flaeche);
    color: var(--grau);
    font: 12.5px/1.6 var(--mono);
  }

  .pfad {
    display: flex;
    gap: 16px;
  }

  .pfad button {
    color: var(--grau);
  }

  .pfad button:hover {
    color: var(--rot);
  }

  .feld {
    width: 280px;
  }

  .falsch {
    border-color: var(--rot);
  }

  .grau {
    color: var(--grau);
  }

  .gold {
    color: var(--gold);
  }

  .rot {
    margin-top: 8px;
    color: var(--rot);
    font-size: 13px;
  }

  .fuss {
    display: flex;
    flex: none;
    justify-content: flex-end;
    gap: 12px;
    padding: 16px 34px 22px;
    border-top: 1px solid var(--linie);
  }

  .still {
    margin-right: auto;
    color: var(--grau);
  }

  .still:hover {
    color: var(--creme);
  }
</style>
