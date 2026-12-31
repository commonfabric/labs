/**
 * Tells a person that an action did nothing, or that a value from it is lost,
 * until the next press or a later success.
 */

import type { EventOutcome, NotKept } from "@commonfabric/client/protocol";

import type { Notice } from "./notice.ts";

/** What a person reads after an answer that this client does not know. */
export const unknownOutcomeMessage =
  "The server’s answer is one that this version of the page does not know. " +
  "The action may or may not have been saved.";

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
  /** Which action the current message describes. */
  #noticeFor?: Made;

  /** Constructs an instance that shows its message with `notice`. */
  constructor(notice: Notice) {
    this.#notice = notice;
  }

  /** Shows a message in place of the one before it. */
  show(message: string): void {
    this.#shownAt = Date.now();
    this.#noticeFor = undefined;
    this.#notice.show(message);
  }

  /** Notes when the person made an event. */
  made(clientEventId: string, atMs: number): void {
    this.#made.set(clientEventId, { at: atMs, order: ++this.#order });
  }

  /**
   * Removes the message if an event committed that the person made after it
   * appeared. The answer to something that they did before does not take it
   * away. Report a fault, an unknown answer or a value that the server did
   * not keep only while the page still wants the result.
   */
  settle(outcome: Settled, report = true): void {
    if (outcome.kind === "busy") return;
    const madeAt = this.#made.get(outcome.clientEventId);
    this.#made.delete(outcome.clientEventId);
    if (!report) return;
    const message = outcome.kind === "fault"
      ? "The action failed on the server."
      : outcome.kind === "unknown"
      ? unknownOutcomeMessage
      : outcome.kind === "committed" && outcome.notKept
      ? notKeptMessage(outcome.notKept)
      : undefined;
    if (message) {
      // Both actions can precede both replies. Keep the later action's message.
      if (madeAt) {
        const last = this.#noticeFor;
        if (last && last.at === madeAt.at) {
          if (madeAt.order <= last.order) return;
        } else if (madeAt.at <= (last?.at ?? this.#shownAt)) {
          return;
        }
      }
      this.show(message);
      this.#noticeFor = madeAt;
    } else if (
      outcome.kind === "committed" && madeAt && madeAt.at > this.#shownAt
    ) {
      this.hide();
    }
  }

  /** Removes the message, for example when its view closes. */
  hide(): void {
    this.#noticeFor = undefined;
    this.#notice.hide();
  }
}
