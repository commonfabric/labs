/** Checks the poll's profile selection against the authenticated viewer. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { type Profile, selectedProfile } from "./main.tsx";

type Roster = { profiles: Default<Profile[], []> };

const join = handler<{ name: string }, Roster>(({ name }, s, { issuer }) => {
  s.profiles.push({ name, principal: issuer });
});

/** Exposes which of two equal names the poll accepts for the viewer. */
export const RosterCheck = pattern((s: PatternState<Roster>, { viewer }) => {
  const add = join(s);
  const first = selectedProfile(s.profiles.at(0), viewer);
  const last = selectedProfile(s.profiles.at(-1), viewer);
  return {
    join: add,
    names: s.profiles.map((profile) => profile.name ?? ""),
    firstIsMine: first !== undefined,
    lastIsMine: last !== undefined,
    [UI]: (
      <button type="button" onClick={() => add({ name: "Alex" })}>
        Join poll
      </button>
    ),
  };
});
