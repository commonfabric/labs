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

/** The message about the last refused action of a view. */
export class RefusalNotice {
  readonly #notice: Notice;

  /** When the person made each event that has no outcome yet. */
  readonly #made = new Map<string, number>();
  #shownAt = 0;

  /** Constructs an instance that shows its message with `notice`. */
  constructor(notice: Notice) {
    this.#notice = notice;
  }

  /** Shows a message in place of the one before it. */
  show(message: string): void {
    this.#shownAt = Date.now();
    this.#notice.show(message);
  }

  /** Notes when the person made an event. */
  made(clientEventId: string, atMs: number): void {
    this.#made.set(clientEventId, atMs);
  }

  /**
   * Removes the message if an event committed that the person made after it
   * appeared. The answer to something that they did before does not take it
   * away. Report a fault or a value that the server did not keep only
   * while the page still wants the result.
   */
  settle(outcome: Settled, report = true): void {
    if (outcome.kind === "busy") return;
    const madeAt = this.#made.get(outcome.clientEventId);
    this.#made.delete(outcome.clientEventId);
    if (!report) return;
    if (outcome.kind === "fault") {
      return this.show("The action failed on the server.");
    }
    if (outcome.notKept) return this.show(notKeptMessage(outcome.notKept));
    if (outcome.kind !== "committed" || madeAt === undefined) return;
    if (madeAt > this.#shownAt) this.hide();
  }

  /** Removes the message, for example when its view closes. */
  hide(): void {
    this.#notice.hide();
  }
}
