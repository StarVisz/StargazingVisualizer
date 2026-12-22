const KEY = "orte-verbergen";

/** „Orte verbergen“: blendet Karte und Namen der Standorte aus, etwa für Screenshots. Reine Anzeige, bleibt gemerkt. */
class Privacy {
  hidden = $state(localStorage.getItem(KEY) === "1");

  set(hidden: boolean) {
    this.hidden = hidden;
    localStorage.setItem(KEY, hidden ? "1" : "0");
  }
}

export const privacy = new Privacy();
