import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  type LocalRelation,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Instrument {
  status: string;
  reviewed: boolean;
}

interface Inventory {
  instruments: PerSpace<LocalRelation<Instrument, "writer">>;
}

interface PutInstrument extends Instrument {
  key: string;
}

interface Projection {
  someAvailable: boolean;
  allReviewed: boolean;
}

interface Verbs {
  put: Verb<PutInstrument>;
}

const put = handler<PutInstrument, Inventory>((event, { instruments }) => {
  instruments.putKey(event.key, {
    status: event.status,
    reviewed: event.reviewed,
  });
});

export default pattern<Inventory, Projection & Verbs & { [UI]: unknown }>((
  { instruments },
) => ({
  someAvailable: instruments.some((row) => row.status === "available"),
  allReviewed: instruments.every((row) => row.reviewed !== false),
  put: put({ instruments }),
  [UI]: template((view: Projection, _verbs: Verbs) => (
    <section aria-label="Instrument inventory">
      <h2>Instrument inventory</h2>
      <p>
        {view.someAvailable
          ? "Instrument available"
          : "No instrument available"}
      </p>
      <p>{view.allReviewed ? "All reviewed" : "Review outstanding"}</p>
    </section>
  )),
}));
