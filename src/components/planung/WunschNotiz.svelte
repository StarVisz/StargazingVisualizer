<script lang="ts">
  // Notiz zu einem Eintrag der Merkliste. Speichert sich selbst wie die Notiz eines Projekts.
  import { onDestroy } from "svelte";
  import { planUpdateWish } from "../../lib/api";
  import { openDraft, type NoteView } from "../../lib/notizen";
  import { plan } from "../../lib/planung/planung.svelte";
  import type { Wish } from "../../lib/planung/types";

  let { wish }: { wish: Wish } = $props();

  let view = $state.raw<NoteView>({ text: "", state: "saved", problem: null });
  // Der Eintrag wechselt nie, die Liste hat je Eintrag eine eigene Komponente.
  // svelte-ignore state_referenced_locally
  const id = wish.id;
  const draft = openDraft(`merkliste-${id}`, save, (next) => (view = next));

  async function save(note: string) {
    // Der Ausschnitt kann sich inzwischen geändert haben, deshalb der neueste Stand. Entfernt: nichts mehr zu speichern.
    const current = plan.wishes.find((one) => one.id === id);
    if (!current) return;
    await planUpdateWish({ ...current, note });
    plan.wishes = plan.wishes.map((one) => (one.id === id ? { ...one, note } : one));
  }

  $effect(() => draft.loaded(wish.note, draft.ticket));
  onDestroy(() => void draft.leave());
</script>

<textarea
  class="feld"
  rows="2"
  maxlength="2000"
  placeholder="Notiz"
  aria-label={`Notiz zu ${wish.title}`}
  value={view.text}
  oninput={(event) => draft.edit(event.currentTarget.value)}
  onblur={() => void draft.flush()}
></textarea>
{#if view.state === "failed"}<p>Nicht gespeichert: {view.problem}</p>{/if}

<style>
  textarea {
    width: 100%;
    max-width: 460px;
    height: auto;
    padding: 7px 10px;
    resize: vertical;
  }

  p {
    color: var(--rot);
    font-size: 12.5px;
  }
</style>
