// GLSL-Programme des Himmels. Farben werden als Bildschirmwerte gemischt, wie sie in den Dateien stehen.

/** `uView` dreht Himmelsrichtungen in den Blick: x nach rechts, y nach oben, z zum Betrachter hin sichtbar. */
const PROJECT = `
uniform mat3 uView;
uniform vec2 uScale;
vec4 place(vec3 sky) {
  vec3 p = uView * sky;
  // Die abgewandte Seite landet außerhalb des Bildes, sonst läge sie spiegelverkehrt darüber.
  return vec4(p.xy * uScale, 0.0, 1.0);
}`;

export const FULLSCREEN_VERTEX = `#version 300 es
out vec2 vClip;
void main() {
  vClip = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
  gl_Position = vec4(vClip, 0.0, 1.0);
}`;

/**
 * Milchstraße in Plattkarte: RA 0h in der Mitte, RA wächst nach links. Nah dran geht die Karte in eine weichgezeichnete,
 * dunklere Fassung über, sonst wären ihre Pixel zu sehen.
 */
export const MILKY_WAY_FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D uMap;
uniform mat3 uBack;
uniform vec2 uInverse;
uniform float uDetail;
uniform bool uReady;
uniform vec3 uNight;
in vec2 vClip;
out vec4 color;
const float PI = 3.141592653589793;

vec4 weights(float t) {
  float s = 1.0 - t;
  return vec4(s * s * s, 3.0 * t * t * t - 6.0 * t * t + 4.0, 3.0 * s * s * s - 6.0 * s * s + 4.0, t * t * t) / 6.0;
}

// Kubisch geglättet mit vier Abfragen, damit auch starke Vergrößerung keine Kästchen zeigt
vec3 soft(vec2 uv, float level) {
  vec2 size = vec2(textureSize(uMap, int(level)));
  vec2 at = uv * size - 0.5;
  vec2 base = floor(at);
  vec4 wx = weights(at.x - base.x);
  vec4 wy = weights(at.y - base.y);
  vec2 gx = vec2(wx.x + wx.y, wx.z + wx.w);
  vec2 gy = vec2(wy.x + wy.y, wy.z + wy.w);
  vec2 hx = (base.x + vec2(-0.5 + wx.y / gx.x, 1.5 + wx.w / gx.y)) / size.x;
  vec2 hy = (base.y + vec2(-0.5 + wy.y / gy.x, 1.5 + wy.w / gy.y)) / size.y;
  return (textureLod(uMap, vec2(hx.x, hy.x), level).rgb * gx.x + textureLod(uMap, vec2(hx.y, hy.x), level).rgb * gx.y) * gy.x
       + (textureLod(uMap, vec2(hx.x, hy.y), level).rgb * gx.x + textureLod(uMap, vec2(hx.y, hy.y), level).rgb * gx.y) * gy.y;
}

void main() {
  vec2 p = vClip * uInverse;
  float r = dot(p, p);
  // Vor dem Ausstieg rechnen: Ableitungen gelten nur, wenn auch die Nachbarpixel so weit kommen.
  vec3 d = uBack * vec3(p, sqrt(max(1.0 - r, 0.0)));
  vec3 dx = dFdx(d), dy = dFdy(d);
  if (r > 1.0 || !uReady) {
    color = vec4(uNight, 1.0);
    return;
  }
  vec2 uv = vec2(0.5 - atan(d.y, d.x) / (2.0 * PI), 0.5 - asin(clamp(d.z, -1.0, 1.0)) / PI);
  // Ableitungen aus der Richtung statt aus uv: Bei RA 12h springt uv, das gäbe eine sichtbare Naht.
  float flat2 = max(dot(d.xy, d.xy), 1e-8);
  float rim = sqrt(max(1.0 - d.z * d.z, 1e-8));
  vec2 gx = vec2(-(d.x * dx.y - d.y * dx.x) / flat2 / (2.0 * PI), -dx.z / rim / PI);
  vec2 gy = vec2(-(d.x * dy.y - d.y * dy.x) / flat2 / (2.0 * PI), -dy.z / rim / PI);
  vec3 fine = textureGrad(uMap, uv, gx, gy).rgb;
  color = vec4(uDetail >= 1.0 ? fine : mix(soft(uv, 3.0) * 0.7, fine, uDetail), 1.0);
}`;

/** Sterne als runde Lichtpunkte in Bildschirmgröße: bei jedem Zoom scharf. */
export const STAR_VERTEX = `#version 300 es
precision highp float;
precision highp int;
layout(location = 0) in uvec2 aPlace;
layout(location = 1) in uvec2 aLight;
uniform float uLimit;
uniform float uRatio;
out vec3 vColor;
out float vSigma;
out float vAmplitude;
out float vHalo;
${PROJECT}
const float PI = 3.141592653589793;

// Farbindex BP-RP → Temperatur (Mucciarelli u. a. 2021) → Farbe eines Schwarzen Strahlers. Die Kurven sind an die
// eigene Rechnung angepasst: Plancksches Strahlungsgesetz, CIE-1931-Normalbeobachter, sRGB, hellster Kanal auf 1.
// Größte Abweichung 0,002. Über 6520 K ist Blau am hellsten, darunter Rot.
vec3 starColor(float index) {
  float t = clamp(5040.0 / (0.4929 + 0.5092 * index - 0.0353 * index * index), 2300.0, 30000.0);
  float m = 10000.0 / t;
  if (m < 1.5334) {
    float r = ((0.0037 * m + 0.0884) * m + 0.1273) * m + 0.5843;
    float g = ((-0.0045 * m + 0.0606) * m + 0.1032) * m + 0.693;
    return vec3(min(r, 1.0), min(g, 1.0), 1.0);
  }
  float g = ((-0.0003 * m + 0.014) * m - 0.2026) * m + 1.2564;
  float b = ((-0.0083 * m + 0.116) * m - 0.7277) * m + 1.8728;
  return vec3(1.0, clamp(g, 0.0, 1.0), clamp(b, 0.0, 1.0));
}

void main() {
  float magnitude = float(aLight.x) / 1000.0 - 2.0;
  float ra = float(aPlace.x) / 4294967296.0 * 2.0 * PI;
  float dec = float(aPlace.y) / 4294967295.0 * PI - PI / 2.0;
  vec3 sky = vec3(cos(dec) * cos(ra), cos(dec) * sin(ra), sin(dec));
  if (magnitude > uLimit || (uView * sky).z <= 0.0) {
    gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
    gl_PointSize = 1.0;
    return;
  }
  gl_Position = place(sky);
  float light = pow(10.0, 0.4 * (uLimit - magnitude));
  vSigma = (0.5 + 0.23 * log(1.0 + light) / log(10.0)) * uRatio;
  // Neue Sterne blenden an der Grenze ein, statt aufzuspringen.
  vAmplitude = min(0.05 * pow(light, 0.8), 6.0) * smoothstep(0.0, 0.6, uLimit - magnitude);
  vHalo = smoothstep(40.0, 400.0, light);
  gl_PointSize = min(2.0 * ceil(vSigma * (3.2 + 7.0 * vHalo)) + 1.0, 96.0);
  float index = aLight.y == 65535u ? 0.8 : float(aLight.y) / 1000.0 - 2.0;
  vColor = pow(starColor(index), vec3(1.8));
}`;

export const STAR_FRAGMENT = `#version 300 es
precision highp float;
in vec3 vColor;
in float vSigma;
in float vAmplitude;
in float vHalo;
out vec4 color;
void main() {
  vec2 d = (gl_PointCoord - 0.5) * (2.0 * ceil(vSigma * (3.2 + 7.0 * vHalo)) + 1.0);
  float r = dot(d, d) / (vSigma * vSigma);
  // Der Lichthof läuft zum Rand des Quadrats rund aus, sonst bliebe ein Kästchen stehen.
  float rim = smoothstep(1.0, 0.45, 2.0 * length(gl_PointCoord - 0.5));
  float light = exp(-0.5 * r) + vHalo * rim * 0.012 * exp(-0.05 * r);
  color = vec4(pow(min(vColor * vAmplitude * light, 1.0), vec3(1.0 / 2.2)), 1.0);
}`;

/** Flächen am Himmel: Kacheln und Fotos. `uv` zählt von oben links. */
export const PATCH_VERTEX = `#version 300 es
precision highp float;
layout(location = 0) in vec3 aSky;
layout(location = 1) in vec2 aUv;
out vec2 vUv;
out float vDepth;
${PROJECT}
void main() {
  vUv = aUv;
  vDepth = (uView * aSky).z;
  gl_Position = place(aSky);
}`;

export const PATCH_FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D uImage;
uniform float uOpacity;
in vec2 vUv;
in float vDepth;
out vec4 color;
void main() {
  if (vDepth <= 0.0) discard;
  color = texture(uImage, vUv) * uOpacity;
}`;

/** Legt den fertigen Fotohimmel als Ganzes über Milchstraße und Sterne. */
export const LAYER_FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D uImage;
uniform float uOpacity;
in vec2 vClip;
out vec4 color;
void main() {
  color = texture(uImage, vClip * 0.5 + 0.5) * uOpacity;
}`;
