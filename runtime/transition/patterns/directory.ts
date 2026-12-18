/** Each principal sees their own carried addresses through the directory. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

interface Entry {
  address: string;
  person: Principal;
}
interface Directory {
  entries: Default<Entry[], []>;
}

const record = handler<Entry, Directory>(({ address, person }, s) => {
  s.entries.push({ address, person });
});

// A named callback maps the filtered snapshot. Export a single array
// so the view does not disclose the stored rows' identifiers.
function locationOf(row: Entry) {
  return { address: row.address };
}

/** Restricts publication to the directory owner and reads to the addressee. */
export const DirectoryIndex = pattern(
  (s: PatternState<Directory>, { viewer }) => {
    const spaces = s.entries.filter((row) => viewer === row.person);
    return {
      verbRoles: { record: "owner" },
      spaces: spaces.map(locationOf),
      record: record(s),
    };
  },
);
