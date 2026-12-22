// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Gives each viewer their own attested profile through one instance. */

import {
  type BlobRef,
  type Default,
  handler,
  type MaxConfidentiality,
  pattern,
  type PatternState,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
  UI,
} from "@commonfabric/pattern-language";

interface Stored {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  picture?: BlobRef;
}

interface State {
  records: MaxConfidentiality<Default<Stored[], []>, readonly []>;
}

const rename = handler<{ displayName: string }, State>(
  ({ displayName }, state, { issuer }) => {
    const name = displayName.trim();
    if (name === "") throw new Error("Enter a name.");
    for (const r of state.records.filter((r) => r.principal === issuer)) {
      state.records.remove(r);
    }
    state.records.push({ principal: issuer, displayName: name });
  },
);

/** Stands in for the Home wish, which resolves to the viewer's own profile. */
export const People = pattern((state: PatternState<State>, { viewer }) => {
  const record = state.records.find((r) =>
    principalOf(r.principal, "represents-principal") === viewer
  );
  return {
    profile: record === undefined ? undefined : {
      principal: record.principal,
      displayName: record.displayName,
      picture: record.picture,
    },
    rename: rename(state),
    [UI]: <p>{record === undefined ? "No profile" : record.displayName}</p>,
  };
});
