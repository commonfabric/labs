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

interface View {
  parcels: (DispatchRow & { key: string })[];
  queue: Verb<Moves>;
  report: Verb<Report>;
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

export default pattern<Yard, View>(({ parcels }) => ({
  parcels: parcels.toSorted(compareRowKeys).map((row) => ({
    key: rowKey(row),
    state: row.state,
    selected: row.selected,
  })),
  queue: queue({ parcels }),
  report: report({ parcels }),
}));
