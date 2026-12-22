// Zeichnet Bildkacheln mit WebGL2. FITS-Kacheln liegen als 32-Bit-Kommazahlen auf der Grafikkarte (eine
// R32F-Textur je Kanal), der Autostretch rechnet im Shader dieselbe Formel wie astro_fits::StretchParams::apply.
// JPG und PNG kommen als eine RGBA-Textur mit Mipmaps.

export interface Stretch {
  shadows: [number, number, number];
  midtones: [number, number, number];
  highlights: [number, number, number];
}

/** Sichtbarer Ausschnitt: `scale` Gerätepixel je Bildpixel, `x`/`y` Bildpunkt an der oberen linken Ecke. */
export interface View {
  scale: number;
  x: number;
  y: number;
}

/** Bereich in Bildpixeln (Stufe 0). */
export interface Rect {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

interface Layer {
  textures: WebGLTexture[];
  /** 0 = ein Kanal, 1 = drei Kanäle, 2 = RGBA-Bild */
  mode: 0 | 1 | 2;
  rect: Rect;
  /** Texel je Bildpixel */
  density: number;
  bytes: number;
}

const VERTEX = `#version 300 es
in vec2 a_corner;
uniform vec4 u_rect;
uniform vec3 u_view;
uniform vec2 u_canvas;
out vec2 v_uv;
void main() {
  vec2 image = mix(u_rect.xy, u_rect.zw, a_corner);
  vec2 device = (image - u_view.yz) * u_view.x;
  vec2 clip = device / u_canvas * 2.0 - 1.0;
  gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
  v_uv = a_corner;
}`;

const FRAGMENT = `#version 300 es
precision highp float;
uniform highp sampler2D u_r;
uniform highp sampler2D u_g;
uniform highp sampler2D u_b;
uniform int u_mode;
uniform bool u_stretch;
uniform vec3 u_shadows;
uniform vec3 u_midtones;
uniform vec3 u_highlights;
uniform vec2 u_spread;
in vec2 v_uv;
out vec4 color;

float mtf(float x, float m) {
  if (x <= 0.0) return 0.0;
  if (x >= 1.0) return 1.0;
  return ((m - 1.0) * x) / ((2.0 * m - 1.0) * x - m);
}

float display(float v, float s, float m, float h) {
  if (isnan(v)) return 0.0;
  if (!u_stretch) return clamp(v, 0.0, 1.0);
  float span = h - s;
  if (span <= 0.0) return v <= s ? 0.0 : 1.0;
  return mtf(clamp((v - s) / span, 0.0, 1.0), m);
}

// Beim Verkleinern vier Proben mitteln, sonst flimmern Sterne.
float fetch(highp sampler2D t) {
  if (u_spread.x <= 0.0) return texture(t, v_uv).r;
  return 0.25 * (texture(t, v_uv + vec2(-u_spread.x, -u_spread.y)).r + texture(t, v_uv + vec2(u_spread.x, -u_spread.y)).r
    + texture(t, v_uv + vec2(-u_spread.x, u_spread.y)).r + texture(t, v_uv + vec2(u_spread.x, u_spread.y)).r);
}

void main() {
  if (u_mode == 2) {
    color = vec4(texture(u_r, v_uv).rgb, 1.0);
    return;
  }
  float r = fetch(u_r);
  float g = u_mode == 1 ? fetch(u_g) : r;
  float b = u_mode == 1 ? fetch(u_b) : r;
  color = vec4(
    display(r, u_shadows.r, u_midtones.r, u_highlights.r),
    display(g, u_shadows.g, u_midtones.g, u_highlights.g),
    display(b, u_shadows.b, u_midtones.b, u_highlights.b),
    1.0);
}`;

export class Renderer {
  private readonly gl: WebGL2RenderingContext;
  private readonly program: WebGLProgram;
  private readonly uniforms: Record<string, WebGLUniformLocation | null> = {};
  private readonly layers = new Map<string, Layer>();
  private readonly linearFloat: boolean;
  private usedBytes = 0;

  constructor(private readonly canvas: HTMLCanvasElement) {
    const gl = canvas.getContext("webgl2", { antialias: false, premultipliedAlpha: false, alpha: false });
    if (!gl) throw new Error("WebGL2 steht in diesem Fenster nicht zur Verfügung");
    this.gl = gl;
    this.linearFloat = gl.getExtension("OES_texture_float_linear") !== null;
    this.program = link(gl, VERTEX, FRAGMENT);
    const names = ["u_rect", "u_view", "u_canvas", "u_r", "u_g", "u_b", "u_mode", "u_stretch"];
    for (const name of [...names, "u_shadows", "u_midtones", "u_highlights", "u_spread"]) {
      this.uniforms[name] = gl.getUniformLocation(this.program, name);
    }
    const buffer = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
    const corner = gl.getAttribLocation(this.program, "a_corner");
    gl.enableVertexAttribArray(corner);
    gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  }

  /** Belegter Grafikspeicher in Bytes (ohne Mipmaps). */
  get bytes(): number {
    return this.usedBytes;
  }

  has(id: string): boolean {
    return this.layers.has(id);
  }

  /** Kachel aus Kommazahlen, `planes` = Kanäle hintereinander, Zeilen von oben nach unten. */
  addFloat(id: string, planes: Float32Array, width: number, height: number, channels: number, rect: Rect) {
    const gl = this.gl;
    const textures: WebGLTexture[] = [];
    const filter = this.linearFloat ? gl.LINEAR : gl.NEAREST;
    for (let channel = 0; channel < channels; channel++) {
      const texture = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, texture);
      const plane = planes.subarray(channel * width * height, (channel + 1) * width * height);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.R32F, width, height, 0, gl.RED, gl.FLOAT, plane);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      clampEdges(gl);
      textures.push(texture);
    }
    this.store(id, {
      textures,
      mode: channels === 3 ? 1 : 0,
      rect,
      density: width / (rect.x1 - rect.x0),
      bytes: planes.byteLength,
    });
  }

  /** Fertiges Bild (JPG, PNG), schon richtig gedreht. */
  addBitmap(id: string, bitmap: ImageBitmap) {
    const gl = this.gl;
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, bitmap);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    clampEdges(gl);
    const rect = { x0: 0, y0: 0, x1: bitmap.width, y1: bitmap.height };
    this.store(id, { textures: [texture], mode: 2, rect, density: 1, bytes: bitmap.width * bitmap.height * 4 });
  }

  private store(id: string, layer: Layer) {
    this.remove(id);
    this.layers.set(id, layer);
    this.usedBytes += layer.bytes;
  }

  remove(id: string) {
    const layer = this.layers.get(id);
    if (!layer) return;
    for (const texture of layer.textures) this.gl.deleteTexture(texture);
    this.usedBytes -= layer.bytes;
    this.layers.delete(id);
  }

  clear() {
    for (const id of [...this.layers.keys()]) this.remove(id);
  }

  /** Zeichnet die Ebenen in der angegebenen Reihenfolge (grob zuerst, fein zuletzt). */
  draw(view: View, order: string[], stretch: Stretch | null) {
    const gl = this.gl;
    const { width, height } = this.canvas;
    gl.viewport(0, 0, width, height);
    gl.clearColor(0.031, 0.039, 0.067, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(this.program);
    const u = this.uniforms;
    gl.uniform3f(u.u_view!, view.scale, view.x, view.y);
    gl.uniform2f(u.u_canvas!, width, height);
    gl.uniform1i(u.u_r!, 0);
    gl.uniform1i(u.u_g!, 1);
    gl.uniform1i(u.u_b!, 2);
    gl.uniform1i(u.u_stretch!, stretch ? 1 : 0);
    const s = stretch ?? { shadows: [0, 0, 0], midtones: [0.5, 0.5, 0.5], highlights: [1, 1, 1] };
    gl.uniform3fv(u.u_shadows!, s.shadows);
    gl.uniform3fv(u.u_midtones!, s.midtones);
    gl.uniform3fv(u.u_highlights!, s.highlights);

    for (const id of order) {
      const layer = this.layers.get(id);
      if (!layer) continue;
      layer.textures.forEach((texture, index) => {
        gl.activeTexture(gl.TEXTURE0 + index);
        gl.bindTexture(gl.TEXTURE_2D, texture);
      });
      const { x0, y0, x1, y1 } = layer.rect;
      gl.uniform4f(u.u_rect!, x0, y0, x1, y1);
      gl.uniform1i(u.u_mode!, layer.mode);
      // Texel je Gerätepixel; über 1 wird verkleinert und mehrfach abgetastet.
      const minify = layer.density / view.scale;
      const texels = [(x1 - x0) * layer.density, (y1 - y0) * layer.density];
      const spread = layer.mode !== 2 && minify > 1.2 ? minify / 4 : 0;
      gl.uniform2f(u.u_spread!, spread / texels[0]!, spread / texels[1]!);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    }
  }

  dispose() {
    this.clear();
    this.gl.deleteProgram(this.program);
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}

function clampEdges(gl: WebGL2RenderingContext) {
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
}

function link(gl: WebGL2RenderingContext, vertex: string, fragment: string): WebGLProgram {
  const program = gl.createProgram();
  for (const [type, source] of [
    [gl.VERTEX_SHADER, vertex],
    [gl.FRAGMENT_SHADER, fragment],
  ] as const) {
    const shader = gl.createShader(type);
    if (!shader) throw new Error("Shader konnte nicht angelegt werden");
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      throw new Error(`Shader-Fehler: ${gl.getShaderInfoLog(shader)}`);
    }
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    throw new Error(`Shader-Fehler: ${gl.getProgramInfoLog(program)}`);
  }
  return program;
}
