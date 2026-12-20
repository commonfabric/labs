// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Renders a per-user name in the question header. */

import {
  type Default,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  question: PerSpace<Default<string, "Where should we eat?">>;
  adminName: PerSpace<Default<string, "">>;
  myName: PerUser<Default<string, "">>;
};

export default pattern((s: PatternState<State>) => {
  const value = s.myName.trim();
  return {
    name: "ct1597-minimal-repro",
    [UI]: (
      <cf-screen>
        <div slot="header" role="banner">
          <h2>{s.question}</h2> <div>{`me is: "${value}"`}</div>
        </div>
        <div role="main">(body — renders below the header)</div>
      </cf-screen>
    ),
  };
});
