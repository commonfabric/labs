// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Direct CFC policy release. */

import {
  cfcPattern,
  type Confidential,
  type Default,
  exchangeRule,
  exchangeRules,
  pattern,
  type PolicyOf,
  THIS_POLICY,
  UI,
  v,
} from "@commonfabric/pattern-language";

export const releaseToSpaceReader = exchangeRule({
  appliesTo: THIS_POLICY,
  pre: {
    integrity: [
      cfcPattern.hasRole(v("reader"), THIS_POLICY.subject, "reader"),
    ],
  },
  post: {
    addAlternatives: [cfcPattern.user(v("reader"))],
  },
});

export const directReleaseRules = exchangeRules([releaseToSpaceReader]);

type State = {
  message: Default<string, "Private until reader evidence is present">;
};
type Output = {
  name: string;
  message: Confidential<string, readonly [PolicyOf<typeof directReleaseRules>]>;
};
export default pattern<State, Output>((s) => ({
  name: "Direct CFC policy release",
  message: s.message,
  [UI]: (
    <cf-screen title="Direct CFC policy release">
      <cf-vstack gap="3" style={{ padding: "1rem" }}>
        <h2>Module-authored exchange rule</h2>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Policy-protected message</span>
            <div id="direct-release-message">{s.message}</div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-screen>
  ),
}));
