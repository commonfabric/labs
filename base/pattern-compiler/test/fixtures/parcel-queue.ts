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
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Parcel {
  destination: string;
  attempts: Integer;
}
interface Queue {
  parcels: PerSpace<LocalRelation<Parcel, "writer">>;
}
interface Route {
  key: string;
  destination: string;
}
interface Retry {
  key: string;
  additional: Integer;
}
interface View {
  parcels: { key: string; destination: string; attempts: Integer }[];
  file: Verb<Route>;
  retry: Verb<Retry>;
  reroute: Verb<Route>;
}

const file = handler<Route, Queue>((event, { parcels }) => {
  if (event.destination.trim() === "") throw new Error("Enter a destination");
  parcels.putKey(event.key, { destination: event.destination, attempts: 0 });
  if (event.destination === "cancel") throw new Error("Cancel after filing");
});

const retry = handler<Retry, Queue>((event, { parcels }) => {
  const held = parcels.find((parcel) => rowKey(parcel) === event.key);
  if (held !== undefined) {
    held.attempts += event.additional;
  }
});

const reroute = handler<Route, Queue>((event, { parcels }) => {
  const held = parcels.find((parcel) => rowKey(parcel) === event.key);
  if (held !== undefined) {
    Object.assign(
      held,
      {
        destination: event.destination,
        attempts: held.attempts + 1,
      } satisfies Partial<Parcel>,
    );
  }
});

export default pattern<Queue, View>(({ parcels }) => ({
  parcels: parcels.toSorted(compareRowKeys).map((parcel) => ({
    key: rowKey(parcel),
    destination: parcel.destination,
    attempts: parcel.attempts,
  })),
  file: file({ parcels }),
  retry: retry({ parcels }),
  reroute: reroute({ parcels }),
}));
