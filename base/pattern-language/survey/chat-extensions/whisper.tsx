// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A sender creates the private body and its occurrence in one event. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AnyOf,
  type Confidential,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

import type { ChatHost } from "./interfaces.ts";

/** Either party to the exchange, including its existence. */
type Audience = readonly [
  AnyOf<
    readonly [
      { type: "https://commonfabric.org/cfc/survey/Sender" },
      { type: "https://commonfabric.org/cfc/survey/Recipient" },
    ]
  >,
];

/** Private row created by the sender. */
interface Input {
  /** Principal of the sending event. */
  sender: Principal;

  /** Other party selected by the sender. */
  recipient: Principal;

  /** Private stored preview. */
  summary: Confidential<string, Audience>;

  /** Private time of publication. */
  activity: Confidential<number, Audience>;
}

/** Message whose existence and contents share the same audience. */
export const Whisper = pattern((
  state: PatternState<Confidential<Input, Audience>>,
) => ({
  summary: state.summary,
  activity: state.activity,
}));

/** Bound by the sender to the chosen conversation and recipient. */
export const sendWhisper = handler<
  { summary: Confidential<string, Audience> },
  { chat: InstanceRef<Pick<ChatHost, "post">>; recipient: Principal }
>(
  ({ summary }, { chat, recipient }, { issuer, time }) => {
    const body = Whisper({
      sender: issuer,
      recipient,
      summary,
      activity: time,
    });
    // RULING-PENDING(CORE-102) The poster and the sender are the same person.
    chat.post({ body });
  },
);
