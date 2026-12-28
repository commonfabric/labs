/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Stands in for the profile that a person's home offers. For tests only. */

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
  ({ displayName }, s, { issuer }) => {
    for (const one of s.records.slice()) s.records.remove(one);
    s.records.push({ principal: issuer, displayName });
  },
);

/** Exports what `patterns/system/profile` exports to other patterns. */
export const ProfileFixture = pattern((s: PatternState<State>) => {
  const record = s.records.find((one) =>
    principalOf(one.principal, "represents-principal") === one.principal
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
