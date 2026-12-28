/**
 * Tells a person that an action did nothing, or that a value from it is lost,
 * until the next press or a later success.
 */

import type { EventOutcome, NotKept } from "@commonfabric/client/protocol";

import type { Notice } from "./notice.ts";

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

/** The order of invocations distinguishes edits made in the same millisecond. */
type Made = { at: number; order: number };

/** The message about the last refused action of a view. */
export class RefusalNotice {
  readonly #notice: Notice;

  /** When the person made each event that has no outcome yet. */
  readonly #made = new Map<string, Made>();
  #order = 0;
  #shownAt = 0;
  /** When the person made the edit that the message says was lost. */
  #lostAt?: Made;

  /** Constructs an instance that shows its message with `notice`. */
  constructor(notice: Notice) {
    this.#notice = notice;
  }

  /** Shows a message in place of the one before it. */
  show(message: string): void {
    this.#shownAt = Date.now();
    this.#lostAt = undefined;
    this.#notice.show(message);
  }

  /** Notes when the person made an event. */
  made(clientEventId: string, atMs: number): void {
    this.#made.set(clientEventId, { at: atMs, order: ++this.#order });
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
    if (outcome.kind !== "committed") return;
    if (outcome.notKept) {
      // Both edits can precede both replies. Show the later edit's loss.
      if (madeAt) {
        const last = this.#lostAt;
        if (last && last.at === madeAt.at) {
          if (madeAt.order <= last.order) return;
        } else if (madeAt.at <= (last?.at ?? this.#shownAt)) {
          return;
        }
      }
      this.show(notKeptMessage(outcome.notKept));
      this.#lostAt = madeAt;
    } else if (madeAt && madeAt.at > this.#shownAt) {
      this.hide();
    }
  }

  /** Removes the message, for example when its view closes. */
  hide(): void {
    this.#lostAt = undefined;
    this.#notice.hide();
  }
}
