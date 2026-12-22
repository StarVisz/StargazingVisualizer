<script lang="ts">
  // Eigene Teleskope wählen. Eines ist aktiv: Danach richten sich Bildfeld, Zielbilder und neue Ausschnitte.
  import { fit, scopes, type Scope } from "../../lib/teleskope.svelte";

  const MAKERS: [Scope["maker"], string][] = [
    ["zwo", "ZWO Seestar"],
    ["dwarflab", "DWARFLAB"],
  ];

  const owned = (scope: Scope) => scopes.chosen && scopes.own.includes(scope);
  const active = (scope: Scope) => owned(scope) && scopes.active.id === scope.id;
  /** Alle Bildfelder im selben Maßstab, das größte füllt die Fläche. */
  const largest = $derived(Math.max(...scopes.all.map((one) => Math.max(one.field.width, one.field.height))));
  const box = (scope: Scope) => {
    const side = (Math.max(scope.field.width, scope.field.height) / largest) * 58;
    return fit(scope.field, side, side);
  };

  function toggle(scope: Scope) {
    const own = scopes.chosen ? scopes.own.map((one) => one.id) : [];
    if (!own.includes(scope.id)) {
      void scopes.choose([...own, scope.id], own.length ? scopes.active.id : scope.id);
      return;
    }
    const rest = own.filter((id) => id !== scope.id);
    // Eines muss bleiben, ohne Bildfeld gibt es nichts zu planen.
    if (!rest.length) return;
    void scopes.choose(rest, scopes.active.id === scope.id ? rest[0]! : scopes.active.id);
  }
</script>

{#each MAKERS as [maker, label] (maker)}
  <p class="etikett">{label}</p>
  <div class="geraete">
    {#each scopes.all.filter((one) => one.maker === maker) as scope (scope.id)}
      {@const [width, height] = box(scope)}
      <div class="geraet" class:an={owned(scope)}>
        <button class="wahl-knopf" aria-pressed={owned(scope)} onclick={() => toggle(scope)}>
          <span class="feldbild"><i style:width={`${width}px`} style:height={`${height}px`}></i></span>
          <span>
            <b>{scope.name}</b>
            <small>{scopes.fieldText(scope)}{scope.dualBand ? "" : ", ohne Dualband"}</small>
          </span>
        </button>
        {#if owned(scope) && scopes.own.length > 1}
          <button
            class="aktiv"
            class:ja={active(scope)}
            aria-pressed={active(scope)}
            onclick={() => void scopes.choose(scopes.own.map((one) => one.id), scope.id)}>{active(scope) ? "aktiv" : "aktiv machen"}</button
          >
        {/if}
      </div>
    {/each}
  </div>
{/each}
<p class="grau">
  Das Rechteck zeigt das Bildfeld, alle im selben Maßstab. Geprüft ist das Holen der Aufnahmen bisher am Seestar S30 Pro. Die anderen Seestar legen
  ihre Dateien genauso ab, bei den DWARF folgt die App Beschreibungen und Beispielen.
  {#if scopes.own.some((one) => one.connection === "card")}
    Das DWARF II meldet sich am USB-Kabel nicht als Laufwerk: Steck seine Speicherkarte in einen Kartenleser.
  {/if}
</p>

<style>
  .etikett {
    margin: 14px 0 8px;
  }

  .geraete {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(208px, 1fr));
    gap: 10px;
  }

  .geraet {
    position: relative;
    border: 1px solid var(--linie);
    border-radius: 8px;
    background: var(--flaeche);
  }

  .geraet:hover {
    border-color: var(--linie-hell);
  }

  .geraet.an {
    border-color: var(--gold-matt);
    background: var(--flaeche-hell);
  }

  .wahl-knopf {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    height: 82px;
    padding: 0 12px;
    text-align: left;
  }

  .feldbild {
    display: grid;
    flex: none;
    place-items: center;
    width: 60px;
    height: 60px;
  }

  .feldbild i {
    border: 1px solid var(--grau-dunkel);
    border-radius: 2px;
    background: #05070c;
  }

  .an .feldbild i {
    border-color: var(--gold);
  }

  b {
    display: block;
    font: 400 16px/1.3 var(--serif);
  }

  small {
    color: var(--grau);
    font-size: 12px;
  }

  .aktiv {
    position: absolute;
    right: 10px;
    bottom: 7px;
    color: var(--grau-dunkel);
    font-size: 11.5px;
  }

  .aktiv:hover {
    color: var(--creme);
  }

  .aktiv.ja {
    color: var(--gold);
  }

  .grau {
    margin-top: 14px;
    color: var(--grau);
    font-size: 13px;
  }
</style>
