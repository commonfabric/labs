import {
  cfcPattern,
  type Confidential,
  type Default,
  exchangeRule,
  exchangeRules,
  handler,
  type MaxConfidentiality,
  pattern,
  type PatternState,
  type PolicyOf,
  THIS_POLICY,
  UI,
  v,
} from "@commonfabric/pattern-language";

export const readBySpace = exchangeRule({
  appliesTo: THIS_POLICY,
  pre: {
    integrity: [cfcPattern.hasRole(v("who"), THIS_POLICY.subject, "reader")],
  },
  post: { addAlternatives: [cfcPattern.user(v("who"))] },
});
export const releaseTally = exchangeRule({
  appliesTo: THIS_POLICY,
  pre: {
    integrity: [{
      type: "https://commonfabric.org/cfc/atom/TransformedBy",
      identity: {
        kind: "verified",
        moduleIdentity: THIS_POLICY.moduleIdentity,
        symbol: "tally",
      },
    }],
  },
  post: { dropClause: true },
});
export const releasePublish = exchangeRule({
  appliesTo: THIS_POLICY,
  pre: {
    integrity: [{
      type: "https://commonfabric.org/cfc/atom/TransformedBy",
      identity: {
        kind: "verified",
        moduleIdentity: THIS_POLICY.moduleIdentity,
        symbol: "publish",
      },
    }],
  },
  post: { dropClause: true },
});
export const rules = exchangeRules([readBySpace, releaseTally, releasePublish]);

type State = {
  votes: Confidential<
    Default<string, "two">,
    readonly [PolicyOf<typeof rules>]
  >;
  open: MaxConfidentiality<Default<string, "">, readonly []>;
};

export const tally = (votes: string): string => votes;

export const publish = handler<void, State>((_, s) => {
  s.open = s.votes;
});

export const Poll = pattern((s: PatternState<State>) => ({
  total: tally(s.votes),
  open: s.open,
  publish: publish(s),
  [UI]: <p>{tally(s.votes)}</p>,
}));
