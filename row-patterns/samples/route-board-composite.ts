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
  type Integer,
  type LocalRelation,
  requestId,
  require,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Notice {
  caption: string;
}

interface Departure extends Notice {
  route: string;
  service: Integer;
}

interface Reminder extends Notice, Statement {
  line: string;
  service: Integer;
}

interface Preference {
  route: string;
  service: Integer;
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
  addDeparture: Verb<Departure & { expected: Integer }>;
  addReminder: Verb<Omit<Reminder, "issuer">>;
  selectRoute: Verb<Preference>;
}

const Results = pattern<{
  route: string | null;
  service: Integer | null;
  search: (route: string | null, service: Integer | null) => readonly Notice[];
}, Window>(({ route, search, service }) => ({
  rows: search(route, service).toSorted(compareRowKeys).slice(0, 20).map((
    row,
  ) => ({
    $key: rowKey(row),
    caption: row.caption,
  })),
}));

const RouteResults = pattern<{
  route: string | null;
  service: Integer | null;
  source: (route: string | null, service: Integer | null) => readonly Notice[];
}, Window>(({ route, service, source }) =>
  Results({ route, service, search: source })
);

const addDeparture = handler<
  Departure & { expected: Integer },
  Pick<State, "departures">
>(
  (event, { departures }) => {
    departures.putKey(requestId(), {
      route: event.route,
      caption: event.caption,
      service: event.service,
    });
    require(
      departures.filter((row) =>
        row.route === event.route && row.service === event.service
      ).length === event.expected,
    );
  },
);

const addReminder = handler<Omit<Reminder, "issuer">, Pick<State, "reminders">>(
  (event, { reminders }, { issuer }) => {
    reminders.putKey(compositeKey(issuer, requestId()), {
      line: event.line,
      service: event.service,
      caption: event.caption,
    });
  },
);

const selectRoute = handler<Preference, Pick<State, "preferences">>(
  (event, { preferences }, { issuer }) => {
    preferences.putKey(issuer, { route: event.route, service: event.service });
  },
);

export default pattern<State, Output>(
  ({ departures, reminders, preferences }, { viewer }) => {
    const defaultRoute = "A";
    const defaultService = 1;
    const departuresOn = (route: string | null, service: Integer | null) =>
      departures.filter((stop) =>
        stop.route === (route ?? defaultRoute) &&
        stop.service === (service ?? defaultService)
      );
    const remindersOn = (route: string | null, service: Integer | null) =>
      reminders.filter((note) =>
        note.line === (route ?? defaultRoute) &&
        note.service === (service ?? defaultService)
      );
    const route = preferences.field(viewer, "route");
    const service = preferences.field(viewer, "service");
    return {
      departures: RouteResults({ route, service, source: departuresOn }),
      reminders: RouteResults({ route, service, source: remindersOn }),
      addDeparture: addDeparture({ departures }),
      addReminder: addReminder({ reminders }),
      selectRoute: selectRoute({ preferences }),
    };
  },
);
