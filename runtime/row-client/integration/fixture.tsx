// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Exercises a shared counter, a sorted collection and two private scopes. */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

/** A string visible only to the authenticated owner. */
type Private = Confidential<
  Default<string, "">,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

/** A stored item whose identity survives changes to its rank. */
interface Item {
  title: string;
  rank: number;
}

/** Inputs shared by the handlers and the root view. */
interface State {
  count: PerSpace<Default<number, 0>>;
  items: PerSpace<Default<Item[], []>>;
  draft: PerSession<Private>;
  note: PerUser<Private>;
}

const increment = handler<void, Pick<State, "count">>((_, state) => {
  state.count = state.count + 1;
});

const populate = handler<void, Pick<State, "items">>((_, state) => {
  for (const rank of [1, 2]) {
    state.items.push({ title: rank === 1 ? "First" : "Second", rank });
  }
});

const reorder = handler<void, Pick<State, "items">>((_, state) => {
  for (const item of state.items) item.rank = -item.rank;
});

/** Scalar event carried by a text control. */
type Edit = { detail: { value: string } };

const edit = handler<Edit, Pick<State, "draft">>(({ detail }, state) => {
  state.draft = detail.value;
});

const reset = handler<void, Pick<State, "draft">>((_, state) => {
  state.draft = "";
});

const save = handler<Edit, Pick<State, "note">>(({ detail }, state) => {
  state.note = detail.value;
});

/** Renders both scopes beside the shared counter and keyed rows. */
export const Fixture = pattern((state: PatternState<State>) => {
  const sorted = state.items.toSorted((a, b) => a.rank - b.rank);
  const add = increment(state);
  const seed = populate(state);
  const reverse = reorder(state);
  const store = save(state);
  return {
    add,
    seed,
    reverse,
    store,
    [UI]: (
      <section>
        <cf-button onClick={add}>Increment</cf-button>
        <strong>{state.count}</strong>
        <cf-input
          value={state.draft}
          oncf-input={edit(state)}
          oncf-submit={store}
        />
        <cf-button onClick={reset(state)}>Reset</cf-button>
        <span className="draft">{state.draft}</span>
        <p>{state.note}</p>
        <cf-button onClick={seed}>Populate</cf-button>
        <cf-button onClick={reverse}>Reorder</cf-button>
        <ol>
          {sorted.map((item) => (
            <li>
              <cf-button>{item.title}</cf-button>
            </li>
          ))}
        </ol>
      </section>
    ),
  };
});
