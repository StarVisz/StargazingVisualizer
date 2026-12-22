<script lang="ts">
  import { app } from "../../lib/app.svelte";
  import { plan } from "../../lib/planung/planung.svelte";
  import type { GoalDefaults } from "../../lib/planung/types";
  import { GOAL_HINT, goalHours, parseGoal } from "../../lib/planung/zielzeit";

  const KINDS: [keyof GoalDefaults, string, string][] = [
    ["cluster", "Sternhaufen", "auch einzelne Sterne"],
    ["bright", "Helle Nebel", "auch planetarische Nebel"],
    ["faint", "Schwache Nebel und Galaxien", "und alles, was die App nicht einordnen kann"],
  ];

  $effect(() => {
    if (!plan.goals) void plan.loadGoals();
  });

  async function change(kind: keyof GoalDefaults, field: HTMLInputElement) {
    const { goals } = plan;
    if (!goals || field.value.trim() === goalHours(goals[kind])) return;
    const seconds = parseGoal(field.value);
    if (typeof seconds === "number") await plan.setGoals({ [kind]: seconds });
    else app.say(GOAL_HINT);
    // Zeigt immer, was gilt, auch nach einer abgelehnten Eingabe.
    field.value = goalHours(plan.goals![kind]);
  }
</script>

{#if plan.goals}
  {@const goals = plan.goals}
  {#each KINDS as [kind, label, note] (kind)}
    <label>
      <span>{label}<small>{note}</small></span>
      <input
        class="feld zahl"
        inputmode="decimal"
        value={goalHours(goals[kind])}
        onchange={(event) => void change(kind, event.currentTarget)}
        onkeydown={(event) => event.key === "Enter" && event.currentTarget.blur()}
      />
      <span class="einheit">Stunden</span>
    </label>
  {/each}
  <button class="knopf" onclick={() => void plan.setGoals(null)}>Vorgaben der App wiederherstellen</button>
{/if}

<style>
  label {
    display: grid;
    grid-template-columns: 320px 84px auto;
    align-items: center;
    gap: 12px;
    padding: 9px 0;
    border-top: 1px solid var(--linie);
  }

  small {
    display: block;
    color: var(--grau);
    font-size: 12.5px;
  }

  input {
    width: 84px;
    text-align: right;
  }

  .einheit {
    color: var(--grau);
  }

  .knopf {
    margin-top: 12px;
  }
</style>
