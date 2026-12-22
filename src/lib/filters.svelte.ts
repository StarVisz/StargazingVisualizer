import { title } from "./app.svelte";
import type { Project } from "./types";

type KindFilter = "alle" | "nebel" | "galaxien" | "haufen" | "sterne" | "sonnensystem";
type ShowFilter = "alle" | "offen" | "abgeschlossen" | "dualband" | "breitband" | "archiv" | "lokal" | "ohnebild";
type Sort = "neu" | "name" | "belichtung" | "groesse";

const NEBULAE = ["nebula", "hii-region", "planetary-nebula", "supernova-remnant", "dark-nebula", "cluster-nebula"];
const CLUSTERS = ["open-cluster", "globular-cluster", "association"];
const STARS = ["star", "double-star"];

/** Bleibt beim Wechsel zwischen den Bereichen erhalten. */
class LibraryFilters {
  text = $state("");
  kind = $state<KindFilter>("alle");
  show = $state<ShowFilter>("alle");
  sort = $state<Sort>("neu");
  grouped = $state(false);

  reset() {
    this.text = "";
    this.kind = "alle";
    this.show = "alle";
  }

  ofKind(project: Project, kind: KindFilter): boolean {
    if (kind === "alle") return true;
    if (kind === "sonnensystem") return project.kind === "solarsystem";
    if (project.kind === "solarsystem" || !project.object) return false;
    const code = project.object.kind;
    switch (kind) {
      case "nebel":
        return NEBULAE.includes(code);
      case "galaxien":
        return code === "galaxy";
      case "haufen":
        return CLUSTERS.includes(code);
      case "sterne":
        return STARS.includes(code);
    }
  }

  apply(projects: Project[]): Project[] {
    const words = simplify(this.text).split(" ").filter(Boolean);
    const compact = this.text.toLowerCase().replace(/[^a-z0-9]/g, "");
    return projects
      .filter((project) => this.ofKind(project, this.kind) && this.#shown(project))
      .filter((project) => {
        if (!words.length) return true;
        const object = project.object;
        const text = simplify([project.name, title(project).name, object?.kindLabel, object?.constellation].join(" "));
        // "ngc7000" soll "NGC 7000" finden.
        const codes = [object?.code, ...(object?.aliases ?? []), project.objectCode].map((code) =>
          (code ?? "").toLowerCase().replace(/[^a-z0-9]/g, ""),
        );
        // Kurze Wörter nur am Wortanfang, sonst fände „C 9“ auch „NGC 2419“.
        const found = words.every((word) => ` ${text}`.includes(word.length < 3 ? ` ${word}` : word));
        return found || (compact.length > 1 && codes.some((code) => code.startsWith(compact)));
      })
      .sort(ORDER[this.sort]);
  }

  #shown(project: Project): boolean {
    const uses = (filter: string) => project.exposure.byFilter.some((entry) => entry.filter.toUpperCase() === filter);
    switch (this.show) {
      case "offen":
        return project.status === "open";
      case "abgeschlossen":
        return project.status === "done";
      case "dualband":
        return uses("LP");
      case "breitband":
        return uses("IRCUT") || uses("ASTRO");
      case "archiv":
        return ["archived", "both", "offline"].includes(project.lights);
      case "lokal":
        return ["local", "both"].includes(project.lights);
      case "ohnebild":
        return !hasFinishedImage(project);
      default:
        return true;
    }
  }
}

export const hasFinishedImage = ({ mainImage }: Project) =>
  mainImage !== null && mainImage.role !== "stack" && mainImage.role !== "masterstack";

const byName = (a: Project, b: Project) => title(a).name.localeCompare(title(b).name, "de");
const ORDER: Record<Sort, (a: Project, b: Project) => number> = {
  neu: (a, b) => b.changedMs - a.changedMs || byName(a, b),
  name: byName,
  belichtung: (a, b) => b.exposure.seconds - a.exposure.seconds || byName(a, b),
  groesse: (a, b) => b.libraryBytes + b.archiveBytes - (a.libraryBytes + a.archiveBytes) || byName(a, b),
};

/** Kleinbuchstaben ohne Akzente, damit „rosetten“ und „Rosetten“ gleich sind. */
const simplify = (text: string) =>
  text
    .toLowerCase()
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[^a-z0-9]+/g, " ")
    .trim();

export const filters = new LibraryFilters();
