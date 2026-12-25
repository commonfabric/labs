/** Gives a sent text back to a component that empties itself when it sends. */

import type { RenderEvent } from "./change.ts";

/**
 * Texts whose sending has no result yet. A component that empties itself puts
 * a function named `restore` into the `detail` of its event.
 */
export class SentTexts {
  readonly #gestures = new WeakMap<RenderEvent, () => void>();
  readonly #events = new Map<string, () => void>();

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
  sent(gesture: RenderEvent, id: string): void {
    const restore = this.#gestures.get(gesture);
    if (!restore) return;
    this.#gestures.delete(gesture);
    this.#events.set(id, restore);
  }

  /** Forgets the text of an event that took effect. */
  committed(id: string): void {
    this.#events.delete(id);
  }

  /** Gives back the text of an event, or of a gesture that made none. */
  failed(key: RenderEvent | string): void {
    const texts: Pick<Map<unknown, () => void>, "get" | "delete"> =
      typeof key === "string" ? this.#events : this.#gestures;
    const restore = texts.get(key);
    texts.delete(key);
    restore?.();
  }
}
