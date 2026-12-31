/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Stands in for the profile that a person's home supplies. */

import {
  type BlobRef,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
  type RequiresOwner,
  UI,
} from "@commonfabric/pattern-language";

interface Named {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  /** Always empty here, but `ProfileView` finds no profile without the field. */
  picture?: BlobRef;
}

interface State {
  records: PerSpace<Default<Named[], []>>;
}

const rename = handler<RequiresOwner<{ displayName: string }>, State>(
  ({ displayName }, state, { issuer }) => {
    for (const row of state.records.slice()) state.records.remove(row);
    state.records.push({ principal: issuer, displayName });
  },
);

/** Exports what `patterns/system/profile` exports to other patterns. */
export const ProfileFixture = pattern((s: PatternState<State>) => {
  const record = s.records.find((row) =>
    principalOf(row.principal, "represents-principal") === row.principal
  );
  return {
    profile: record === undefined ? undefined : {
      principal: record.principal,
      displayName: record.displayName,
      picture: record.picture,
    },
    rename: rename(s),
    [UI]: <p>{record === undefined ? "No profile" : record.displayName}</p>,
  };
});
