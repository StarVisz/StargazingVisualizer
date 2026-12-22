<script lang="ts">
  import { pageText, sharpnessText } from "../../lib/teilen/seite";
  import { type FitMode, GROUPS, type Page, type Sharpness, type TargetId, TARGETS, targetOf } from "../../lib/teilen/vorgaben";

  interface Props {
    /** `null`: kein Ziel gewählt, z. B. die Bildschirmformate der Infotafel */
    value: TargetId | null;
    allowed?: readonly TargetId[];
    /** Querformat im Druck */
    landscape: boolean;
    /** Füllen oder ganzes Bild, `undefined`: keine Wahl */
    mode?: FitMode;
    page: Page | null;
    sharpness: Sharpness | null;
    onchange?: () => void;
  }

  let { value = $bindable(), allowed, landscape = $bindable(), mode = $bindable(), page, sharpness, onchange }: Props = $props();

  const name = $props.id();
  const rows = $derived(
    GROUPS.map(([group, label]) => ({
      label,
      targets: TARGETS.filter((target) => target.group === group && (!allowed || allowed.includes(target.id))),
    })).filter((row) => row.targets.length),
  );
  const target = $derived(value ? targetOf(value) : null);
  const fixed = $derived(Boolean(target?.size || target?.print));
  const note = $derived(sharpness ? sharpnessText(sharpness) : null);
</script>

<div class="ziele" role="radiogroup" aria-label="Ziel">
  {#each rows as row (row.label)}
    <span class="gruppe">{row.label}</span>
    <div class="reihe">
      {#each row.targets as entry (entry.id)}
        <label class="ziel" class:aktiv={value === entry.id} title={entry.hint}>
          <input type="radio" name="{name}-ziel" value={entry.id} bind:group={value} {onchange} />
          {entry.label}
        </label>
      {/each}
    </div>
  {/each}
</div>

{#if target?.print}
  <div class="optionen">
    <label><input type="radio" name="{name}-lage" value={false} bind:group={landscape} {onchange} /> Hochformat</label>
    <label><input type="radio" name="{name}-lage" value={true} bind:group={landscape} {onchange} /> Querformat</label>
  </div>
{/if}
{#if fixed && mode !== undefined}
  <div class="optionen">
    <label><input type="radio" name="{name}-art" value="fuellen" bind:group={mode} {onchange} /> Zuschneiden</label>
    <label><input type="radio" name="{name}-art" value="ganz" bind:group={mode} {onchange} /> Ganzes Bild mit Rand</label>
  </div>
{/if}
{#if page}<p class="zahl leise masse">{pageText(page)}</p>{/if}
{#if note}
  <p class="schaerfe" class:weich={sharpness?.level === "weich"} class:unscharf={sharpness?.level === "unscharf"}>{note}</p>
{/if}

<style>
  .ziele {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 6px 12px;
    align-items: baseline;
  }

  .gruppe {
    color: var(--grau);
    font-size: 12px;
  }

  .reihe {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .ziel {
    position: relative;
    padding: 3px 9px;
    border: 1px solid var(--linie-hell);
    border-radius: 5px;
    font-size: 12.5px;
    cursor: pointer;
  }

  .ziel input {
    position: absolute;
    inset: 0;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }

  .ziel:hover {
    border-color: var(--gold-matt);
  }

  .ziel.aktiv {
    border-color: var(--gold-matt);
    color: var(--gold);
  }

  .ziel:has(:focus-visible) {
    outline: 2px solid var(--gold);
    outline-offset: 2px;
  }

  .optionen {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: 13px;
  }

  .leise,
  .schaerfe {
    color: var(--grau);
    font-size: 13px;
  }

  .schaerfe.weich {
    color: var(--gold);
  }

  .schaerfe.unscharf {
    color: var(--rot);
  }
</style>
