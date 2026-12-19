// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Shared attested profile fixture for native pattern tests. */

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
  type RequiresOwner,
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

const rename = handler<RequiresOwner<{ displayName: string }>, State>(
  ({ displayName }, state, { issuer }) => {
    const trimmed = displayName.trim();
    if (trimmed === "") throw new Error("Enter a name.");
    for (const r of state.records.slice()) state.records.remove(r);
    state.records.push({ principal: issuer, displayName: trimmed });
  },
);

export const ProfileFixture = pattern((state: PatternState<State>) => {
  const record = state.records.find((r) =>
    principalOf(r.principal, "represents-principal") === r.principal
  );
  return {
    records: state.records,
    profile: record === undefined ? undefined : {
      principal: record.principal,
      displayName: record.displayName,
      picture: record.picture,
    },
    rename: rename(state),
    [UI]: <p>{record === undefined ? "No profile" : record.displayName}</p>,
  };
});
