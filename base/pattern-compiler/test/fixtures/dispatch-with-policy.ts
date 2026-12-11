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
} from "@commonfabric/pattern-language/prototype";
import {
  mayDispatch as eligible,
  remainingAfterDispatch,
} from "./dispatch-policy.ts";

interface Dispatch {
  id: string;
  enabled: boolean;
  units: Integer;
}

interface Parcel {
  remaining: Integer;
}

interface Yard {
  parcels: PerSpace<LocalRelation<Parcel, "writer">>;
}

interface View {
  parcels: (Parcel & { id: string })[];
  dispatch: Verb<Dispatch>;
}

const dispatch = handler<Dispatch, Yard>(
  ({ id, enabled, units }, { parcels }) => {
    require(eligible(enabled, units));
    parcels.putKey(id, { remaining: remainingAfterDispatch(units) });
  },
);

export default pattern<Yard, View>(({ parcels }) => ({
  parcels: parcels.toSorted(compareRowKeys).map((row) => ({
    id: rowKey(row),
    remaining: row.remaining,
  })),
  dispatch: dispatch({ parcels }),
}));
