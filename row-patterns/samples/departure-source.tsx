import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  exportQuery,
  type LocalRelation,
  requestId,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Departure {
  route: string;
  caption: string;
  operatorNote: string;
}

interface State {
  departures: PerSpace<LocalRelation<Departure, "writer">>;
}

interface View {
  published: { $key: string; caption: string }[];
}

interface Verbs {
  addDeparture: Verb<Departure>;
}

type Output = View & Verbs & { [UI]: unknown };

const _query = exportQuery("departures", "route", ["caption", "route"], 20);

const addDeparture = handler<Departure, State>((event, { departures }) => {
  departures.putKey(requestId(), {
    route: event.route,
    caption: event.caption,
    operatorNote: event.operatorNote,
  });
});

export default pattern<State, Output>(({ departures }) => ({
  published: departures.toSorted(compareRowKeys).slice(0, 20).map((row) => ({
    $key: rowKey(row),
    caption: row.caption,
  })),
  addDeparture: addDeparture({ departures }),
  [UI]: template((view: View, verbs: Verbs) => (
    <section aria-label="Departure feed">
      <form onSubmit={submit(verbs.addDeparture, { operatorNote: "" })}>
        <label>
          Route<input name="route" required />
        </label>
        <label>
          Departure<input name="caption" required />
        </label>
        <button type="submit">Add departure</button>
      </form>
      <h2>Recent departures</h2>
      <ol aria-label="Recent departures">
        {view.published.map((row) => <li key={row.$key}>{row.caption}</li>)}
      </ol>
    </section>
  )),
}));
