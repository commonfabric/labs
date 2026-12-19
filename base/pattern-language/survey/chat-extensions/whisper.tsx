// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A sender creates the private body and its occurrence in one event. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AllowListingSkip,
  type AnyOf,
  type Confidential,
  type CurrentPrincipal,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

import type { ChatHost, MessageBody } from "./interfaces.ts";

/** Either party to the exchange, including its existence. */
type Audience = readonly [
  AnyOf<
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: { input: "sender" };
      },
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: { input: "recipient" };
      },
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
  state: PatternState<AllowListingSkip<Confidential<Input, Audience>>>,
) => ({
  summary: state.summary,
  activity: state.activity,
}));

/** Before creation the event binds the sender through authenticated context. */
type SenderAudience = readonly [
  AnyOf<
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: CurrentPrincipal;
      },
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: { input: "recipient" };
      },
    ]
  >,
];

/** Bound by the sender to the chosen conversation and recipient. */
export const sendWhisper = handler<
  { summary: Confidential<string, SenderAudience> },
  { chat: InstanceRef<Pick<ChatHost, "post">>; recipient: Principal }
>(
  ({ summary }, { chat, recipient }, { issuer, time }) => {
    const body: InstanceRef<MessageBody<string>> = Whisper({
      sender: issuer,
      recipient,
      summary: `${summary}`,
      activity: time,
    });
    // RULING-PENDING(CORE-102) The poster and the sender are the same person.
    chat.post({ body });
  },
);

/** Sender-side entry for creating and posting the protected instance atomically. */
export const WhisperSender = pattern((
  state: PatternState<{
    chat: InstanceRef<Pick<ChatHost, "post">>;
    recipient: Principal;
  }>,
) => ({ sendWhisper: sendWhisper(state) }));
