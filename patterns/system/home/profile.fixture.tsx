// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Minimal attested profile fixture for Home's native pattern tests. */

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
    for (const r of state.records.slice()) state.records.remove(r);
    state.records.push({ principal: issuer, displayName: displayName.trim() });
  },
);

export const ProfileFixture = pattern((state: PatternState<State>) => {
  const record = state.records.find((r) =>
    principalOf(r.principal, "represents-principal") === r.principal
  );
  return {
    profile: record === undefined ? undefined : {
      principal: record.principal,
      displayName: record.displayName,
      picture: record.picture,
    },
    records: state.records.map((r) => ({ principal: r.principal })),
    rename: rename(state),
    [UI]: <p>{record === undefined ? "No profile" : record.displayName}</p>,
  };
});
