// Tasten in Dialogen. Mehrere Stellen der App hören am Fenster auf Tasten (Zurück zur Bibliothek, Kürzel im
// Betrachter). Ein offener Dialog fängt Escape deshalb ab, bevor sie drankommen.

const TEXT_FIELD = 'textarea, select, input:not([type="radio"]):not([type="checkbox"]):not([type="range"])';

/**
 * Für `<svelte:window onkeydowncapture>` eines Dialogs: Escape schließt ihn. Aus einem Textfeld oder einer Auswahlliste
 * führt es erst heraus, damit Getipptes nicht mit dem Dialog verschwindet.
 */
export function dialogKey(event: KeyboardEvent, close: () => void): void {
  if (event.key !== "Escape") return;
  event.stopImmediatePropagation();
  const field = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>(TEXT_FIELD) : null;
  if (field) field.blur();
  else close();
}

/** Liegt ein Dialog über der Seite? Dann gelten ihre Tastenkürzel nicht. */
export const dialogOpen = (): boolean => document.querySelector('[aria-modal="true"]') !== null;

/** Größe nur setzen, wenn sie sich ändert: Jede Zuweisung legt den ganzen Bildpuffer neu an, im Druck rund 70 MB. */
export function sizeCanvas(canvas: HTMLCanvasElement, width: number, height: number): void {
  if (canvas.width !== width) canvas.width = width;
  if (canvas.height !== height) canvas.height = height;
}
