/** Tells a person that an action did nothing, until a later one succeeds. */

import type { EventOutcome } from "@commonfabric/client/protocol";

/** What the message needs of its element. */
type Alert = Pick<
  HTMLElement,
  "isConnected" | "remove" | "setAttribute" | "showPopover" | "textContent"
>;

/** The message about the last refused action, above the view it belongs to. */
export class RefusalNotice<A extends Alert> {
  readonly #root: { prepend(alert: A): void };
  readonly #alert: A;
  readonly #onTop: boolean;

  /** When the person made each event that has no outcome yet. */
  readonly #made = new Map<string, number>();
  #shownAt = 0;

  /**
   * Constructs an instance that shows its message in `alert` within `root`.
   * With `onTop`, the browser draws the message over everything in the view,
   * whatever its position and size, and it takes no space in the layout.
   */
  constructor(
    root: { prepend(alert: NoInfer<A>): void },
    alert: A,
    onTop = false,
  ) {
    alert.setAttribute("role", "alert");
    if (onTop) alert.setAttribute("popover", "manual");
    this.#root = root;
    this.#alert = alert;
    this.#onTop = onTop;
  }

  /** Shows a message in place of the one before it. */
  show(message: string): void {
    this.#shownAt = Date.now();
    this.#alert.textContent = message;
    this.#root.prepend(this.#alert);
    // An element that moves or leaves the document is not on top anymore.
    if (this.#onTop && this.#alert.isConnected) this.#alert.showPopover();
  }

  /** Notes when the person made an event. */
  made(clientEventId: string, atMs: number): void {
    this.#made.set(clientEventId, atMs);
  }

  /**
   * Removes the message if an event committed that the person made after it
   * appeared. The answer to something that they did before does not take it
   * away.
   */
  settle(outcome: Pick<EventOutcome, "clientEventId" | "kind">): void {
    if (outcome.kind === "busy") return;
    const madeAt = this.#made.get(outcome.clientEventId);
    this.#made.delete(outcome.clientEventId);
    if (outcome.kind !== "committed" || madeAt === undefined) return;
    if (madeAt > this.#shownAt) this.remove();
  }

  /** Removes the message, for example when its view closes. */
  remove(): void {
    this.#alert.remove();
  }
}
