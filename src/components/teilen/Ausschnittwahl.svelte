<script lang="ts">
  // Ausschnitt eines Fotos für eine Kachel: ganzes Foto mit verschiebbarem Rahmen und Zoom.
  import { clampView, MAX_TILE_ZOOM, type TileView, viewRect } from "../../lib/poster/raster";
  import { actionOf, type ActionOf } from "../../lib/tasten";

  interface Props {
    url: string;
    photo: { width: number; height: number };
    aspect: number;
    view: TileView;
    onchange: (view: TileView) => void;
  }

  let { url, photo, aspect, view, onchange }: Props = $props();

  let box: HTMLDivElement;
  const frame = $derived(viewRect(view, photo, aspect));
  const percent = (value: number, of: number) => `${(100 * value) / of}%`;

  function place(event: PointerEvent) {
    const rect = box.getBoundingClientRect();
    onchange(
      clampView(
        { zoom: view.zoom, x: (event.clientX - rect.left) / rect.width, y: (event.clientY - rect.top) / rect.height },
        photo,
        aspect,
      ),
    );
  }
  function down(event: PointerEvent) {
    if (event.button !== 0) return;
    box.setPointerCapture(event.pointerId);
    place(event);
  }
  const STEPS: Record<ActionOf<"ausschnitt">, [number, number]> = {
    links: [-0.02, 0],
    rechts: [0.02, 0],
    hoch: [0, -0.02],
    runter: [0, 0.02],
  };
  function keys(event: KeyboardEvent) {
    const action = actionOf("ausschnitt", event);
    if (!action) return;
    const step = STEPS[action];
    event.preventDefault();
    onchange(clampView({ zoom: view.zoom, x: view.x + step[0], y: view.y + step[1] }, photo, aspect));
  }
</script>

<div class="einsteller">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    class="foto"
    bind:this={box}
    style:aspect-ratio="{photo.width} / {photo.height}"
    style:width="min(100%, {(190 * photo.width) / photo.height}px)"
    role="application"
    tabindex="0"
    aria-label="Ausschnitt mit Maus oder Pfeiltasten verschieben"
    onpointerdown={down}
    onpointermove={(event) => event.buttons & 1 && box.hasPointerCapture(event.pointerId) && place(event)}
    onkeydown={keys}
  >
    <img src={url} alt="" draggable="false" />
    <div
      class="rahmen"
      style:left={percent(frame.x, photo.width)}
      style:top={percent(frame.y, photo.height)}
      style:width={percent(frame.width, photo.width)}
      style:height={percent(frame.height, photo.height)}
    ></div>
  </div>
  <label>
    <span>Zoom</span>
    <input
      type="range"
      min="1"
      max={MAX_TILE_ZOOM}
      step="0.05"
      value={view.zoom}
      oninput={(event) => onchange(clampView({ ...view, zoom: Number(event.currentTarget.value) }, photo, aspect))}
    />
  </label>
</div>

<style>
  .einsteller {
    display: grid;
    gap: 8px;
  }

  .foto {
    position: relative;
    justify-self: center;
    overflow: hidden;
    background: var(--nacht);
    cursor: move;
    touch-action: none;
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: fill;
    pointer-events: none;
  }

  .rahmen {
    position: absolute;
    border: 1.5px solid var(--gold);
    box-shadow: 0 0 0 999px rgb(8 10 17 / 62%);
    pointer-events: none;
  }

  label {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--grau);
    font-size: 13px;
  }

  input {
    flex: 1;
  }
</style>
