// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A signature belongs to the person whose event added it. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

import type { ReactionInput } from "./interfaces.ts";

/** Signatures in order of arrival, starting with the publisher. */
interface Input extends ReactionInput {
  /** Issuers of distinct signatures. */
  signers: Default<readonly Principal[], []>;

  /** Names joined to the authenticated signers. */
  people?: Wish<{ principal: Principal; name: string }[], "space", "people">;
}

const sign = handler<void, Input>((_, state, { issuer }) => {
  const signers: readonly Principal[] = state.signers;
  if (signers.includes(issuer)) return;
  state.signers = [...signers, issuer];
  if (signers.length === 0) state.publish();
});

/** Petition whose first signature publishes the reaction. */
export const CoSign = pattern((state: PatternState<Input>) => {
  const names: { principal: Principal; name: string }[] = state.people ?? [];
  return {
    [UI]: (
      <section>
        {state.signers.map((signer) => (
          <p>
            {names.find((person) => person.principal === signer)
              ?.name ?? "Participant"}
          </p>
        ))}
        <button type="button" onClick={sign(state)}>Sign</button>
      </section>
    ),
  };
});
