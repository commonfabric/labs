import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  inputQuery,
  type LocalRelation,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Notice {
  caption: string;
  route: string;
}

interface Preference {
  selectedRoute: string;
}

interface State {
  notices: PerSpace<LocalRelation<Notice, "owner">>;
  preferences: PerUser<LocalRelation<Preference, "self", "self">>;
}

interface View {
  listed: { $key: string; caption: string }[];
}

interface Verbs {
  choose: Verb<Preference>;
}

type Output = View & Verbs & { [UI]: unknown };

const _query = inputQuery("notices", "route", "preferences", "selectedRoute");

const choose = handler<Preference, Pick<State, "preferences">>(
  (event, { preferences }, { issuer }) => {
    preferences.putKey(issuer, { selectedRoute: event.selectedRoute });
  },
);

export default pattern<State, Output>(({ notices, preferences }) => ({
  listed: notices.toSorted(compareRowKeys).slice(0, 20).map((row) => ({
    $key: rowKey(row),
    caption: row.caption,
  })),
  choose: choose({ preferences }),
  [UI]: template((view: View, verbs: Verbs) => (
    <section aria-label="Route departures">
      <form onSubmit={submit(verbs.choose)}>
        <label>
          Route<input name="selectedRoute" required />
        </label>
        <button type="submit">Show departures</button>
      </form>
      <h2>Matching departures</h2>
      <ol aria-label="Matching departures">
        {view.listed.map((row) => <li key={row.$key}>{row.caption}</li>)}
      </ol>
    </section>
  )),
}));
