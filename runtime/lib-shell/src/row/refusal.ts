/**
 * Tells a person that an action did nothing, or that a value from it is lost,
 * until a later one succeeds.
 */

import type { EventOutcome, NotKept } from "@commonfabric/client/protocol";

/** What the message needs of its element. */
type Alert = Pick<Element, "remove" | "setAttribute" | "textContent">;

/** What the message needs to know of an outcome. */
type Settled = Pick<EventOutcome, "clientEventId" | "kind"> & {
  readonly notKept?: NotKept;
};

/** Names the fields that the server named, and never the values. */
function notKeptMessage({ fields, others }: NotKept): string {
  const lost = fields.map((field) => `"${field}"`);
  if (others) lost.push("something else you entered or changed here");
  const last = lost.pop();
  const what = !fields.length
    ? "Something you entered or changed here is"
    : lost.length
    ? `${lost.join(", ")} and ${last} are`
    : `${last} is`;
  return `${what} not kept. The card you used runs an earlier version of its pattern.`;
}

/** The message about the last action that failed, above the view it belongs to. */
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
   * away. An event that committed without one of its values puts a message
   * about that in its place.
   */
  settle(outcome: Settled): void {
    if (outcome.kind === "busy") return;
    const madeAt = this.#made.get(outcome.clientEventId);
    this.#made.delete(outcome.clientEventId);
    if (outcome.notKept) return this.show(notKeptMessage(outcome.notKept));
    if (outcome.kind !== "committed" || madeAt === undefined) return;
    if (madeAt > this.#shownAt) this.remove();
  }

  /** Removes the message, for example when its view closes. */
  remove(): void {
    this.#alert.remove();
  }
}
