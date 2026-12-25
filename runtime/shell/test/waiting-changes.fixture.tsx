// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Two buttons read the person's home. The others change the space alone. */

import {
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

interface Profile {
  profile?: { displayName: string };
}

interface Item {
  text: string;
  done: boolean;
}

interface State {
  profile?: Wish<InstanceRef<Profile>, "home", "profile">;
  title: PerSpace<Default<string, "Plan">>;
  published: PerSpace<Default<string, "nothing">>;
  people: PerSpace<Default<{ name: string }[], []>>;
  items: PerSpace<Default<Item[], []>>;
}

/** A person whose home offers no profile is a guest. */
function nameIn(profile: State["profile"]): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "a guest";
  return profile.profile?.displayName ?? "a guest";
}

const join = handler<void, Pick<State, "profile" | "people">>((_, state) => {
  state.people.push({ name: nameIn(state.profile) });
});

const sign = handler<void, Pick<State, "profile" | "title">>((_, state) => {
  state.title = `Plan of ${nameIn(state.profile)}`;
});

const publish = handler<void, Pick<State, "title" | "published">>(
  (_, state) => {
    state.published = state.title;
  },
);

const add = handler<void, Pick<State, "items">>((_, state) => {
  state.items.push({ text: "Tea", done: false });
});

const tick = handler<{ item: Item }, Pick<State, "items">>(({ item }) => {
  item.done = true;
});

export default pattern((state: PatternState<State>) => ({
  [UI]: (
    <section>
      <h1>{state.title}</h1>
      <p>Published: {state.published}</p>
      <p>People: {state.people.length}</p>
      <button type="button" onClick={join(state)}>Join</button>
      <button type="button" onClick={sign(state)}>Sign</button>
      <button type="button" onClick={publish(state)}>Publish</button>
      <button type="button" onClick={add(state)}>Add</button>
      <ul>
        {state.items.map((item) => (
          <li>
            {item.text} is {item.done ? "done" : "open"}
            <button type="button" onClick={() => tick(state)({ item })}>
              Tick
            </button>
          </li>
        ))}
      </ul>
    </section>
  ),
  join: join(state),
  sign: sign(state),
  publish: publish(state),
  add: add(state),
  published: state.published,
  names: state.people.map((person) => person.name),
}));
