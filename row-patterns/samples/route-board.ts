import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type LocalRelation,
  requestId,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Notice {
  caption: string;
}

interface Departure extends Notice {
  route: string;
}

interface Reminder extends Notice, Statement {
  line: string;
}

interface Preference {
  route: string;
}

interface State {
  departures: PerSpace<LocalRelation<Departure, "writer">>;
  reminders: PerUser<
    LocalRelation<Reminder, "issuer", "issuer">
  >;
  preferences: PerUser<LocalRelation<Preference, "self", "self">>;
}

interface Window {
  rows: { $key: string; caption: string }[];
}

interface Output {
  departures: Window;
  reminders: Window;
  addDeparture: Verb<Departure>;
  addReminder: Verb<Omit<Reminder, "issuer">>;
  selectRoute: Verb<Preference>;
}

const Results = pattern<{
  route: string | null;
  search: (route: string | null) => readonly Notice[];
}, Window>(({ route, search }) => ({
  rows: search(route).toSorted(compareRowKeys).slice(0, 20).map((row) => ({
    $key: rowKey(row),
    caption: row.caption,
  })),
}));

const addDeparture = handler<Departure, Pick<State, "departures">>(
  (event, { departures }) => {
    departures.putKey(requestId(), {
      route: event.route,
      caption: event.caption,
    });
  },
);

const addReminder = handler<Omit<Reminder, "issuer">, Pick<State, "reminders">>(
  (event, { reminders }, { issuer }) => {
    reminders.putKey(compositeKey(issuer, requestId()), {
      line: event.line,
      caption: event.caption,
    });
  },
);

const selectRoute = handler<Preference, Pick<State, "preferences">>(
  (event, { preferences }, { issuer }) => {
    preferences.putKey(issuer, { route: event.route });
  },
);

export default pattern<State, Output>(
  ({ departures, reminders, preferences }, { viewer }) => ({
    departures: Results({
      route: preferences.field(viewer, "route"),
      search: (route) => departures.filter((stop) => stop.route === route),
    }),
    reminders: Results({
      route: preferences.field(viewer, "route"),
      search: (route) => reminders.filter((note) => note.line === route),
    }),
    addDeparture: addDeparture({ departures }),
    addReminder: addReminder({ reminders }),
    selectRoute: selectRoute({ preferences }),
  }),
);
