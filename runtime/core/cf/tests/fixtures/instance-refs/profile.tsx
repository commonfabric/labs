import {
  type BlobRef,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  type RepresentsCurrentUser,
} from "@commonfabric/pattern-language";

interface Entry {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  picture?: BlobRef;
}

type State = { entries: Default<Entry[], []> };

const publish = handler<{ name: string }, State>(({ name }, s, { issuer }) => {
  s.entries.push({ principal: issuer, displayName: name });
});

export const Profile = pattern((s: PatternState<State>) => {
  const row = s.entries.at(0);
  return {
    publish: publish(s),
    profile: row === undefined ? undefined : {
      principal: row.principal,
      displayName: row.displayName,
      picture: row.picture,
    },
  };
});
