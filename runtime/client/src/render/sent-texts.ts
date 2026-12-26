/** Gives a sent text back to a component that empties itself when it sends. */

import type { RenderEvent } from "./change.ts";

/**
 * Texts whose sending has no result yet. A component that empties itself puts
 * a function named `restore` into the `detail` of its event.
 */
export class SentTexts {
  readonly #gestures = new WeakMap<RenderEvent, () => void>();

  /** Texts by event ID, with the subscription of the view that sent each. */
  readonly #events = new Map<string, { restore: () => void; subId: number }>();

  /** Remembers how the component of `event` takes its text back. */
  capture(gesture: RenderEvent, event: Event): void {
    const restore: unknown = event instanceof CustomEvent
      ? event.detail?.restore
      : undefined;
    if (typeof restore === "function") {
      this.#gestures.set(gesture, () => restore());
    }
  }

  /** Names the event that the core made for a gesture. */
  sent(gesture: RenderEvent, id: string, subId: number): void {
    const restore = this.#gestures.get(gesture);
    if (!restore) return;
    this.#gestures.delete(gesture);
    this.#events.set(id, { restore, subId });
  }

  /** Forgets the text of an event that took effect or shows no result. */
  forget(id: string): void {
    this.#events.delete(id);
  }

  /** Forgets the texts of a view that ends, whose events get no result. */
  retire(subId: number): void {
    for (const [id, text] of this.#events) {
      if (text.subId === subId) this.#events.delete(id);
    }
  }

  /** Gives back the text of an event, or of a gesture that made none. */
  failed(key: RenderEvent | string): void {
    const restore = typeof key === "string"
      ? this.#events.get(key)?.restore
      : this.#gestures.get(key);
    if (typeof key === "string") this.#events.delete(key);
    else this.#gestures.delete(key);
    restore?.();
  }
}
