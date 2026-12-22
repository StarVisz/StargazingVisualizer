// Sammelt die Lizenztexte aller Bibliotheken, die im Programm stecken.
//
//   node werkzeuge/lizenzen-bauen.mjs             schreibt src/lib/lizenzen/lizenzen.json (App) und LIZENZEN.txt (Installer)
//   node werkzeuge/lizenzen-bauen.mjs --pruefen   ändert nichts, bricht ab, wenn die Dateien nicht zu den Paketen passen
//
// `pnpm build` ruft die Prüfung auf. Ein neues Paket ohne bekannte oder mit unpassender Lizenz (GPL) hält damit jeden
// Build an, nicht erst die Weitergabe.

import { execFileSync, execSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const folder = path.join(root, "src", "lib", "lizenzen");
const extra = (name) => path.join(import.meta.dirname, "lizenztexte", name);

const ALLOWED = new Set([
  "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "0BSD", "ISC", "Zlib",
  "Unicode-3.0", "Unlicense", "CC0-1.0", "MPL-2.0", "OFL-1.1", "CC-BY-4.0",
]);

/** Pakete, die ihren Lizenztext nicht mitliefern. Die Texte stammen aus dem Repo des jeweiligen Projekts. */
const MISSING = [
  [/^webview2-com(-macros|-sys)?$/, [extra("webview2-com.txt")]],
  [/^profiling(-procmacros)?$/, [extra("profiling.txt")]],
  [/^zune-inflate$/, [extra("zune-image.txt")]],
  [/^alloc-stdlib$/, ["alloc-no-stdlib"]],
  // MPL-2.0 und Apache-2.0 nennen im Text keinen Urheber, der Wortlaut ist überall derselbe.
  [/^selectors$/, ["cssparser"]],
  [/^seiza$/, ["sync_wrapper", extra("seiza.txt")]],
  [/^seiza-/, ["sync_wrapper"]],
  [/^(is-reference|locate-character)$/, [extra("rich-harris.txt")]],
  [/^murmurhash-js$/, [extra("murmurhash-js.txt")]],
  [/^@tauri-apps\/plugin-/, [extra("tauri.txt")]],
];

/** Was außer den Paketen selbst im Programm landet. */
const BUNDLED = [
  {
    name: "Rust-Standardbibliothek", version: "", license: "MIT OR Apache-2.0", url: "https://github.com/rust-lang/rust",
    files: [extra("rust.txt")],
  },
  {
    name: "Microsoft Edge WebView2 SDK (Loader)", version: "1.0.3650.58", license: "BSD-3-Clause",
    url: "https://www.nuget.org/packages/Microsoft.Web.WebView2", files: [extra("webview2-sdk.txt")],
  },
  // Zwei Funktionen in src/lib/sky/healpix.ts sind danach geschrieben.
  {
    name: "HEALPix (healpix_bare)", version: "1.0", license: "BSD-3-Clause", url: "https://healpix.sourceforge.io/",
    files: [extra("healpix-bare.txt")],
  },
  // Baustein des Installers, den Tauri beilegt.
  {
    name: "nsis-tauri-utils", version: "", license: "MIT OR Apache-2.0", url: "https://github.com/tauri-apps/nsis-tauri-utils",
    files: [extra("nsis-tauri-utils.txt")],
  },
];

/** `folders`: Ordner der Rust-Pakete, von denen ein gleichlautender Text stammen darf. */
function missingTexts(name, folders = new Map()) {
  const sources = MISSING.find(([pattern]) => pattern.test(name))?.[1] ?? [];
  return sources.flatMap((from) => (path.isAbsolute(from) ? [from] : folders.has(from) ? licenseFiles(folders.get(from)) : []));
}

/** Manche Pakete legen nur einen Verweis bei. Verlangt ist der Text selbst. */
const FULL_TEXT = new RegExp(
  [
    "Permission is hereby granted", "Permission to use, copy, modify", "Apache License\\s+Version 2\\.0", "Redistribution and use in source",
    "Mozilla Public License Version 2\\.0", "SIL OPEN FONT LICENSE", "UNICODE LICENSE V3", "CC0 1\\.0 Universal", "This is free and unencumbered",
    "This software is provided 'as-is'",
  ].join("|"),
  "i",
);
const isFull = (file) => FULL_TEXT.test(fs.readFileSync(file, "utf8"));

const LICENSE_FILE = /^(licen[sc]es?|copying|copyright|notice|unlicense)([-_.].*)?$/i;

function licenseFiles(directory) {
  return fs
    .readdirSync(directory, { withFileTypes: true })
    .filter((entry) => LICENSE_FILE.test(entry.name) && !/\.(rs|js|ts|html)$/i.test(entry.name))
    .flatMap((entry) => {
      const full = path.join(directory, entry.name);
      return entry.isDirectory() ? fs.readdirSync(full).map((name) => path.join(full, name)) : [full];
    })
    .sort();
}

/** `MIT OR (Apache-2.0 AND Zlib)`: Bei OR reicht eine erlaubte Lizenz, bei AND braucht es alle. */
function allowed(expression) {
  const tokens = expression.replaceAll("/", " OR ").match(/\(|\)|[^\s()]+/g) ?? [];
  let at = 0;
  const single = () => {
    if (tokens[at] === "(") {
      at += 1;
      const inner = either();
      return tokens[at++] === ")" && inner;
    }
    let name = tokens[at++] ?? "";
    if (tokens[at] === "WITH") {
      name += ` WITH ${tokens[at + 1]}`;
      at += 2;
    }
    return ALLOWED.has(name);
  };
  const both = () => {
    let ok = single();
    while (tokens[at] === "AND") {
      at += 1;
      ok = single() && ok;
    }
    return ok;
  };
  const either = () => {
    let ok = both();
    while (tokens[at] === "OR") {
      at += 1;
      ok = both() || ok;
    }
    return ok;
  };
  return tokens.length > 0 && either() && at === tokens.length;
}

function rustPackages() {
  const args = ["metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"];
  const meta = JSON.parse(execFileSync("cargo", args, { cwd: root, maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "ignore"] }));
  const byId = new Map(meta.packages.map((entry) => [entry.id, entry]));
  const nodes = new Map(meta.resolve.nodes.map((node) => [node.id, node]));
  const own = new Set(meta.workspace_members);
  const app = meta.workspace_members.find((id) => byId.get(id).name === "stargazing-visualizer");
  // Nur was ins Programm gelangt, ohne reine Bau- und Testabhängigkeiten.
  const seen = new Set();
  const open = [app];
  while (open.length) {
    const id = open.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const dep of nodes.get(id).deps) if (dep.dep_kinds.some(({ kind }) => kind === null)) open.push(dep.pkg);
  }
  const folders = new Map(meta.packages.map((entry) => [entry.name, path.dirname(entry.manifest_path)]));
  return [...seen]
    .filter((id) => !own.has(id))
    .map((id) => {
      const { name, version, license, manifest_path: manifest } = byId.get(id);
      const files = licenseFiles(path.dirname(manifest));
      // zstd selbst liegt als C-Quelltext im Paket und wird unter BSD benutzt, nicht unter der ebenfalls angebotenen GPL.
      if (name === "zstd-sys") files.push(path.join(path.dirname(manifest), "zstd", "LICENSE"));
      if (!files.some(isFull)) files.push(...missingTexts(name, folders));
      return { name, version, license: license ?? "", url: `https://crates.io/crates/${name}/${version}`, files };
    });
}

function npmPackages() {
  // Unter Windows ist pnpm ein Skript, das nur über die Shell startet.
  const listed = JSON.parse(execSync("pnpm licenses list --json --prod", { cwd: root, maxBuffer: 1 << 28 }));
  return Object.values(listed)
    .flat()
    .flatMap(({ name, versions, paths, license }) =>
      paths.map((directory, index) => {
        const files = licenseFiles(directory);
        return {
          name,
          version: versions[index] ?? versions[0],
          license,
          url: `https://www.npmjs.com/package/${name}`,
          files: files.some(isFull) ? files : [...files, ...missingTexts(name)],
        };
      }),
    );
}

const problems = [];
const texts = [];
const known = new Map();
function textIndex(file) {
  const text = fs.readFileSync(file, "utf8").replace(/^\uFEFF/, "").replaceAll("\r\n", "\n").replace(/[^\S\n]+$/gm, "").trim();
  const key = text.replace(/\s+/g, " ");
  if (!known.has(key)) {
    known.set(key, texts.length);
    texts.push(text);
  }
  return known.get(key);
}

const order = (a, b) => (a.name.toLowerCase() < b.name.toLowerCase() ? -1 : a.name.toLowerCase() > b.name.toLowerCase() ? 1 : a.version < b.version ? -1 : 1);
const packages = [...BUNDLED, ...rustPackages(), ...npmPackages()].sort(order).map(({ name, version, license, url, files }) => {
  if (!allowed(license)) problems.push(`${name} ${version}: Lizenz „${license || "keine Angabe"}“ ist nicht freigegeben (ALLOWED)`);
  if (!files.some(isFull)) problems.push(`${name} ${version}: kein vollständiger Lizenztext (MISSING ergänzen)`);
  // Bei CC BY genügt der Hinweis auf Urheber und Lizenz statt des ganzen Texts, der muss aber dabei sein.
  if (license?.includes("CC-BY-4.0") && !files.some((file) => /CC BY 4\.0/.test(fs.readFileSync(file, "utf8"))))
    problems.push(`${name} ${version}: Hinweis nach CC BY 4.0 fehlt (MISSING ergänzen)`);
  return { name, version, license, url, texts: [...new Set(files.map(textIndex))] };
});

if (problems.length) {
  console.error(`Lizenzen: ${problems.length} Probleme\n${problems.join("\n")}`);
  process.exit(1);
}

const line = "=".repeat(100);
const mpl = packages.filter(({ license }) => /MPL-2\.0/.test(license));
const plain = [
  "Stargazing: Lizenzen der enthaltenen Bibliotheken",
  "",
  "Die App selbst steht unter der MIT-Lizenz (LICENSE). Bilder und Kataloge des Himmels haben eigene Bedingungen,",
  "mehrere davon nur für nicht-kommerzielle Nutzung (ATTRIBUTIONS.md).",
  "",
  `Unter der MPL-2.0 stehen ${mpl.map(({ name }) => name).join(", ")}. Sie sind unverändert enthalten,`,
  "ihr Quelltext liegt unter den Adressen in der Liste.",
  "",
  line,
  ...packages.map(({ name, version, license, url, texts: own }) =>
    `${[name, version].filter(Boolean).join(" ")}\n    ${license}\n    ${url}\n    Text ${own.map((index) => index + 1).join(", ")}`,
  ),
  ...texts.flatMap((text, index) => [line, `Text ${index + 1}`, line, text]),
  "",
].join("\n");
const outputs = [
  ["lizenzen.json", `${JSON.stringify({ packages, texts })}\n`],
  ["LIZENZEN.txt", plain],
];

const read = (name) => (fs.existsSync(path.join(folder, name)) ? fs.readFileSync(path.join(folder, name), "utf8").replaceAll("\r\n", "\n") : "");
const outdated = outputs.filter(([name, content]) => read(name) !== content);
const summary = `${packages.length} Bibliotheken, ${texts.length} verschiedene Texte`;
if (process.argv.includes("--pruefen")) {
  if (outdated.length) {
    console.error("Die Lizenztexte passen nicht zu den Paketen. Bitte node werkzeuge/lizenzen-bauen.mjs ausführen.");
    process.exit(1);
  }
  console.log(`Lizenzen geprüft: ${summary}`);
} else {
  fs.mkdirSync(folder, { recursive: true });
  for (const [name, content] of outputs) fs.writeFileSync(path.join(folder, name), content);
  console.log(`Lizenzen geschrieben: ${summary}`);
}
