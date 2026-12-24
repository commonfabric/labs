/** @jsxImportSource @commonfabric/pattern-language */
/**
 * The list filters by a value of the reader's profile. When the profile has another shape than this page asks for, only
 * the list may be missing. The heading, the button and the count of all rows have to stay.
 */
import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

interface Profile {
  profile?: { displayName: string; doesNotExist: number };
}

interface State {
  saved: PerSpace<Default<{ note: string }[], []>>;
  profile?: Wish<InstanceRef<Profile>, "home", "profile">;
}

const add = handler<{ note: string }, Pick<State, "saved">>(({ note }, s) => {
  s.saved.push({ note });
});

export default pattern((s: PatternState<State>) => {
  const save = add(s);
  return {
    [UI]: (
      <main>
        <h1>Notes</h1>
        <p>{s.saved.length} in all</p>
        <button type="button" onClick={() => save({ note: "Ann Archer" })}>
          Add
        </button>
        {s.saved.filter((r) => r.note === s.profile?.profile?.displayName).map((
          r,
        ) => <b>{r.note}</b>)}
      </main>
    ),
  };
});
