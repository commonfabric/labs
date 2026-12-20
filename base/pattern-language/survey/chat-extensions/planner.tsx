// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A planner keeps shared and personal polls available for repeated posts. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

import type { ChatHost, MessageBody } from "./interfaces.ts";
import { type Choice, Poll } from "./poll.tsx";

/** One poll retained for repeated posting. */
interface Plan {
  /** Instance shown in the planner and in the conversation. */
  body: InstanceRef<MessageBody<string>>;

  /** Whether voting and reading are limited to its creator. */
  personal: boolean;
}

/** Inputs for two independently created polls. */
interface Input {
  /** Conversation receiving repeated posts. */
  chat: InstanceRef<Pick<ChatHost, "post">>;

  /** Options to offer in order. */
  choices: Choice[];

  /** People who may inspect the vote. */
  readers: Principal[];

  /** People who may cast ballots. */
  voters: Principal[];

  /** Live bodies in creation order. */
  polls: Default<Plan[], []>;
}

const create = handler<{ personal: boolean }, Input>(
  ({ personal }, state, { issuer, time }) => {
    if (
      !state.readers.includes(issuer) ||
      state.polls.some((plan) => plan.personal === personal)
    ) {
      throw new Error("Cannot create poll.");
    }
    const poll: InstanceRef<MessageBody<string>> = Poll({
      choices: state.choices,
      readers: personal ? [issuer] : state.readers,
      voters: personal ? [issuer] : state.voters,
      activity: time,
    });
    state.polls.push({ body: poll, personal });
  },
);

const post = handler<{ poll: Plan }, Input>(({ poll }, state, { issuer }) => {
  if (!state.polls.includes(poll) || !state.readers.includes(issuer)) {
    throw new Error("Poll unavailable.");
  }
  // RULING-PENDING(CORE-102) Posting acts for the participant who chose it.
  state.chat.post({ body: poll.body });
});

/** Keeps the voting interfaces live alongside the posting actions. */
export const Planner = pattern((state: PatternState<Input>) => {
  const start = create(state);
  const send = post(state);
  return {
    create: start,
    post: send,
    [UI]: (
      <section>
        {!state.polls.some((plan) => !plan.personal) && (
          <button
            type="button"
            onClick={() => start({ personal: false })}
          >
            Create poll
          </button>
        )}
        {!state.polls.some((plan) => plan.personal) && (
          <button
            type="button"
            onClick={() => start({ personal: true })}
          >
            Create private poll
          </button>
        )}
        {state.polls.map((poll) => (
          <div>
            {poll.body}
            <button type="button" onClick={() => send({ poll })}>
              Post poll
            </button>
          </div>
        ))}
      </section>
    ),
  };
});
