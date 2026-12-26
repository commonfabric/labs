/**
 * Handlers whose events can use the same values. `join` and `sign` read a home.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSpace,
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
  alias?: Wish<string, "home", "alias">;
  title: PerSpace<Default<string, "Plan">>;
  published: PerSpace<Default<string, "">>;
  people: PerSpace<Default<{ name: string }[], []>>;
  items: PerSpace<Default<Item[], []>>;
  signatures: PerSpace<Default<{ name: string }[], []>>;
}

const join = handler<void, Pick<State, "profile" | "people">>((_, state) => {
  const profile = state.profile;
  if (profile === undefined || isUnavailable(profile.profile)) return;
  state.people.push({ name: profile.profile?.displayName ?? "" });
});

const sign = handler<void, Pick<State, "alias" | "signatures">>((_, state) => {
  state.signatures.push({ name: state.alias ?? "" });
});

const tick = handler<{ item: Item }, Pick<State, "items">>(({ item }) => {
  item.done = !item.done;
});

const finish = handler<{ item: Item }, Pick<State, "items">>(({ item }) => {
  item.done = true;
});

const add = handler<{ text: string }, Pick<State, "items">>(
  ({ text }, state) => {
    state.items.push({ text, done: false });
  },
);

const clear = handler<void, Pick<State, "items">>((_, state) => {
  for (const item of state.items) if (item.done) state.items.remove(item);
});

const rename = handler<{ title: string }, Pick<State, "title">>(
  ({ title }, state) => {
    state.title = title;
  },
);

const publish = handler<void, Pick<State, "title" | "published">>(
  (_, state) => {
    state.published = state.title;
  },
);

const greet = handler<void, Pick<State, "people" | "title">>((_, state) => {
  state.title = `Plan of ${state.people.length}`;
});

export default pattern((state: PatternState<State>) => ({
  title: state.title,
  published: state.published,
  people: state.people.map((person) => person.name),
  signatures: state.signatures.map((signature) => signature.name),
  join: join(state),
  sign: sign(state),
  tick: tick(state),
  finish: finish(state),
  add: add(state),
  clear: clear(state),
  rename: rename(state),
  publish: publish(state),
  greet: greet(state),
}));
