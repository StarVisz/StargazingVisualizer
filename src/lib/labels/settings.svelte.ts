// Schalter der Beschriftung, über Neustarts hinweg gemerkt.

import type { Category } from "./engine";

const KEY = "beschriftung";

interface Stored {
  enabled: boolean;
  hidden: Category[];
}

function load(): Stored {
  try {
    const stored = JSON.parse(localStorage.getItem(KEY) ?? "null") as Partial<Stored> | null;
    return { enabled: stored?.enabled ?? true, hidden: Array.isArray(stored?.hidden) ? stored.hidden : [] };
  } catch {
    return { enabled: true, hidden: [] };
  }
}

class LabelSettings {
  enabled = $state(true);
  hidden = $state<Category[]>([]);

  constructor() {
    const stored = load();
    this.enabled = stored.enabled;
    this.hidden = stored.hidden;
  }

  toggle() {
    this.enabled = !this.enabled;
    this.save();
  }

  toggleCategory(category: Category) {
    this.hidden = this.hidden.includes(category)
      ? this.hidden.filter((other) => other !== category)
      : [...this.hidden, category];
    this.save();
  }

  private save() {
    localStorage.setItem(KEY, JSON.stringify({ enabled: this.enabled, hidden: this.hidden }));
  }
}

export const labelSettings = new LabelSettings();
