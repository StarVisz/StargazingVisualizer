<script lang="ts">
  import { openWeatherSource } from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import { plan } from "../../lib/planung/planung.svelte";

  $effect(() => {
    if (plan.weatherEnabled === null) void plan.loadWeatherSetting();
  });
</script>

<label class="schalter">
  <input type="checkbox" checked={plan.weatherEnabled ?? false} onchange={(event) => void plan.setWeather(event.currentTarget.checked)} />
  <span>
    Zeigen, wann es klar wird
    <span class="grau">
      Die App fragt beim Öffnen der Planung
      <button class="verweis" onclick={() => void app.attempt(openWeatherSource)}>Open-Meteo.com</button>
      nach den Wolken der nächsten sieben Nächte. Dafür schickt sie deinen Standort auf etwa 10 km gerundet hinaus, sonst nichts. Der Dienst bewahrt
      Anfragen 90 Tage auf. Wie sicher ein klares Fenster ist, rechnet die App aus 91 Varianten der Vorhersage von DWD und ECMWF.
    </span>
  </span>
</label>

<style>
  .schalter {
    display: flex;
    align-items: start;
    gap: 12px;
    cursor: pointer;
  }

  .schalter input {
    flex: none;
    width: 16px;
    height: 16px;
    margin-top: 3px;
    accent-color: var(--gold);
  }

  .grau {
    display: block;
    color: var(--grau);
    font-size: 13px;
  }

  .verweis {
    color: var(--creme);
    text-decoration: underline;
    text-underline-offset: 2px;
  }
</style>
