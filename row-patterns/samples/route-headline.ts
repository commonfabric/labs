import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compositeKey,
  type LocalRelation,
} from "@commonfabric/pattern-language/prototype";

interface Notice {
  route: string;
  caption: string;
}

interface Reminder extends Notice, Statement {}

interface Preference {
  route: string;
}

interface State {
  departures: PerSpace<LocalRelation<Notice, "writer">>;
  reminders: PerUser<LocalRelation<Reminder, "issuer", "issuer">>;
  preferences: PerUser<LocalRelation<Preference, "self", "self">>;
}

interface RecordNotice extends Notice {
  key: string;
}

interface Readout {
  departure: string;
  reminder: string;
  recordDeparture: Verb<RecordNotice>;
  recordReminder: Verb<RecordNotice>;
  chooseRoute: Verb<Preference>;
}

const departure = handler<RecordNotice, Pick<State, "departures">>(
  (event, { departures }) => {
    departures.putKey(event.key, {
      route: event.route,
      caption: event.caption,
    });
  },
);
const reminder = handler<RecordNotice, Pick<State, "reminders">>(
  (event, { reminders }, { issuer }) => {
    reminders.putKey(compositeKey(issuer, event.key), {
      route: event.route,
      caption: event.caption,
    });
  },
);
const choose = handler<Preference, Pick<State, "preferences">>(
  (event, { preferences }, { issuer }) => {
    preferences.putKey(issuer, { route: event.route });
  },
);

export default pattern<State, Readout>(
  ({ departures, reminders, preferences }, { viewer }) => {
    const route = preferences.field(viewer, "route");
    const firstDeparture = departures.find((row) => row.route === route);
    const firstReminder = reminders.find((row) => row.route === route);
    return {
      departure: firstDeparture?.caption ?? "No departure",
      reminder: firstReminder?.caption ?? "No reminder",
      recordDeparture: departure({ departures }),
      recordReminder: reminder({ reminders }),
      chooseRoute: choose({ preferences }),
    };
  },
);
