// Titel, unter denen die deutsche Wikipedia ein Objekt oder einen Stern führt.

import type { Prepared } from "./prepare";

/** So viele Titel fragt `wikipedia_summary` je Klick höchstens ab. */
const MAX_TITLES = 4;

/** Wichtigster Titel zuerst, leer, wenn kein eindeutiger bekannt ist. */
export function wikipediaTitles(source: Prepared["source"]): string[] {
  const titles: string[] = [];
  if ("object" in source) {
    const { object } = source;
    if (object.name) titles.push(object.name);
    // Andere Kürzel wären mehrdeutig (B 352 ist auch eine Straße).
    for (const code of [object.code, ...object.aliases]) {
      const match = /^(M|NGC|IC|B)\s*(\d+)$/.exec(code.trim());
      if (!match) continue;
      const [, catalog, number] = match;
      titles.push(catalog === "M" ? `Messier ${number}` : catalog === "B" ? `Barnard ${number}` : `${catalog} ${number}`);
    }
  } else {
    // Eigennamen führen oft zu etwas anderem („Atlas“, „Maia“), „Gamma Cygni“ ist eindeutig.
    const { name, latinNames } = source.star;
    titles.push(...latinNames.slice(0, 2));
    if (/^[A-Za-zÄÖÜäöüß' -]+$/.test(name) && !/^[A-Z]{1,2} [A-Z][a-z]{2}$/.test(name)) titles.push(`${name} (Stern)`, name);
    titles.push(...latinNames.slice(2));
  }
  return [...new Set(titles)].slice(0, MAX_TITLES);
}
