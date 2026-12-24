/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Names that only the bakers may read, with initials. */

import {
  type Confidential,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type Principal,
  UI,
  type UserRole,
} from "@commonfabric/pattern-language";

type Bakers = readonly [UserRole<"bakers">];

interface Baker {
  name: string;
}

type State = {
  bakers: Default<Principal[], []>;
  names: PerSpace<Confidential<Default<Baker[], []>, Bakers>>;
};

const add = handler<{ name: string }, State>(({ name }, s) => {
  s.names.push({ name });
});

/** The avatar gets the private name as its property. */
export default pattern((s: PatternState<State>) => ({
  names: s.names,
  add: add(s),
  [UI]: (
    <ul>
      {s.names.map((baker) => (
        <li>
          <cf-avatar name={baker.name} size="sm" />
        </li>
      ))}
    </ul>
  ),
}));
