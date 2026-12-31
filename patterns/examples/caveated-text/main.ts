/** Keeps a personal inbox and a consented extract in separate fields. */

import {
  type AuthoredForCurrentUser,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Risk = {
  type: "https://commonfabric.org/cfc/atom/Caveat";
  kind: "prompt-injection-risk-unscreened";
  source:
    "cfrow1:2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a";
};
type Owner = {
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
};
type State = {
  inbox: PerUser<Confidential<Default<string, "">, readonly [Owner, Risk]>>;
  sheet: PerSpace<
    Confidential<
      AuthoredForCurrentUser<
        WriteAuthorizedBy<Default<string, "">, typeof publish>
      >,
      readonly [Risk]
    >
  >;
};

const receive = handler<{ text: string }, State>(({ text }, state) => {
  state.inbox = text;
});

const publish = handler<{ text: string }, State>(({ text }, state) => {
  state.sheet = text;
});

/** Displays the subject and the independently supplied public extract. */
export const Messages = pattern((state: PatternState<State>) => ({
  receive: receive(state),
  publish: publish(state),
  subject: "Subject: " + state.inbox,
  summary: "Shared: " + state.sheet,
}));
