/** Tells a person that an action did nothing, until the next press or a later success. */

import type { EventOutcome } from "@commonfabric/client/protocol";

import type { Notice } from "./notice.ts";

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
   * away. A server fault has no detail to show. Report it only while the
   * page still wants the result.
   */
  settle(
    outcome: Pick<EventOutcome, "clientEventId" | "kind">,
    reportFault = true,
  ): void {
    if (outcome.kind === "busy") return;
    const madeAt = this.#made.get(outcome.clientEventId);
    this.#made.delete(outcome.clientEventId);
    if (outcome.kind === "fault" && reportFault) {
      this.show("The action failed on the server.");
    }
    if (outcome.kind !== "committed" || madeAt === undefined) return;
    if (madeAt > this.#shownAt) this.hide();
  }

  /** Removes the message, for example when its view closes. */
  hide(): void {
    this.#notice.hide();
  }
}
