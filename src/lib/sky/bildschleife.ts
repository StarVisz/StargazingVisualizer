// Bildschleife des Himmels: läuft, solange sich etwas ändert, und schläft sonst.

/** So lange läuft sie nach dem letzten Anlass weiter. Dann fällt ein Anlass, der erst Bilder später wirkt, nicht auf. */
const TAIL_MS = 500;
/**
 * Im Schlaf ein einzelnes Bild je Sekunde. Es holt fehlgeschlagene Kacheln nach (`TileLayer.retry`) und ist das Netz
 * unter allen Weckrufen: Fehlte einer, stünde der Himmel höchstens eine Sekunde und nicht für immer.
 */
const PULSE_MS = 1000;

export class FrameLoop {
  #frame: (now: number) => boolean;
  #running = false;
  #request = 0;
  #awakeUntil = 0;
  #pulse: ReturnType<typeof setInterval> | undefined;

  /** `frame` zeichnet ein Bild und sagt, ob gleich noch eins gebraucht wird. */
  constructor(frame: (now: number) => boolean) {
    this.#frame = frame;
  }

  start(): void {
    if (!this.#running) {
      this.#running = true;
      this.#pulse = setInterval(() => this.#ask(), PULSE_MS);
    }
    this.wake();
  }

  /** Danach kommt kein Bild mehr, bis `start` wieder ruft. */
  stop(): void {
    this.#running = false;
    clearInterval(this.#pulse);
    cancelAnimationFrame(this.#request);
    this.#request = 0;
  }

  /** Etwas hat sich geändert. Angehalten bleibt die Schleife trotzdem stehen, `start` zeichnet ohnehin neu. */
  wake(): void {
    this.#awakeUntil = performance.now() + TAIL_MS;
    this.#ask();
  }

  #ask(): void {
    if (this.#running && !this.#request) this.#request = requestAnimationFrame(this.#run);
  }

  #run = (): void => {
    this.#request = 0;
    const now = performance.now();
    // Ein Fehler in einem Bild darf die Schleife nicht anhalten.
    let more = true;
    try {
      more = this.#frame(now);
    } finally {
      if (more || now < this.#awakeUntil) this.#ask();
    }
  };
}
