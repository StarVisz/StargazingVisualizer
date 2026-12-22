<script lang="ts">
  import { planRemoveWish, planSpots } from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import { effective, isoDate, monthRange, nightTitle, usable } from "../../lib/planung/nacht";
  import { plan } from "../../lib/planung/planung.svelte";
  import { formatDec, formatRa, suggestPlan } from "../../lib/planung/rahmen";
  import type { SpotNight, Wish } from "../../lib/planung/types";
  import { SOURCES } from "../../lib/quellen";
  import { fit, scopes } from "../../lib/teleskope.svelte";
  import Jahr from "./Jahr.svelte";
  import WunschNotiz from "./WunschNotiz.svelte";
  import Zielbild from "./Zielbild.svelte";

  const night = $derived(plan.tonight?.night.night ?? isoDate(new Date()));
  const month = $derived(Number(night.slice(5, 7)));
  const nightName = $derived(nightTitle(night, plan.today ?? night));

  /** Was die Einträge in der gewählten Nacht hergeben, je Kennung. Auch für selbst gewählte Stellen am Himmel. */
  let spots = $state.raw(new Map<number, SpotNight>());
  const positions = $derived(plan.wishes.map((wish) => `${wish.id} ${wish.ra} ${wish.dec}`).join("|"));
  $effect(() => {
    void positions;
    void plan.tonight;
    const { place } = plan;
    const wishes = plan.wishes;
    if (!wishes.length) return;
    let current = true;
    planSpots(place, plan.night, wishes.map((wish) => [wish.ra, wish.dec])).then(
      (found) => {
        if (current) spots = new Map(found.map((spot, index) => [wishes[index]?.id ?? -1, spot]));
      },
      () => {
        // Warum es nichts zu planen gibt, steht unter „Nächte“.
        if (current) spots = new Map();
      },
    );
    return () => (current = false);
  });

  const boxOf = (wish: Wish) => fit((wish.frame ? scopes.ofPlan(wish.frame) : scopes.active).field, 139, 139);
  /** Hoch- und Querformat gemischt: Alle Titel stehen trotzdem untereinander. */
  const pictures = $derived(Math.max(0, ...plan.wishes.map((wish) => boxOf(wish)[0])));

  const sizeOf = (wish: Wish) => plan.tonight?.targets.find((target) => target.object.id === wish.objectId)?.object.sizeArcmin ?? null;

  async function remove(wish: Wish) {
    if ((await app.attempt(() => planRemoveWish(wish.id).then(() => true))) === undefined) return;
    await plan.reloadWishes();
    app.say(`${wish.title} steht nicht mehr auf der Merkliste.`, "info");
  }

  function frame(wish: Wish) {
    app.planFrame({
      wishId: wish.id,
      objectId: wish.objectId,
      title: wish.title,
      code: wish.code,
      plan: wish.frame ?? {
        ...suggestPlan([wish.ra, wish.dec], sizeOf(wish), null, scopes.active.field),
        scope: scopes.active.id,
      },
    });
  }
</script>

<div class="merkliste" style:--bilder={`${pictures}px`}>
  {#if !plan.wishes.length}
    <p class="leer grau">Noch nichts gemerkt. In „Nächte“ merkt der Knopf „Merken“ ein Ziel für später, „Ausschnitt planen“ auch gleich deinen Rahmen dazu.</p>
  {/if}
  {#each plan.wishes as wish (wish.id)}
    {@const spot = spots.get(wish.id)}
    {@const part = spot && effective(spot)}
    {@const box = boxOf(wish)}
    <article>
      <Zielbild
        ra={wish.frame?.center[0] ?? wish.ra}
        dec={wish.frame?.center[1] ?? wish.dec}
        sizeArcmin={sizeOf(wish)}
        width={box[0]}
        height={box[1]}
        scope={wish.frame ? scopes.ofPlan(wish.frame).id : undefined}
      />
      <div class="text">
        <h3>{wish.title}</h3>
        {#if wish.code && wish.code !== wish.title}<p class="code">{wish.code}</p>{/if}
        <p class="heute">
          {#if !part}
            &nbsp;
          {:else if part.usableMs >= 30 * 60_000}
            {nightName}: <span class="gold">{usable(part.usableMs)}</span>{spot.certain ? "" : ", aber in neuer Richtung"}
          {:else}
            <span class="grau">{nightName} nicht lange genug zu sehen</span>
          {/if}
        </p>
        <WunschNotiz {wish} />
      </div>
      <div class="jahr">
        {#await plan.year(wish.ra, wish.dec) then year}
          {@const fresh = year.sure.bestMonths.length === 0}
          {@const curve = fresh ? year.open : year.sure}
          <Jahr {curve} {month} {fresh} width={300} height={54} />
          <p class="grau klein">
            {curve.bestMonths.length ? `Am besten: ${monthRange(curve.bestMonths)}${fresh ? ", nur in neuer Richtung" : ""}` : "Von hier aus nie eine ganze Stunde"}
          </p>
        {:catch}
          <p class="grau klein">Jahreskurve nicht berechenbar</p>
        {/await}
      </div>
      <div class="rahmen zahl">
        {#if wish.frame}
          <p class="etikett">{wish.frame.columns * wish.frame.rows === 1 ? "Ausschnitt" : `Mosaik ${wish.frame.columns} × ${wish.frame.rows}`}</p>
          <p>{formatRa(wish.frame.center[0])}<br />{formatDec(wish.frame.center[1])}</p>
        {:else}
          <p class="etikett">Mitte</p>
          <p class="grau">{formatRa(wish.ra)}<br />{formatDec(wish.dec)}</p>
        {/if}
      </div>
      <div class="knoepfe">
        <button class="knopf" onclick={() => frame(wish)}>{wish.frame ? "Ausschnitt ansehen" : "Ausschnitt planen"}</button>
        <button class="weg grau" onclick={() => void remove(wish)}>Entfernen</button>
      </div>
    </article>
  {/each}
  {#if plan.wishes.length}<p class="dank grau">Himmelsbilder: {SOURCES.dss2.short} (hips2fits).</p>{/if}
</div>

<style>
  .merkliste {
    height: 100%;
    overflow-y: auto;
    padding: 8px 28px 28px;
  }

  article {
    display: grid;
    grid-template-columns: var(--bilder) minmax(200px, 1fr) 300px 140px 168px;
    align-items: center;
    gap: 28px;
    padding: 18px 0;
    border-bottom: 1px solid #1c1c20;
  }

  h3 {
    font: 400 20px/1.25 var(--serif);
  }

  .code {
    font-size: 12px;
  }

  .grau {
    color: var(--grau);
  }

  .gold {
    color: var(--gold);
  }

  .klein {
    font-size: 12.5px;
  }

  .heute {
    margin: 6px 0 8px;
  }

  .rahmen {
    font: 400 16px/1.45 var(--serif);
  }

  .rahmen .etikett {
    margin-bottom: 4px;
    font-family: var(--sans);
  }

  .knoepfe {
    display: flex;
    flex-direction: column;
    align-items: start;
    gap: 10px;
  }

  .weg:hover {
    color: var(--rot);
  }

  .dank {
    padding-top: 14px;
    font-size: 12.5px;
  }

  .leer {
    max-width: 520px;
    margin: 90px auto 0;
    text-align: center;
  }
</style>
