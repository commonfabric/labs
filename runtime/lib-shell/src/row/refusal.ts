/** Tells a person that an action did nothing, or why a view is not there. */

import {
  type Bound,
  type EventOutcome,
  viewRefusalMessage,
} from "@commonfabric/client/protocol";

/** What the message needs of its element. */
type Alert = Pick<Element, "remove" | "setAttribute" | "textContent">;

/** The message about the last refused action, above the view it belongs to. */
export class RefusalNotice<A extends Alert> {
  readonly #root: { prepend(alert: A): void };
  readonly #alert: A;

  /** When the person made each event that has no outcome yet. */
  readonly #made = new Map<string, number>();
  #shownAt = 0;

  /** Constructs an instance that shows its message in `alert` within `root`. */
  constructor(root: { prepend(alert: NoInfer<A>): void }, alert: A) {
    alert.setAttribute("role", "alert");
    this.#root = root;
    this.#alert = alert;
  }

  /** Shows a message in place of the one before it. */
  show(message: string): void {
    this.#shownAt = Date.now();
    this.#alert.textContent = message;
    this.#root.prepend(this.#alert);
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

/** The message in the place of a view that needs more than the server allows. */
export class LimitNotice<A extends Alert & Pick<Element, "isConnected">> {
  readonly #root: { prepend(status: A): void };
  readonly #status: A;

  /** Constructs an instance that shows its message in `status` within `root`. */
  constructor(root: { prepend(status: NoInfer<A>): void }, status: A) {
    status.setAttribute("role", "status");
    this.#root = root;
    this.#status = status;
  }

  /** Whether the page has the message now. */
  get shown(): boolean {
    return this.#status.isConnected;
  }

  /** Names the limit that the view reached. */
  show(bound: Bound): void {
    this.#status.textContent = viewRefusalMessage(bound);
    this.#root.prepend(this.#status);
  }

  /**
   * Removes the message once the server has answered. If the answer is another
   * refusal, the message is shown again.
   */
  update(loading: boolean): void {
    if (!loading) this.remove();
  }

  /** Removes the message, for example when its view closes. */
  remove(): void {
    this.#status.remove();
  }
}
