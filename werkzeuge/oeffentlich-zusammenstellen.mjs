// Stellt die bereinigte Fassung für ein öffentliches Repo zusammen und prüft sie. Veröffentlicht nichts.
//
//   node werkzeuge/oeffentlich-zusammenstellen.mjs [Zielordner]      (Standard: target/oeffentlich)
//
// Genommen wird der letzte Commit, nicht der Arbeitsstand. Hinein kommt nur, was in ALLOWED steht: Plan, Aufträge,
// Recherche, Probebilder, Beads-Daten und der Git-Verlauf bleiben im privaten Repo. In Markdown-Dateien und
// der .gitignore fällt alles zwischen <!-- privat --> und <!-- /privat --> weg. Danach sucht das Skript nach Verbotenem und bricht bei Funden ab.

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const root = path.resolve(import.meta.dirname, "..");
const target = path.resolve(process.argv[2] ?? path.join(root, "target", "oeffentlich"));

const ALLOWED = [
  /^(crates|src|src-tauri|werkzeuge)\//,
  /^docs\/bilder\//,
  /^(AGENTS|README|ATTRIBUTIONS|IMPRESSUM)\.md$/,
  /^LICENSE$/,
  /^(Cargo\.(toml|lock)|package\.json|pnpm-lock\.yaml|rustfmt\.toml|tsconfig\.json|(svelte|vite)\.config\.(js|ts)|index\.html)$/,
  /^\.git(ignore|attributes)$/,
];
const IMAGES = /\.(jpe?g|png|webp|gif|ico|tiff?)$/i;
const IMAGE_FOLDERS = /^(docs\/bilder|src-tauri\/icons)\//;
const LICENSE_TEXTS = /^(src\/lib\/lizenzen|werkzeuge\/lizenztexte)\//;
const TEXTS = /(\.(rs|toml|lock|ts|js|mjs|svelte|css|html|json|ya?ml|sql|csv|txt|py|ps1|nsh|md)|^LICENSE|^\.git(ignore|attributes))$/;
/** Aufnahmedaten in Bildern: EXIF, XMP, IPTC und Textfelder in PNG können Ort, Gerät und Namen enthalten. */
const METADATA = /Exif\0|http:\/\/ns\.adobe\.com\/xap|Photoshop 3\.0|(?:tEXt|iTXt|zTXt|eXIf)/;

// Allerweltsnamen stehen auch so im Code („User-Agent“) und verraten nichts.
const account = process.env.USERNAME ?? "";
const user = /^(user|admin|administrator|test|dev|home|windows|pc)$/i.test(account) ? "" : account;
const FORBIDDEN = [
  ["Windows-Benutzerordner", /[\\/]Users[\\/](?!<|%|\.)[\w.-]+/i],
  ...(user ? [["Windows-Benutzername", new RegExp(`\\b${user.replace(/[^\w]/g, "\\$&")}\\b(?!/)`, "i")]] : []),
  // Die Adresse im Wortlaut des Skripts selbst zählt nicht.
  ["E-Mail-Adresse", /[\w.+-]+@(?!users\.noreply|2x\b|example\.)[\w-]+(?:\.[\w-]+)*\.[a-z]{2,}\b/i],
  ["Ordner des Nutzers", /Astro(?:Bilder|RawData)/],
  ["Ordner des Nutzers", /\b[DE]:[\\/]+(?:astro(?:bilder|rawdata)|dwarf2)\b/i],
  // Erfundene Kennungen in Tests beginnen mit 12345678 oder Nullen.
  ["Kennung eines Laufwerks", /Volume\{?(?!12345678-|00000000-)[0-9a-f]{8}-[0-9a-f]{4}-/i],
  ["Aufnahmeort", /SITEL(?:AT|ONG)\s*=\s*-?\d{1,3}\.\d{3,}/],
  // In Kommentaren im Code schaden solche Verweise nicht, in den Markdown-Dateien wären es tote Links.
  ["Verweis auf private Dokumente", /docs\/(?:PLAN|research|auftraege|proben|offene-lizenzfragen)/, /\.md$/],
  ["Beads", /\.beads\/|\bbd (?:ready|prime|remember|dolt)\b/],
  ["übersehene Markierung", /<!-- \/?privat -->/],
  ["fehlende Angabe", /\{\{|\}\}/, /\.md$/],
];

const git = (...args) => execFileSync("git", args, { cwd: root, maxBuffer: 1 << 28 });
if (fs.existsSync(target)) {
  if (fs.existsSync(path.join(target, ".git"))) {
    console.error(`${target} ist inzwischen ein Git-Repo und bleibt unangetastet. Bitte einen anderen Ordner nennen.`);
    process.exit(2);
  }
  // Nur einen Ordner ersetzen, den dieses Skript angelegt hat.
  if (!fs.existsSync(path.join(target, ".zusammengestellt")) && fs.readdirSync(target).length) {
    console.error(`${target} ist nicht leer und stammt nicht von diesem Skript. Bitte einen anderen Ordner nennen.`);
    process.exit(2);
  }
  fs.rmSync(target, { recursive: true });
}

const files = git("ls-tree", "-r", "--name-only", "-z", "HEAD").toString().split("\0").filter(Boolean);
const taken = files.filter((file) => ALLOWED.some((rule) => rule.test(file)));
const problems = [];
for (const file of taken) {
  let content = git("show", `HEAD:${file}`);
  if (file.endsWith(".md") || file === ".gitignore") {
    const text = content.toString("utf8").replace(/[^\S\n]*(?:# )?<!-- privat -->[\s\S]*?<!-- \/privat -->\n?/g, "");
    content = Buffer.from(text.replace(/\n{3,}/g, "\n\n"));
  }
  const destination = path.join(target, file);
  fs.mkdirSync(path.dirname(destination), { recursive: true });
  fs.writeFileSync(destination, content);
  if (IMAGES.test(file)) {
    if (!IMAGE_FOLDERS.test(file)) problems.push(`${file}: Bild außerhalb der freigegebenen Ordner`);
    const raw = content.toString("latin1");
    if (METADATA.test(raw) || (user && raw.includes(user))) problems.push(`${file}: Bild enthält Aufnahmedaten oder Text`);
    continue;
  }
  // Gepackte Texte (Ortsliste) durchsucht das Skript ausgepackt.
  const packed = file.endsWith(".gz");
  if (!TEXTS.test(packed ? file.slice(0, -3) : file)) {
    problems.push(`${file}: unbekannte Dateiart, lässt sich nicht durchsuchen`);
    continue;
  }
  if (file === "werkzeuge/oeffentlich-zusammenstellen.mjs") continue;
  // Fremde Lizenztexte: Copyright-Vermerke samt Adressen der Urheber müssen im Wortlaut bleiben.
  const license = LICENSE_TEXTS.test(file);
  (packed ? zlib.gunzipSync(content) : content)
    .toString("utf8")
    .split("\n")
    .forEach((line, index) => {
      for (const [what, pattern, only] of FORBIDDEN) {
        if (license && what === "E-Mail-Adresse") continue;
        if ((!only || only.test(file)) && pattern.test(line)) problems.push(`${file}:${index + 1}: ${what}: ${line.trim().slice(0, 140)}`);
      }
    });
}
for (const needed of ["LICENSE", "ATTRIBUTIONS.md", "README.md", "AGENTS.md", "IMPRESSUM.md"]) {
  if (!taken.includes(needed)) problems.push(`${needed} fehlt im letzten Commit`);
}
// § 18 MStV verlangt eine vollständige Anschrift.
if (taken.includes("IMPRESSUM.md") && !/^\d{5} \S/m.test(git("show", "HEAD:IMPRESSUM.md").toString())) problems.push("IMPRESSUM.md: Postleitzahl fehlt");
fs.writeFileSync(path.join(target, ".zusammengestellt"), `${git("rev-parse", "HEAD").toString().trim()}\n`);

console.log(`${taken.length} von ${files.length} Dateien nach ${target}`);
if (problems.length) {
  console.error(`\nNoch nicht veröffentlichbar, ${problems.length} Funde:\n${problems.join("\n")}`);
  process.exit(1);
}
console.log("Nichts Privates gefunden. Vor dem Hochladen bitte docs/bilder selbst ansehen und .zusammengestellt löschen.");
