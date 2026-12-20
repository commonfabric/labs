// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Imported direct CFC policy. */

import {
  type Confidential,
  type Default,
  pattern,
  type PolicyOf,
  UI,
} from "@commonfabric/pattern-language";

import { directReleaseRules } from "./direct-release.tsx";

type State = {
  message: Default<string, "Protected by the defining module's rules">;
};
type Output = {
  name: string;
  message: Confidential<string, readonly [PolicyOf<typeof directReleaseRules>]>;
};
export default pattern<State, Output>((s) => ({
  name: "Imported direct CFC policy",
  message: s.message,
  [UI]: <div id="imported-policy-message">{s.message}</div>,
}));
