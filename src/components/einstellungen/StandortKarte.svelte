<script lang="ts">
  // Standorte auf der Karte. Die Kacheln kommen von der Platte, hier geht nichts ins Netz.
  import * as maplibre from "maplibre-gl";
  import "maplibre-gl/dist/maplibre-gl.css";
  import workerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?url";
  import { openMapSource } from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import type { MapInfo, PlacePosition } from "../../lib/karte/karte.svelte";
  import { mapStyle } from "../../lib/karte/stil";
  import { SOURCES } from "../../lib/quellen";

  interface Pin extends PlacePosition {
    label: string;
    manual: boolean;
    isDefault: boolean;
  }

  interface Props {
    info: MapInfo;
    pins: Pin[];
    selected: number | null;
    /** Der nächste Klick setzt einen Standort */
    placing: boolean;
    onselect: (id: number) => void;
    onplace: (latitude: number, longitude: number) => void;
    onmove: (id: number, latitude: number, longitude: number) => void;
  }

  let { info, pins, selected, placing, onselect, onplace, onmove }: Props = $props();

  maplibre.setWorkerUrl(workerUrl);

  let container: HTMLDivElement;
  let view = $state.raw<maplibre.Map | null>(null);
  let failed = $state<string | null>(null);
  const markers = new Map<number, maplibre.Marker>();
  /** Beim ersten Mal alle Standorte zeigen, später bleibt der Ausschnitt, wie der Nutzer ihn hat. */
  let framed = false;
  /** Ausschnitt vor dem Neuaufbau, wenn eine Karte dazukommt oder wegfällt */
  let last: { center: maplibre.LngLat; zoom: number } | null = null;

  /** Ohne Standorte: die ganze Karte, bei der Welt nur Europa. */
  function start(): maplibre.LngLatBoundsLike {
    const [west, south, east, north] = info.bounds;
    return east - west > 100 ? [-11, 36, 30, 60] : [west, south, east, north];
  }

  $effect(() => {
    let one: maplibre.Map;
    try {
      one = new maplibre.Map({
        container,
        style: mapStyle(info.minZoom, info.maxZoom, info.bounds),
        ...(last ?? { bounds: start() }),
        maxZoom: 18,
        minZoom: 1,
        renderWorldCopies: false,
        attributionControl: false,
        dragRotate: false,
        pitchWithRotate: false,
        fadeDuration: 0,
      });
    } catch (error) {
      failed = String(error);
      return;
    }
    one.touchZoomRotate.disableRotation();
    one.addControl(new maplibre.NavigationControl({ showCompass: false }), "top-right");
    one.addControl(new maplibre.ScaleControl({ unit: "metric" }), "bottom-left");
    one.on("click", (event) => {
      if (placing) onplace(event.lngLat.lat, event.lngLat.lng);
    });
    one.on("move", declutter);
    // Ohne Zahlen: MapLibre nennt in der Meldung die Kachel und damit die Gegend, die der Nutzer ansieht.
    one.on("error", ({ error }) => console.warn("Karte:", error.message.replace(/\d+/g, "…")));
    framed = last !== null;
    view = one;
    return () => {
      last = { center: one.getCenter(), zoom: one.getZoom() };
      markers.clear();
      one.remove();
      view = null;
    };
  });

  $effect(() => {
    const target = view;
    if (!target) return;
    for (const [id, marker] of markers) {
      if (!pins.some((pin) => pin.id === id)) {
        marker.remove();
        markers.delete(id);
      }
    }
    for (const pin of pins) {
      let marker = markers.get(pin.id);
      if (!marker) {
        const element = document.createElement("button");
        element.append(document.createElement("i"), document.createElement("span"));
        element.addEventListener("click", (event) => {
          event.stopPropagation();
          onselect(pin.id);
        });
        marker = new maplibre.Marker({ element, anchor: "center" }).setLngLat([pin.longitude, pin.latitude]).addTo(target);
        const created = marker;
        marker.on("dragend", () => {
          const { lat, lng } = created.getLngLat();
          onmove(pin.id, lat, lng);
        });
        markers.set(pin.id, marker);
      }
      marker.setLngLat([pin.longitude, pin.latitude]);
      marker.setDraggable(pin.manual && pin.id === selected);
      const element = marker.getElement();
      element.classList.add("nadel");
      element.classList.toggle("an", pin.id === selected);
      element.classList.toggle("eigen", pin.manual);
      element.setAttribute("aria-label", pin.label);
      element.querySelector("span")!.textContent = pin.label;
    }
    if (!framed && pins.length) {
      framed = true;
      show();
    }
    declutter();
  });

  /** Liegen Standorte dicht beieinander, behält der gewählte seinen Namen, dann der voreingestellte. */
  function declutter() {
    const target = view;
    if (!target) return;
    const rank = (pin: Pin) => (pin.id === selected ? 0 : pin.isDefault ? 1 : 2);
    const taken: { left: number; right: number; y: number }[] = [];
    for (const pin of pins.toSorted((a, b) => rank(a) - rank(b))) {
      const label = markers.get(pin.id)?.getElement().querySelector("span");
      if (!label) continue;
      const { x, y } = target.project([pin.longitude, pin.latitude]);
      const box = { left: x - 10, right: x + 22 + label.offsetWidth, y };
      const hit = taken.some((other) => box.left < other.right && other.left < box.right && Math.abs(box.y - other.y) < 22);
      label.style.visibility = hit ? "hidden" : "";
      if (!hit) taken.push(box);
    }
  }

  /** Alle Standorte in den Ausschnitt holen, bei einem so nah, dass die Orte ringsum noch zu lesen sind */
  export function show(id?: number) {
    const shown = id === undefined ? pins : pins.filter((pin) => pin.id === id);
    if (!view || !shown.length) return;
    const bounds = new maplibre.LngLatBounds();
    for (const pin of shown) bounds.extend([pin.longitude, pin.latitude]);
    view.fitBounds(bounds, { padding: 70, maxZoom: 12.3, animate: framed && id !== undefined, duration: 600 });
  }
</script>

<div class="karte-rahmen" class:setzen={placing}>
  <div class="flaeche" bind:this={container} role="application" aria-label="Karte der Standorte"></div>
  {#if failed}<p class="fehler">Die Karte lässt sich nicht zeichnen: {failed}</p>{/if}
  <button class="quelle" title={SOURCES.osm.name} onclick={() => void app.attempt(openMapSource)}>© OpenStreetMap-Mitwirkende, ODbL</button>
</div>

<style>
  .karte-rahmen {
    position: relative;
    height: 100%;
    min-height: 380px;
    overflow: hidden;
    border: 1px solid var(--linie);
    border-radius: 8px;
    background: #0b0e15;
  }

  .flaeche {
    position: absolute;
    inset: 0;
  }

  .setzen :global(.maplibregl-canvas-container) {
    cursor: crosshair;
  }

  .quelle {
    position: absolute;
    right: 0;
    bottom: 0;
    padding: 2px 8px;
    border: 0;
    border-top-left-radius: 6px;
    background: rgb(11 14 21 / 82%);
    color: var(--grau);
    font-size: 11px;
    cursor: pointer;
  }

  .quelle:hover {
    color: var(--creme);
    text-decoration: underline;
  }

  .fehler {
    position: absolute;
    inset: 40% 40px auto;
    color: var(--rot);
    text-align: center;
  }

  .flaeche :global(.nadel) {
    display: flex;
    align-items: center;
    width: 14px;
    height: 14px;
    cursor: pointer;
  }

  .flaeche :global(.nadel i) {
    flex: none;
    width: 14px;
    height: 14px;
    border: 2px solid #0b0e15;
    border-radius: 50%;
    background: var(--gold-matt);
    box-shadow: 0 0 0 1px var(--gold-matt);
  }

  .flaeche :global(.nadel.eigen i) {
    border-radius: 3px;
    rotate: 45deg;
  }

  .flaeche :global(.nadel.an) {
    z-index: 2;
  }

  .flaeche :global(.nadel.an i) {
    background: var(--gold);
    box-shadow:
      0 0 0 2px var(--gold),
      0 0 0 8px rgb(210 174 109 / 22%);
  }

  .flaeche :global(.nadel span) {
    margin-left: 9px;
    padding: 2px 8px;
    border-radius: 4px;
    background: rgb(11 14 21 / 82%);
    color: var(--creme);
    font: 12.5px var(--sans);
    white-space: nowrap;
  }

  .flaeche :global(.maplibregl-ctrl-group) {
    border: 1px solid var(--linie-hell);
    background: var(--flaeche);
  }

  .flaeche :global(.maplibregl-ctrl-group button + button) {
    border-top-color: var(--linie-hell);
  }

  .flaeche :global(.maplibregl-ctrl-group .maplibregl-ctrl-icon) {
    filter: invert(0.85);
  }

  .flaeche :global(.maplibregl-ctrl-scale) {
    border-color: var(--grau-dunkel);
    background: rgb(11 14 21 / 70%);
    color: var(--grau);
  }
</style>
