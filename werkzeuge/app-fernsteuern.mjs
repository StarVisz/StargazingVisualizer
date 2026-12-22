// Startet die gebaute App, steuert sie über das Chrome DevTools Protocol und macht Screenshots.
//
//   node werkzeuge/app-fernsteuern.mjs <auftrag.mjs> [--daten <ordner>] [--kataloge <ordner>] [--bilder <ordner>] [--exe <datei>]
//
// Der Auftrag exportiert `default async ({ ev, wait, shot, click, sleep, cmd, daten, pid }) => { … }`.
// `--daten` lenkt Datenbank und Vorschauen um (STARGAZING_DATA). Ohne diese Angabe läuft die App mit dem
// echten Index des Nutzers: dann nichts verändern. Mit `--daten` benutzt die App die schon geladenen Kataloge des
// Nutzers (nur lesend), außer `--kataloge` nennt einen anderen Ordner, z. B. einen leeren, um das Laden zu prüfen.
// Vorher bauen: `pnpm tauri build --no-bundle`. `--exe` nimmt eine andere Fassung.
//
// Die Prüf-Fassung `stargazing-pruefung.exe` hat eine eigene Kennung und damit ein eigenes WebView-Profil. Sie läuft
// neben der App des Nutzers, aber nur mit `--daten`, sonst schrieben zwei Fassungen in denselben Index. Bauen:
//   CARGO_TARGET_DIR=target/pruefung pnpm tauri build --no-bundle --config src-tauri/tauri.pruefung.conf.json
//
// Läuft dieselbe Fassung schon, bricht das Skript ab, denn eine zweite Instanz holt nur das offene Fenster nach vorn.

import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

const root = path.resolve(import.meta.dirname, "..");
const PORT = 9555;

const args = process.argv.slice(2);
const option = (name) => {
  const index = args.indexOf(name);
  return index < 0 ? undefined : path.resolve(args.splice(index, 2)[1]);
};
const daten = option("--daten");
const kataloge =
  option("--kataloge") ?? (daten ? path.join(process.env.LOCALAPPDATA ?? "", "StargazingVisualizer", "kataloge") : undefined);
const bilder = option("--bilder") ?? path.join(os.tmpdir(), "stargazing-bilder");
const exe = option("--exe") ?? path.join(root, "target", "release", "stargazing-visualizer.exe");
const job = args[0];
if (!job || !fs.existsSync(exe)) {
  console.error(job ? `Erst bauen, es fehlt: ${exe}` : "Aufruf: node werkzeuge/app-fernsteuern.mjs <auftrag.mjs>");
  process.exit(2);
}
const program = path.basename(exe);
if (execFileSync("tasklist", ["/FI", `IMAGENAME eq ${program}`, "/FO", "CSV"]).includes(program)) {
  console.error("Die App läuft schon. Bitte erst schließen (nicht abschießen, sie könnte dem Nutzer gehören).");
  process.exit(2);
}
// Skripte mit `--daten` schreiben und löschen in diesem Ordner. Der echte Index darf es deshalb nie sein.
const real = path.join(process.env.LOCALAPPDATA ?? "", "StargazingVisualizer").toLowerCase();
if (daten && `${path.resolve(daten).toLowerCase()}${path.sep}`.startsWith(real + path.sep)) {
  console.error("--daten zeigt auf den echten Datenordner der App. Bitte eine Kopie angeben.");
  process.exit(1);
}
if (program !== "stargazing-visualizer.exe" && !daten) {
  console.error("Die Prüf-Fassung läuft nur mit --daten: Den echten Index benutzt vielleicht gerade die App des Nutzers.");
  process.exit(2);
}
fs.mkdirSync(bilder, { recursive: true });

const app = spawn(exe, [], {
  env: {
    ...process.env,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
    ...(daten ? { STARGAZING_DATA: daten } : {}),
    ...(kataloge ? { STARGAZING_KATALOGE: kataloge } : {}),
  },
  stdio: ["ignore", "inherit", "inherit"],
});

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const logs = new Set();
let code = 0;
let socket;
try {
  let page;
  for (let i = 0; i < 100 && !page; i++) {
    await sleep(100);
    const pages = await fetch(`http://127.0.0.1:${PORT}/json`).then((r) => r.json(), () => []);
    page = pages.find((target) => target.type === "page");
  }
  if (!page) throw new Error("Das App-Fenster hat sich nicht gemeldet");

  socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => ((socket.onopen = resolve), (socket.onerror = reject)));
  const pending = new Map();
  let nextId = 0;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    if (message.id) return pending.get(message.id)?.(message);
    if (message.method === "Runtime.exceptionThrown") {
      const details = message.params.exceptionDetails;
      logs.add(`Ausnahme: ${details.exception?.description ?? details.text}`);
    } else if (message.method === "Log.entryAdded" && message.params.entry.level === "error") {
      const { text, url = "" } = message.params.entry;
      logs.add(`Fehler: ${text.slice(0, 300)} ${url}`);
    }
  };
  const cmd = (method, params = {}) =>
    new Promise((resolve) => {
      const id = ++nextId;
      pending.set(id, resolve);
      socket.send(JSON.stringify({ id, method, params }));
    });
  /** Wertet JavaScript in der App aus und liefert das Ergebnis. */
  const ev = async (expression) => {
    const { result } = await cmd("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    // Abgelehnte Tauri-Befehle liefern reinen Text statt eines Fehlerobjekts.
    const { exception, text } = result.exceptionDetails ?? {};
    if (result.exceptionDetails) throw new Error(exception?.description ?? exception?.value ?? text);
    return result.result.value;
  };
  /** Wartet, bis der Ausdruck wahr ist. Wirft nach `ms` Millisekunden. */
  const wait = async (expression, ms = 20_000) => {
    const start = performance.now();
    while (performance.now() - start < ms) {
      if (await ev(`Boolean(${expression})`)) return Math.round(performance.now() - start);
      await sleep(50);
    }
    throw new Error(`Nicht eingetreten: ${expression}`);
  };
  const shot = async (name) => {
    const { result } = await cmd("Page.captureScreenshot", { format: "jpeg", quality: 86 });
    const file = path.join(bilder, name);
    fs.writeFileSync(file, Buffer.from(result.data, "base64"));
    console.log(`Bild: ${file}`);
  };
  /** Klickt das erste Element mit diesem Text. */
  const click = (selector, text) =>
    ev(`(() => {
      const found = [...document.querySelectorAll(${JSON.stringify(selector)})].find((e) => e.innerText.includes(${JSON.stringify(text)}));
      if (!found) throw new Error("Nicht gefunden: " + ${JSON.stringify(text)});
      found.click();
    })()`);

  for (const domain of ["Runtime", "Log", "Page"]) await cmd(`${domain}.enable`);
  const run = (await import(pathToFileURL(path.resolve(job)).href)).default;
  await run({ ev, wait, shot, click, sleep, cmd, daten, pid: app.pid });
} catch (error) {
  console.error(error.message);
  code = 1;
} finally {
  if (logs.size) console.log([...logs].join("\n"));
  socket?.close();
  app.kill();
  // Prüfskripte melden einen fehlgeschlagenen Punkt über `process.exitCode` und laufen weiter.
  setTimeout(() => process.exit(code || process.exitCode), 300);
}
