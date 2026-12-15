/** Display text for a member without a profile name. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

/** Shortens a DID's method-specific part only when it exceeds 20 code points. */
export function shortDid(did: string | undefined): string {
  // With Unicode matching, the four trailing characters each count once.
  return (did ?? "").replace(/^(did:[^:]+:).{17,}(.{4})$/su, "$1…$2");
}

/** Formats supplied display text independently of the member's identity. */
export default pattern((state: PatternState<{ did?: string }>) => ({
  label: shortDid(state.did),
}));
