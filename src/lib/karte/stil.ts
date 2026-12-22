// Aussehen der Standortkarte in den Farben der App. Die Kacheln liegen auf der Platte und kommen über
// `http://karte.localhost/…` aus Rust (src-tauri/src/maps.rs), diese Karte geht nie ins Netz.
//
// Aufbau der Kacheln: Protomaps Basemap 4 (https://docs.protomaps.com/basemaps/layers), Daten von OpenStreetMap.

import type { ExpressionSpecification, LayerSpecification, StyleSpecification, VectorSourceSpecification } from "maplibre-gl";

const COLORS = {
  land: "#121722",
  outside: "#0b0e15",
  water: "#21344f",
  wood: "#17251e",
  green: "#192720",
  town: "#212737",
  building: "#2c3345",
  path: "#4b5262",
  minor: "#485063",
  major: "#6a7084",
  highway: "#94794c",
  rail: "#2f3542",
  border: "#5b5344",
  text: "#c9cdd4",
  quiet: "#8d95a3",
  halo: "#0b0e15",
};

const FONT = ["Inter Variable"];
const NAME: ExpressionSpecification = ["coalesce", ["get", "name:de"], ["get", "name"]];
const kindIn = (...kinds: string[]): ExpressionSpecification => ["in", ["get", "kind"], ["literal", kinds]];
const width = (...stops: number[]): ExpressionSpecification => ["interpolate", ["exponential", 1.6], ["zoom"], ...stops] as unknown as ExpressionSpecification;

const layers = (source: string): LayerSpecification[] => [
  { id: "land", type: "fill", source, "source-layer": "earth", paint: { "fill-color": COLORS.land } },
  {
    id: "wald",
    type: "fill",
    source,
    "source-layer": "landuse",
    filter: kindIn("forest", "wood", "nature_reserve"),
    paint: { "fill-color": COLORS.wood },
  },
  {
    id: "gruen",
    type: "fill",
    source,
    "source-layer": "landuse",
    minzoom: 10,
    filter: kindIn("park", "grass", "meadow", "cemetery", "golf_course", "recreation_ground", "playground"),
    paint: { "fill-color": COLORS.green },
  },
  {
    id: "ort",
    type: "fill",
    source,
    "source-layer": "landuse",
    filter: kindIn("residential", "industrial", "commercial", "urban_area"),
    paint: { "fill-color": COLORS.town },
  },
  { id: "wasser", type: "fill", source, "source-layer": "water", filter: ["==", ["geometry-type"], "Polygon"], paint: { "fill-color": COLORS.water } },
  {
    id: "fluss",
    type: "line",
    source,
    "source-layer": "water",
    filter: kindIn("river", "stream", "canal"),
    paint: { "line-color": COLORS.water, "line-width": width(8, 0.6, 14, 2.4) },
  },
  { id: "haus", type: "fill", source, "source-layer": "buildings", minzoom: 14, paint: { "fill-color": COLORS.building } },
  {
    id: "weg",
    type: "line",
    source,
    "source-layer": "roads",
    minzoom: 13,
    filter: kindIn("path"),
    paint: { "line-color": COLORS.path, "line-width": width(13, 0.6, 17, 1.8), "line-dasharray": [3, 2] },
  },
  {
    id: "bahn",
    type: "line",
    source,
    "source-layer": "roads",
    minzoom: 9,
    filter: kindIn("rail"),
    paint: { "line-color": COLORS.rail, "line-width": width(9, 0.5, 15, 1.6) },
  },
  {
    id: "strasse",
    type: "line",
    source,
    "source-layer": "roads",
    minzoom: 11,
    filter: kindIn("minor_road", "other"),
    layout: { "line-cap": "round" },
    paint: { "line-color": COLORS.minor, "line-width": width(11, 0.4, 14, 2, 18, 12) },
  },
  {
    id: "hauptstrasse",
    type: "line",
    source,
    "source-layer": "roads",
    filter: kindIn("major_road"),
    layout: { "line-cap": "round" },
    paint: { "line-color": COLORS.major, "line-width": width(7, 0.5, 13, 2.4, 18, 16) },
  },
  {
    id: "autobahn",
    type: "line",
    source,
    "source-layer": "roads",
    filter: kindIn("highway"),
    layout: { "line-cap": "round" },
    paint: { "line-color": COLORS.highway, "line-width": width(5, 0.5, 12, 2.6, 18, 18) },
  },
  {
    id: "grenze",
    type: "line",
    source,
    "source-layer": "boundaries",
    paint: { "line-color": COLORS.border, "line-width": width(4, 0.6, 12, 1.4), "line-dasharray": [4, 2] },
  },
  {
    id: "strassenname",
    type: "symbol",
    source,
    "source-layer": "roads",
    minzoom: 13.5,
    filter: kindIn("minor_road", "major_road", "path", "other"),
    layout: { "symbol-placement": "line", "text-field": NAME, "text-font": FONT, "text-size": 11.5 },
    paint: { "text-color": COLORS.quiet, "text-halo-color": COLORS.halo, "text-halo-width": 1.4 },
  },
  {
    id: "ortsteil",
    type: "symbol",
    source,
    "source-layer": "places",
    minzoom: 12,
    filter: kindIn("neighbourhood", "macrohood"),
    layout: { "text-field": NAME, "text-font": FONT, "text-size": 11.5 },
    paint: { "text-color": COLORS.quiet, "text-halo-color": COLORS.halo, "text-halo-width": 1.4 },
  },
  {
    id: "ortsname",
    type: "symbol",
    source,
    "source-layer": "places",
    filter: kindIn("locality"),
    layout: {
      "text-field": NAME,
      "text-font": FONT,
      // Große Orte haben eine kleine Nummer und gewinnen, wenn der Platz nicht für alle reicht.
      "symbol-sort-key": ["coalesce", ["get", "min_zoom"], 20],
      "text-size": ["interpolate", ["linear"], ["zoom"], 5, 11, 10, ["case", ["<", ["coalesce", ["get", "min_zoom"], 20], 8], 16, 12.5], 14, 16],
    },
    paint: { "text-color": COLORS.text, "text-halo-color": COLORS.halo, "text-halo-width": 1.6 },
  },
  {
    id: "land-name",
    type: "symbol",
    source,
    "source-layer": "places",
    maxzoom: 7,
    filter: kindIn("country"),
    layout: { "text-field": NAME, "text-font": FONT, "text-size": 13, "text-letter-spacing": 0.12, "text-transform": "uppercase" },
    paint: { "text-color": COLORS.quiet, "text-halo-color": COLORS.halo, "text-halo-width": 1.6 },
  },
];

/** Adresse der Kacheln, MapLibre setzt Zoomstufe, Spalte und Zeile ein */
const TILES = "http://karte.localhost/{z}/{x}/{y}.mvt";

export const mapStyle = (minZoom: number, maxZoom: number, bounds: [number, number, number, number]): StyleSpecification => ({
  version: 8,
  // `sparse`: Wo keine genaue Karte liegt, vergrößert MapLibre die Weltkarte, statt ein Loch zu lassen.
  sources: { karte: { type: "vector", tiles: [TILES], minzoom: minZoom, maxzoom: maxZoom, bounds, sparse: true } as VectorSourceSpecification },
  layers: [{ id: "grund", type: "background", paint: { "background-color": COLORS.outside } }, ...layers("karte")],
});
