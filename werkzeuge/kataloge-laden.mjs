// Lädt die Objektkataloge nach %LOCALAPPDATA%\StargazingVisualizer\kataloge und prüft sie mit SHA-256.
//
//   node werkzeuge/kataloge-laden.mjs
//
// Für die Entwicklung, die App lädt sie beim ersten Start auch selbst. Die Adressen enthalten die Prüfsumme, es kommt also
// immer genau der Stand, mit dem die App getestet wurde (catalog-bundle-v4 vom 2026-12-11, rund 380 MB).
// Neuere Stände: https://downloads.seiza.fyi/data/v4/manifest.json

import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const FILES = [
  ["objects.bin", "cf5a0f1ec6830ad2cd828d8657088df7abaf6a148e57495dbc690d1add6d09f7"],
  ["object-distances.bin", "f70ebd2d325bf2d067e7eaaced4e44c96e94de130bfbc22415f1fcba82aea772"],
  ["stars-lite-tycho2.bin", "9fdf3ce736cf6602ad676d3b50a673a25c0843358241c07ad617fcd05a6f1b1b"],
  ["stars-lite-tycho2.ids.bin", "77e8b8c1cb9354d7f9427f79194297e22830548568876030ab5bada837279689"],
];

const folder = path.join(process.env.STARGAZING_DATA ?? path.join(process.env.LOCALAPPDATA, "StargazingVisualizer"), "kataloge");
fs.mkdirSync(folder, { recursive: true });

const checksum = async (file) => {
  const hash = createHash("sha256");
  for await (const chunk of fs.createReadStream(file)) hash.update(chunk);
  return hash.digest("hex");
};

for (const [name, sha256] of FILES) {
  const target = path.join(folder, name);
  if (fs.existsSync(target) && (await checksum(target)) === sha256) {
    console.log(`${name}: schon da, Prüfsumme stimmt`);
    continue;
  }
  const response = await fetch(`https://downloads.seiza.fyi/data/v4/artifacts/${sha256}/${name}`);
  if (!response.ok) throw new Error(`${name}: Server antwortet mit ${response.status}`);
  const partial = `${target}.teil`;
  await fs.promises.writeFile(partial, response.body);
  if ((await checksum(partial)) !== sha256) throw new Error(`${name}: Prüfsumme falsch, Datei verworfen`);
  fs.renameSync(partial, target);
  console.log(`${name}: geladen und geprüft`);
}
