// Zeichnet den Himmel mit WebGL2, von hinten nach vorn: Milchstraße (NASA), Sterne (Gaia), Fotohimmel (DSS2), Fotos.

import type { Camera, Vector } from "./camera";
import { vectorOf } from "./camera";
import { dssOpacity } from "./observatory";
import * as shader from "./shaders";
import { magnitudeLimit, starRanges, STAR_BYTES, type StarCatalog } from "./stars";
import { TILE_GRID, TileLayer } from "./tiles";
import { pixelToSky, type Wcs } from "./wcs";

/** `--nacht` aus app.css: Raum um die Himmelskugel */
const NIGHT: Vector = [8 / 255, 10 / 255, 17 / 255];

export interface PhotoStyle {
  /** 0 bis 1 */
  opacity: number;
  /** Nur zeigen, was heller als der Himmel dahinter ist: Dunkler Bildhintergrund verschwindet. */
  lighten: boolean;
}

interface PhotoLayer {
  name: string;
  area: number;
  style: PhotoStyle;
  texture: WebGLTexture;
  shape: WebGLVertexArrayObject;
  buffers: WebGLBuffer[];
  indices: number;
}

type Program = { program: WebGLProgram; at: Record<string, WebGLUniformLocation | null> };

/** 0 nah (weichgezeichnet), 1 weit (volle Karte) */
function milkyWayDetail(fov: number): number {
  const t = Math.min(1, Math.max(0, (fov - 10) / 25));
  return t * t * (3 - 2 * t);
}

export class SkyRenderer {
  readonly canvas: HTMLCanvasElement;
  #gl: WebGL2RenderingContext;
  #milkyWayProgram: Program;
  #starProgram: Program;
  #patchProgram: Program;
  #layerProgram: Program;
  #empty: WebGLVertexArrayObject;
  #tileUv: WebGLBuffer;
  #tileIndices: WebGLBuffer;
  #anisotropy: EXT_texture_filter_anisotropic | null;
  #milkyWay: WebGLTexture | null = null;
  #stars: { catalog: StarCatalog; shape: WebGLVertexArrayObject; buffer: WebGLBuffer } | null = null;
  #layer: { texture: WebGLTexture; frame: WebGLFramebuffer; width: number; height: number } | null = null;
  #photos: PhotoLayer[] = [];
  #tiles: TileLayer;
  #dirty = true;
  #changed: () => void;
  #signature = "";

  /** `changed` meldet, dass ein neues Bild fällig ist, auch während noch eine Kachel einblendet. */
  constructor(canvas: HTMLCanvasElement, changed: () => void) {
    this.canvas = canvas;
    this.#changed = changed;
    const gl = canvas.getContext("webgl2", { alpha: false, antialias: false, depth: false, powerPreference: "high-performance" });
    if (!gl) throw new Error("WebGL2 ist nicht verfügbar");
    this.#gl = gl;
    this.#anisotropy = gl.getExtension("EXT_texture_filter_anisotropic");
    this.#milkyWayProgram = this.#compile(shader.FULLSCREEN_VERTEX, shader.MILKY_WAY_FRAGMENT);
    this.#starProgram = this.#compile(shader.STAR_VERTEX, shader.STAR_FRAGMENT);
    this.#patchProgram = this.#compile(shader.PATCH_VERTEX, shader.PATCH_FRAGMENT);
    this.#layerProgram = this.#compile(shader.FULLSCREEN_VERTEX, shader.LAYER_FRAGMENT);
    this.#empty = gl.createVertexArray();
    // Spalte einer Kachel läuft entlang y, Zeile entlang x (siehe healpix.ts): Das Gitter zählt schon so.
    const { uv, indices } = grid(TILE_GRID, TILE_GRID);
    this.#tileUv = this.#buffer(gl.ARRAY_BUFFER, uv);
    this.#tileIndices = this.#buffer(gl.ELEMENT_ARRAY_BUFFER, indices);
    this.#tiles = new TileLayer(
      gl,
      (positions) => {
        const buffer = this.#buffer(gl.ARRAY_BUFFER, positions);
        return { buffer, shape: this.#patchShape(buffer, this.#tileUv, this.#tileIndices) };
      },
      (image) => this.#texture(image, gl.CLAMP_TO_EDGE),
      () => this.invalidate(),
    );
  }

  get maxTextureSize(): number {
    return this.#gl.getParameter(this.#gl.MAX_TEXTURE_SIZE) as number;
  }

  invalidate(): void {
    this.#dirty = true;
    this.#changed();
  }

  /** Wirft, wenn der Grafikspeicher nicht reicht. WebGL meldet das nicht von selbst, der Himmel bliebe einfach schwarz. */
  setMilkyWay(image: ImageBitmap): void {
    const gl = this.#gl;
    if (this.#milkyWay) gl.deleteTexture(this.#milkyWay);
    this.#milkyWay = null;
    // Alte Fehler abholen, damit die Abfrage danach nur dieses Bild betrifft.
    for (let i = 0; i < 8 && gl.getError() !== gl.NO_ERROR; i++);
    const texture = this.#texture(image, gl.REPEAT);
    const error = gl.getError();
    if (error !== gl.NO_ERROR) {
      gl.deleteTexture(texture);
      throw new Error(`Der Grafikspeicher reicht nicht (Fehler ${error}, ${image.width} Pixel)`);
    }
    this.#milkyWay = texture;
    this.invalidate();
  }

  setStars(catalog: StarCatalog): void {
    const gl = this.#gl;
    if (this.#stars) {
      gl.deleteVertexArray(this.#stars.shape);
      gl.deleteBuffer(this.#stars.buffer);
    }
    const shape = gl.createVertexArray();
    gl.bindVertexArray(shape);
    const buffer = this.#buffer(gl.ARRAY_BUFFER, catalog.stars);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribIPointer(0, 2, gl.UNSIGNED_INT, STAR_BYTES, 0);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribIPointer(1, 2, gl.UNSIGNED_SHORT, STAR_BYTES, 8);
    gl.bindVertexArray(null);
    this.#stars = { catalog, shape, buffer };
    this.invalidate();
  }

  /** `wcs` gilt für beliebige Bildgröße, das Bild füllt sie immer ganz. Zeilen zählen wie in `sky_photos` von unten. */
  addPhoto(name: string, image: ImageBitmap, wcs: Wcs, area: number, style: PhotoStyle): void {
    this.removePhoto(name);
    const gl = this.#gl;
    // Zellen von höchstens einem Zehntelgrad: Die Sehne weicht dann keine 0,1″ von der Kugel ab.
    const cells = (pixels: number, [a, b]: [number, number]) => Math.min(64, Math.max(4, Math.ceil((pixels * Math.hypot(a, b)) / 0.1)));
    const columns = cells(wcs.width, [wcs.cd[0][0], wcs.cd[1][0]]);
    const rows = cells(wcs.height, [wcs.cd[0][1], wcs.cd[1][1]]);
    const { uv, indices } = grid(columns, rows);
    const positions = new Float32Array((uv.length / 2) * 3);
    for (let point = 0; point < uv.length / 2; point++) {
      const x = (uv[point * 2] ?? 0) * wcs.width + 0.5;
      const down = (uv[point * 2 + 1] ?? 0) * wcs.height;
      const y = wcs.top_down ? down + 0.5 : wcs.height - down + 0.5;
      positions.set(vectorOf(...pixelToSky(wcs, x, y)), point * 3);
    }
    const buffers = [this.#buffer(gl.ARRAY_BUFFER, positions), this.#buffer(gl.ARRAY_BUFFER, uv), this.#buffer(gl.ELEMENT_ARRAY_BUFFER, indices)] as const;
    this.#photos.push({
      name,
      area,
      style,
      texture: this.#texture(image, gl.CLAMP_TO_EDGE),
      shape: this.#patchShape(...buffers),
      buffers: [...buffers],
      indices: indices.length,
    });
    // Kleinere Fotos liegen über größeren, egal in welcher Reihenfolge sie kommen.
    this.#photos.sort((a, b) => b.area - a.area);
    this.invalidate();
  }

  removePhoto(name: string): void {
    const index = this.#photos.findIndex((photo) => photo.name === name);
    const [photo] = index < 0 ? [] : this.#photos.splice(index, 1);
    if (!photo) return;
    this.#gl.deleteTexture(photo.texture);
    this.#gl.deleteVertexArray(photo.shape);
    for (const buffer of photo.buffers) this.#gl.deleteBuffer(buffer);
    this.invalidate();
  }

  stylePhoto(name: string, style: PhotoStyle): void {
    const photo = this.#photos.find((one) => one.name === name);
    if (!photo) return;
    photo.style = style;
    this.invalidate();
  }

  releaseHiddenTiles(camera: Camera, ratio: number): void {
    this.#tiles.keepVisible(camera, ratio);
    // Das Fenster kann inzwischen kleiner sein als beim letzten Bild und bis zur Rückkehr wieder so groß wie damals.
    // Ohne diese Zeile sähe das nächste Bild dann keine Änderung und holte die freigegebenen Kacheln nicht nach.
    this.#signature = "";
  }

  /** Zeichnet nur, wenn sich etwas geändert hat. */
  draw(camera: Camera, ratio: number, now: number): void {
    const width = Math.max(1, Math.round(camera.width * ratio));
    const height = Math.max(1, Math.round(camera.height * ratio));
    const signature = `${camera.ra} ${camera.dec} ${camera.up} ${camera.halfWidth} ${width} ${height}`;
    const moved = signature !== this.#signature;
    const photoSky = dssOpacity(camera.fov);
    if (moved) {
      this.#signature = signature;
      // Etwas früher laden, als der Fotohimmel einblendet, damit beim Hineinzoomen schon etwas da ist.
      if (dssOpacity(camera.fov / 1.3) > 0) this.#tiles.want(camera, ratio);
    }
    // Weit draußen ist der Fotohimmel nicht zu sehen, dann braucht auch niemand seine fehlenden Kacheln.
    if (photoSky > 0) this.#tiles.retry(now);
    if (!moved && !this.#dirty) return;
    this.#dirty = false;
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
    }
    const gl = this.#gl;
    gl.viewport(0, 0, width, height);
    const { right, top, forward } = camera;
    // Spaltenweise: `view` dreht Himmel → Blick, `back` zurück.
    const view = [right[0], top[0], forward[0], right[1], top[1], forward[1], right[2], top[2], forward[2]];
    const back = [...right, ...top, ...forward];
    const scale: [number, number] = [1 / camera.halfWidth, camera.width / camera.height / camera.halfWidth];

    gl.disable(gl.BLEND);
    this.#drawMilkyWay(back, scale, camera.fov);
    gl.enable(gl.BLEND);
    // Auch unter dem Fotohimmel: Wo Kacheln fehlen (ohne Internet), bleiben die Sterne zu sehen.
    this.#drawStars(camera, view, scale, ratio);
    if (photoSky > 0 && this.#drawPhotoSky(camera, view, scale, ratio, now, photoSky, width, height)) this.invalidate();
    this.#drawPhotos(view, scale);
    gl.bindVertexArray(null);
  }

  #drawMilkyWay(back: number[], scale: [number, number], fov: number): void {
    const gl = this.#gl;
    const { program, at } = this.#milkyWayProgram;
    gl.useProgram(program);
    gl.bindVertexArray(this.#empty);
    gl.bindTexture(gl.TEXTURE_2D, this.#milkyWay);
    gl.uniformMatrix3fv(at["uBack"] ?? null, false, back);
    gl.uniform2f(at["uInverse"] ?? null, 1 / scale[0], 1 / scale[1]);
    gl.uniform1f(at["uDetail"] ?? null, milkyWayDetail(fov));
    gl.uniform1i(at["uReady"] ?? null, this.#milkyWay ? 1 : 0);
    gl.uniform3f(at["uNight"] ?? null, ...NIGHT);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  #drawStars(camera: Camera, view: number[], scale: [number, number], ratio: number): void {
    if (!this.#stars) return;
    const gl = this.#gl;
    const { program, at } = this.#starProgram;
    gl.useProgram(program);
    gl.bindVertexArray(this.#stars.shape);
    gl.blendEquation(gl.FUNC_ADD);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_COLOR);
    gl.uniformMatrix3fv(at["uView"] ?? null, false, view);
    gl.uniform2f(at["uScale"] ?? null, ...scale);
    const limit = magnitudeLimit(camera.fov);
    gl.uniform1f(at["uLimit"] ?? null, limit);
    gl.uniform1f(at["uRatio"] ?? null, ratio);
    for (const [first, count] of starRanges(this.#stars.catalog, camera, limit)) gl.drawArrays(gl.POINTS, first, count);
  }

  /** Erst alle Kacheln in ein eigenes Bild, dann dieses als Ganzes darüber: So blendet auch Überlapptes gleichmäßig ein. */
  #drawPhotoSky(
    camera: Camera,
    view: number[],
    scale: [number, number],
    ratio: number,
    now: number,
    opacity: number,
    width: number,
    height: number,
  ): boolean {
    const gl = this.#gl;
    const { tiles, fading } = this.#tiles.visible(camera, ratio, now);
    if (!tiles.length) return false;
    const layer = this.#offscreen(width, height);
    gl.bindFramebuffer(gl.FRAMEBUFFER, layer.frame);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    this.#startPatches(view, scale);
    gl.blendEquation(gl.FUNC_ADD);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    for (const tile of tiles) {
      gl.uniform1f(this.#patchProgram.at["uOpacity"] ?? null, tile.opacity);
      gl.bindTexture(gl.TEXTURE_2D, tile.texture);
      gl.bindVertexArray(tile.shape);
      gl.drawElements(gl.TRIANGLES, TILE_GRID * TILE_GRID * 6, gl.UNSIGNED_SHORT, 0);
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.useProgram(this.#layerProgram.program);
    gl.bindVertexArray(this.#empty);
    gl.bindTexture(gl.TEXTURE_2D, layer.texture);
    gl.uniform1f(this.#layerProgram.at["uOpacity"] ?? null, opacity);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    return fading;
  }

  #drawPhotos(view: number[], scale: [number, number]): void {
    const gl = this.#gl;
    this.#startPatches(view, scale);
    for (const { style, texture, shape, indices } of this.#photos) {
      if (style.opacity <= 0) continue;
      gl.blendEquation(style.lighten ? gl.MAX : gl.FUNC_ADD);
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      gl.uniform1f(this.#patchProgram.at["uOpacity"] ?? null, style.opacity);
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.bindVertexArray(shape);
      gl.drawElements(gl.TRIANGLES, indices, gl.UNSIGNED_SHORT, 0);
    }
    gl.blendEquation(gl.FUNC_ADD);
  }

  #startPatches(view: number[], scale: [number, number]): void {
    const { program, at } = this.#patchProgram;
    this.#gl.useProgram(program);
    this.#gl.uniformMatrix3fv(at["uView"] ?? null, false, view);
    this.#gl.uniform2f(at["uScale"] ?? null, ...scale);
  }

  #offscreen(width: number, height: number) {
    if (this.#layer?.width === width && this.#layer.height === height) return this.#layer;
    const gl = this.#gl;
    if (this.#layer) {
      gl.deleteTexture(this.#layer.texture);
      gl.deleteFramebuffer(this.#layer.frame);
    }
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, width, height);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    const frame = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    this.#layer = { texture, frame, width, height };
    return this.#layer;
  }

  #texture(image: ImageBitmap, wrap: number): WebGLTexture {
    const gl = this.#gl;
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, image);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, wrap);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    if (this.#anisotropy) gl.texParameteri(gl.TEXTURE_2D, this.#anisotropy.TEXTURE_MAX_ANISOTROPY_EXT, 8);
    return texture;
  }

  #buffer(target: number, data: ArrayBufferView<ArrayBuffer>): WebGLBuffer {
    const buffer = this.#gl.createBuffer();
    this.#gl.bindBuffer(target, buffer);
    this.#gl.bufferData(target, data, this.#gl.STATIC_DRAW);
    return buffer;
  }

  #patchShape(positions: WebGLBuffer, uv: WebGLBuffer, indices: WebGLBuffer): WebGLVertexArrayObject {
    const gl = this.#gl;
    const shape = gl.createVertexArray();
    gl.bindVertexArray(shape);
    gl.bindBuffer(gl.ARRAY_BUFFER, positions);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ARRAY_BUFFER, uv);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, indices);
    gl.bindVertexArray(null);
    return shape;
  }

  #compile(vertex: string, fragment: string): Program {
    const gl = this.#gl;
    const program = gl.createProgram();
    for (const [type, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]] as const) {
      const part = gl.createShader(type);
      if (!part) throw new Error("Grafikkarte nimmt kein Programm an");
      gl.shaderSource(part, source);
      gl.compileShader(part);
      if (!gl.getShaderParameter(part, gl.COMPILE_STATUS) && !gl.isContextLost()) throw new Error(gl.getShaderInfoLog(part) ?? "Shader fehlerhaft");
      gl.attachShader(program, part);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS) && !gl.isContextLost()) throw new Error(gl.getProgramInfoLog(program) ?? "Programm fehlerhaft");
    const at: Program["at"] = {};
    const count = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS) as number;
    for (let index = 0; index < count; index++) {
      const name = gl.getActiveUniform(program, index)?.name;
      if (name) at[name] = gl.getUniformLocation(program, name);
    }
    return { program, at };
  }

  /** Nach einem Neustart des Grafiktreibers: nichts mehr laden, die Objekte dieses Renderers gibt es nicht mehr. */
  forget(): void {
    this.#tiles.close();
  }

  close(): void {
    this.#tiles.close();
    this.#gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}

/** Gleichmäßiges Gitter: `uv` zeilenweise von oben links, dazu die Dreiecke. */
function grid(columns: number, rows: number): { uv: Float32Array<ArrayBuffer>; indices: Uint16Array<ArrayBuffer> } {
  const uv = new Float32Array((columns + 1) * (rows + 1) * 2);
  const indices = new Uint16Array(columns * rows * 6);
  let at = 0;
  for (let row = 0; row <= rows; row++) {
    for (let column = 0; column <= columns; column++) uv.set([column / columns, row / rows], 2 * (row * (columns + 1) + column));
  }
  for (let row = 0; row < rows; row++) {
    for (let column = 0; column < columns; column++) {
      const a = row * (columns + 1) + column;
      const c = a + columns + 1;
      indices.set([a, a + 1, c, a + 1, c + 1, c], at);
      at += 6;
    }
  }
  return { uv, indices };
}
