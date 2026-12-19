/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Shares a directory and keeps the latest entry for each viewer by reference. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

/** A shared directory entry. Names may repeat. */
export interface User {
  /** The label chosen by the person who joined. */
  displayName: string;
}

/** A viewer's link to a shared entry. */
interface UserPointer {
  /** The row to rename when this viewer changes their name. */
  user: User;
}

/** The shared entries and a zero-or-one selection for each viewer. */
export interface Directory {
  /** Entries in join order. */
  users: PerSpace<Default<User[], []>>;

  /** Only the viewer's most recent join remains selected. */
  selection: PerUser<Default<UserPointer[], []>>;
}

/** Appends the entry even when the viewer has joined before. */
const joinAs = handler<{ name: string }, Directory>(({ name }, s) => {
  const displayName = name.trim();
  if (displayName === "") return;
  s.users.push({ displayName });
  for (const user of s.users.slice(-1)) {
    for (const old of s.selection.slice()) s.selection.remove(old);
    s.selection.push({ user });
  }
});

/** Writes through the viewer's pointer to the corresponding shared row. */
const rename = handler<{ name: string }, Directory>(({ name }, s) => {
  const displayName = name.trim();
  if (displayName === "") return;
  for (const ref of s.selection.slice(-1)) {
    if (s.users.includes(ref.user)) ref.user.displayName = displayName;
  }
});

/** Shows the number of shared entries and the current viewer's name. */
export const ScopedUserDirectory = pattern((s: PatternState<Directory>) => {
  const ref = s.selection.at(-1);
  const userCount = s.users.length;
  const myDisplayName = ref === undefined ? undefined : ref.user.displayName;
  return {
    name: "Scoped user directory",
    users: s.users,
    me: ref === undefined ? undefined : ref.user,
    holdsLatest: ref !== undefined && ref.user === s.users.at(-1),
    userCount,
    myDisplayName,
    names: s.users.map((user) => user.displayName),
    joinAs: joinAs(s),
    rename: rename(s),
    [UI]: (
      <div>
        <div>Users: {userCount}</div>
        <div>Me: {myDisplayName ?? "(not joined)"}</div>
      </div>
    ),
  };
});

export default ScopedUserDirectory;
