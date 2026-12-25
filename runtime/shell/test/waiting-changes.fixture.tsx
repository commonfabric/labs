// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Two buttons name an instance of another space. The others need only this one. */

import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

type Plan = InstanceRef<{ title: string }>;

interface Guest {
  plan: Plan;
}

interface Item {
  text: string;
  done: boolean;
}

interface State {
  other?: Plan;
  title: PerSpace<Default<string, "Plan">>;
  published: PerSpace<Default<string, "nothing">>;
  people: PerSpace<Default<Guest[], []>>;
  items: PerSpace<Default<Item[], []>>;
}

const connect = handler<Guest, Pick<State, "other">>(({ plan }, state) => {
  state.other = plan;
});

const join = handler<Guest, Pick<State, "people">>(({ plan }, state) => {
  state.people.push({ plan });
});

const sign = handler<Guest, Pick<State, "title" | "people">>(
  ({ plan }, state) => {
    state.title = "Signed plan";
    state.people.push({ plan });
  },
);

const publish = handler<void, Pick<State, "title" | "published">>(
  (_, state) => {
    state.published = `${state.title}`;
  },
);

const add = handler<void, Pick<State, "items">>((_, state) => {
  state.items.push({ text: "Tea", done: false });
});

const tick = handler<{ item: Item }, Pick<State, "items">>(({ item }) => {
  item.done = true;
});

export default pattern((state: PatternState<State>) => {
  const { other } = state;
  return {
    [UI]: (
      <section>
        <h1>{state.title}</h1>
        <p>Published: {state.published}</p>
        <p>People: {state.people.length}</p>
        {other !== undefined && (
          <p>
            <button
              type="button"
              onClick={() => join(state)({ plan: other })}
            >
              Join
            </button>
            <button
              type="button"
              onClick={() => sign(state)({ plan: other })}
            >
              Sign
            </button>
          </p>
        )}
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
    title: state.title,
    connect: connect(state),
    join: join(state),
    sign: sign(state),
    publish: publish(state),
    add: add(state),
    published: state.published,
  };
});
