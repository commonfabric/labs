import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
  require,
  rowKey,
  seedRows,
} from "@commonfabric/pattern-language/prototype";

interface DispatchRow {
  state: string;
  selected: boolean;
}

interface Yard {
  parcels: PerSpace<LocalRelation<DispatchRow, "writer">>;
}

interface Moves {
  key: string;
  filter: { states: readonly (string | null)[]; from?: number };
}

interface Report {
  key: string;
  filter: { states: readonly (string | null)[]; expected?: string | null };
}

interface Dispatch {
  key: string;
  routes: readonly {
    open: boolean;
    state: string;
    loads: readonly { state: string; cleared: boolean }[];
  }[];
  embargoes: readonly string[];
}

interface View {
  parcels: (DispatchRow & { key: string })[];
  queue: Verb<Moves>;
  report: Verb<Report>;
  dispatch: Verb<Dispatch>;
}

export const initial = seedRows({
  parcels: { p1: { state: "ready", selected: false } },
});

const queue = handler<Moves, Yard>(({ key, filter }, { parcels }) => {
  const current = parcels.field(key, "state");
  require(current !== null);
  const states = filter.states;
  require(states.includes(current, filter.from ?? 0));
  parcels.putKey(key, { state: current, selected: true });
});

const report = handler<Report, Yard>((event, { parcels }) => {
  parcels.putKey(event.key, {
    state: "report",
    selected: event.filter.expected !== undefined &&
      event.filter.states.includes(event.filter.expected),
  });
});

const dispatch = handler<Dispatch, Yard>((event, { parcels }) => {
  const current = parcels.field(event.key, "state");
  require(current !== null);
  require(event.embargoes.every((state) => state !== current));
  require(event.routes.some((route) =>
    route.open && route.state === current &&
    route.loads.every(({ state, cleared }) => cleared && state === route.state)
  ));
  parcels.putKey(event.key, { state: current, selected: true });
});

export default pattern<Yard, View>(({ parcels }) => ({
  parcels: parcels.toSorted(compareRowKeys).map((row) => ({
    key: rowKey(row),
    state: row.state,
    selected: row.selected,
  })),
  queue: queue({ parcels }),
  report: report({ parcels }),
  dispatch: dispatch({ parcels }),
}));
