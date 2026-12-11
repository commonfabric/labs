import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRelation,
  require,
  rowKey,
  seedRows,
} from "@commonfabric/pattern-language/prototype";

interface Parcel {
  state: string;
}
interface Decision {
  chosen: string;
  count: Integer;
  listedLater: boolean;
  allActive: boolean;
}
interface Yard {
  parcels: PerSpace<LocalRelation<Parcel, "writer">>;
  decisions: PerSpace<LocalRelation<Decision, "writer">>;
}
interface Request {
  key: string;
  id: string;
  requested: string;
  next: string;
  alternate: string;
  position: Integer;
}
interface View {
  parcels: (Parcel & { key: string })[];
  decisions: (Decision & { key: string })[];
  dispatch: Verb<Request>;
}

export const initial = seedRows({ parcels: { p1: { state: "ready" } } });

const dispatch = handler<Request, Yard>((event, { parcels, decisions }) => {
  const previous = parcels.field(event.key, "state");
  require(previous !== null);
  const allowed = [previous, event.alternate, null];
  const choices = allowed;
  require(choices.some((choice) => choice === event.requested));
  parcels.putKey(event.key, { state: event.next });
  decisions.putKey(event.id, {
    chosen: choices[event.position] ?? "unavailable",
    count: choices.length,
    listedLater: choices.includes(event.requested, 1),
    allActive: choices.every((choice) => choice !== "cancelled"),
  });
});

export default pattern<Yard, View>(({ parcels, decisions }) => ({
  parcels: parcels.toSorted(compareRowKeys).map((row) => ({
    key: rowKey(row),
    state: row.state,
  })),
  decisions: decisions.toSorted(compareRowKeys).map((row) => ({
    key: rowKey(row),
    chosen: row.chosen,
    count: row.count,
    listedLater: row.listedLater,
    allActive: row.allActive,
  })),
  dispatch: dispatch({ parcels, decisions }),
}));
