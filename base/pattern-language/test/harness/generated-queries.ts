/** Generates queries over a stored collection and checks each one as it changes. */

import type { CompiledCase } from "./compiled.ts";
import { evaluateScript } from "./observation.ts";
import { Random } from "./random.ts";
import { testModule } from "./staging.ts";

interface Row {
  title: string;
  points: number;
  done: boolean;
  group: string;
}

/** The plain counterpart of the pattern's state. */
interface State {
  readonly rows: Row[];
  group: string;
  limit: number;
}

/** One event as the pattern receives it and what it does to plain state. */
interface Step {
  readonly verb: string;
  readonly event: unknown;
  apply(state: State): void;
}

const comparisons = {
  points: "(a, b) => a.points - b.points",
  pointsDown: "(a, b) => b.points - a.points",
  title: "(a, b) => a.title < b.title ? -1 : a.title > b.title ? 1 : 0",
  group:
    "(a, b) => a.group < b.group ? -1 : a.group > b.group ? 1 : a.points - b.points",
};

const source = (query: string) =>
  `import { type Default, handler, pattern, type PatternState } from "@commonfabric/pattern-language";
interface Row { title: string; points: number; done: boolean; group: string }
type Draft = { title: string; points: number; done: boolean; group: string };
type State = { rows: Default<Row[], []>; group: Default<string, "x">; limit: Default<number, 2> };
const add = handler<Draft, State>((event, state) => {
  state.rows.push({ title: event.title, points: event.points, done: event.done, group: event.group });
});
const remove = handler<{ at: number }, State>((event, state) => {
  const row = state.rows.at(event.at); if (row) state.rows.remove(row);
});
const score = handler<{ at: number; points: number }, State>((event, state) => {
  const row = state.rows.at(event.at); if (row) row.points = event.points;
});
const regroup = handler<{ at: number; group: string }, State>((event, state) => {
  const row = state.rows.at(event.at); if (row) { row.group = event.group; row.done = !row.done; }
});
const choose = handler<{ group: string; limit: number }, State>((event, state) => {
  state.group = event.group; state.limit = event.limit;
});
const rename = handler<{ points: number; title: string }, State>((event, state) => {
  for (const row of state.rows) { if (row.points === event.points) { row.title = event.title; } }
});
export default pattern((state: PatternState<State>) => ({
  add: add(state), remove: remove(state), score: score(state), regroup: regroup(state), choose: choose(state), rename: rename(state),
  shown: ${query},
}));
`;

function predicate(random: Random, row: string): string {
  return random.pick([
    () => `${row}.done`,
    () => `!${row}.done`,
    () =>
      `${row}.points ${random.pick([">", "<", ">=", "<=", "===", "!=="])} ${
        random.pick(["state.limit", "1", "0", "2"])
      }`,
    () => `${row}.group === ${random.pick(["state.group", '"x"', '"y"'])}`,
    () =>
      `${row}.title ${random.pick(["===", "<", ">"])} ${
        random.pick(['"b"', '"a"'])
      }`,
    () =>
      `(${predicate(random, row)} ${random.pick(["&&", "||"])} ${
        predicate(random, row)
      })`,
  ])();
}

/** Writes an expression that answers an array of strings. */
function drawQuery(random: Random): string {
  const where = (row: string) => predicate(random, row);
  const order = () => random.pick(Object.values(comparisons));
  const maybe = (condition: string) =>
    random.chance(0.5) ? ` && ${condition}` : "";
  const rows = () =>
    "state.rows" +
    (random.chance(0.7) ? `.filter((row) => ${where("row")})` : "") +
    (random.chance(0.6) ? `.toSorted(${order()})` : "") +
    (random.chance(0.5)
      ? random.pick([
        ".slice(0, 2)",
        ".slice(1, 3)",
        ".slice(-2)",
        ".slice(0, state.limit)",
        ".slice(1)",
      ])
      : "");
  const listed = () =>
    `${rows()}.map((row) => row.title + "/" + String(row.points) + "/" + row.group)`;
  const groups = "[...new Set(state.rows.map((row) => row.group))]";
  return random.pick([
    listed,
    listed,
    () => `[String(${rows()}.length)]`,
    () =>
      `[String(state.rows.${random.pick(["some", "every"])}((row) => ${
        where("row")
      }))]`,
    () => `[String(${rows()}.reduce((total, row) => total + row.points, 0))]`,
    () => `[state.rows.find((row) => ${where("row")})?.title ?? "none"]`,
    () => `[String(state.rows.findIndex((row) => ${where("row")}))]`,
    () =>
      `${groups}.map((group) => group + ":" + String(state.rows.filter((row) => row.group === group${
        maybe(where("row"))
      }).length))`,
    () =>
      `${groups}.toSorted().map((group) => group + ":" + (state.rows.filter((row) => row.group === group).toSorted(${order()}).at(0)?.title ?? "none"))`,
    () =>
      `${rows()}.map((row) => row.title + ":" + String(state.rows.filter((other) => other.group === row.group${
        maybe(where("other"))
      }).length))`,
  ])();
}

function drawStep(random: Random, filling: boolean): Step {
  const row: Row = {
    title: random.pick(["a", "b", "c", "aa", "B", "é", ""]),
    points: random.pick([0, 1, 2, 3, -1, 1.5]),
    done: random.chance(0.5),
    group: random.pick(["x", "y", "z"]),
  };
  const { title, points, group } = row;
  const at = random.integer(6);
  const limit = random.integer(4);
  const add: Step = {
    verb: "add",
    event: row,
    apply: ({ rows }) => void rows.push({ ...row }),
  };
  if (filling) return add;
  return random.pick<Step>([
    add,
    add,
    {
      verb: "remove",
      event: { at },
      apply: ({ rows }) => void rows.splice(at, 1),
    },
    {
      verb: "score",
      event: { at, points },
      apply({ rows }) {
        if (rows[at]) rows[at].points = points;
      },
    },
    {
      verb: "regroup",
      event: { at, group },
      apply({ rows }) {
        const found = rows[at];
        if (found) Object.assign(found, { group, done: !found.done });
      },
    },
    {
      verb: "choose",
      event: { group, limit },
      apply: (state) => void Object.assign(state, { group, limit }),
    },
    {
      verb: "rename",
      event: { points, title },
      apply({ rows }) {
        for (const found of rows) {
          if (found.points === points) found.title = title;
        }
      },
    },
  ]);
}

/** Generates `count` queries. Equal seeds give equal queries and events. */
export function queryCases(seed: number, count: number): CompiledCase[] {
  const random = new Random(seed);
  return Array.from({ length: count }, (_, index) => {
    const id = `query-${seed}-${index}`;
    const query = drawQuery(random);
    const state: State = { rows: [], group: "x", limit: 2 };
    const sees = () =>
      `ben.sees(app.shown, ${
        JSON.stringify(evaluateScript(`return ${query};`, { state }))
      })`;
    const steps = [sees()];
    for (let step = 0; step < 14; step++) {
      const { verb, event, apply } = drawStep(random, step < 3);
      apply(state);
      steps.push(`ada.sends(app.${verb}, ${JSON.stringify(event)})`, sees());
    }
    return {
      id,
      files: {
        "main.tsx": source(query),
        "main.test.ts": testModule(id, steps.join(",\n    ")),
      },
    };
  });
}
