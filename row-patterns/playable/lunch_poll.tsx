import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  calendarField,
  civilDate,
  compareRowKeys,
  compareText,
  compositeKey,
  countBy,
  type Integer,
  type LocalRelation,
  mixedIssuerStorage,
  rankedRows,
  requestId,
  require,
  rollupBy,
  rowKey,
  seedRows,
  submit,
  sumRows,
  template,
  textRows,
} from "@commonfabric/pattern-language/prototype";

import { PollOptionCard } from "./lunch-poll-option-card.child.tsx";

interface Option {
  title: string;
  ordinal: Integer;
}

interface Participant {
  name: string;
}

interface Vote extends Statement {
  optionId: string;
  color: string;
}

interface PeriodVote extends Vote {
  day: Integer;
  round: Integer;
}

interface PeriodRound {
  round: Integer;
}

interface HostClaim {
  epoch: Integer;
}

interface Visit {
  title: string;
  day: Integer;
  ordinal: Integer;
  green: Integer;
  yellow: Integer;
  red: Integer;
}

interface Poll {
  options: PerSpace<LocalRelation<Option, "writer">>;
  hosts: PerSpace<LocalRelation<HostClaim, "self">>;
  roster: PerSpace<LocalRelation<Participant, "self">>;
  votes: PerSpace<LocalRelation<Vote, "issuer">>;
  periodVotes: PerSpace<LocalRelation<PeriodVote, "issuer">>;
  periodRound: PerSpace<LocalRelation<PeriodRound, "writer">>;
  visits: PerSpace<LocalRelation<Visit, "writer">>;
}

interface Cast {
  optionId: string;
  color: string;
}

interface OptionCard {
  $key: string;
  title: string;
}

interface Tally {
  key: string;
  count: Integer;
}

interface RankedOption extends OptionCard {
  ordinal: Integer;
  red: Integer;
  green: Integer;
  yellow: Integer;
}

interface PlaceStat {
  $key: string;
  count: Integer;
  green: Integer;
  yellow: Integer;
  red: Integer;
}

interface Visible {
  options: OptionCard[];
  joined: boolean;
  canManage: boolean;
  tallies: { red: Tally[]; green: Tally[]; yellow: Tally[] };
  ownVotes: Cast[];
  participants: Participant[];
  ranking: RankedOption[];
  recentVisits: ({ $key: string } & Visit)[];
  visitCount: Integer;
  placeStats: PlaceStat[];
}

interface Verbs {
  join: Verb<Participant>;
  cast: Verb<Cast>;
  clearMyVote: Verb<Pick<Cast, "optionId">>;
  claimHost: Verb<Record<string, never>>;
  addOption: Verb<{ title: string }>;
  editOption: Verb<{ optionId: string; title: string }>;
  removeOption: Verb<{ optionId: string }>;
  resetVotes: Verb<Record<string, never>>;
  logVisit: Verb<{ optionId: string }>;
  logVisitOn: Verb<{ optionId: string; day: Integer }>;
  removeVisit: Verb<{ visitId: string }>;
}

type Output = Visible & Verbs & { [UI]: unknown };

export const initial = seedRows({
  options: {
    noodles: { title: "Noodles", ordinal: 0 },
    salad: { title: "Salad", ordinal: 1 },
    tacos: { title: "Tacos", ordinal: 2 },
    pizza: { title: "Pizza", ordinal: 3 },
    sushi: { title: "Sushi", ordinal: 4 },
    dumplings: { title: "Dumplings", ordinal: 5 },
    soup: { title: "Soup", ordinal: 6 },
    curry: { title: "Curry", ordinal: 7 },
    sandwiches: { title: "Sandwiches", ordinal: 8 },
    falafel: { title: "Falafel", ordinal: 9 },
  },
});

const join = handler<Participant, Pick<Poll, "roster" | "hosts">>(
  (event, { roster, hosts }, { issuer }) => {
    const name = event.name.trim();
    require(name !== "");
    hosts.putKey(issuer, { epoch: 1 }, roster.length === 0);
    roster.putKey(issuer, { name: name }, roster.hasKey(issuer) === false);
  },
);

const cast = handler<
  Cast,
  Pick<Poll, "roster" | "options" | "periodVotes" | "periodRound">
>(
  (
    event,
    { roster, options, periodVotes, periodRound },
    { issuer, utcDay },
  ) => {
    require(utcDay !== 0);
    require(roster.hasKey(issuer));
    require(options.hasKey(event.optionId));
    require(
      event.color === "red"
        ? true
        : event.color === "green"
        ? true
        : event.color === "yellow",
    );
    const round = periodRound.hasKey("active")
      ? periodRound.field("active", "round")!
      : 0;
    const key = compositeKey(issuer, event.optionId, utcDay, round);
    if (periodVotes.field(key, "color") === event.color) {
      periodVotes.deleteKey(key);
    } else {
      periodVotes.putKey(key, {
        optionId: event.optionId,
        color: event.color,
        day: utcDay,
        round: round,
      });
    }
  },
);

const clearMyVote = handler<
  Pick<Cast, "optionId">,
  Pick<Poll, "periodVotes" | "periodRound">
>(
  (event, { periodVotes, periodRound }, { issuer, utcDay }) => {
    require(utcDay !== 0);
    const round = periodRound.hasKey("active")
      ? periodRound.field("active", "round")!
      : 0;
    periodVotes.deleteKey(compositeKey(issuer, event.optionId, utcDay, round));
  },
);

const resetVotes = handler<
  Record<string, never>,
  Pick<Poll, "hosts" | "periodRound">
>(
  (_, { hosts, periodRound }, { issuer }) => {
    require(hosts.hasKey(issuer));
    require(
      hosts.field(issuer, "epoch") ===
        hosts.reduce(
          (latest, claim) => Math.max(latest, claim.epoch),
          hosts[0]?.epoch ?? 0,
        ),
    );
    const next = periodRound.hasKey("active")
      ? periodRound.field("active", "round")! + 1
      : 1;
    periodRound.putKey("active", { round: next });
  },
);

const claimHost = handler<
  Record<string, never>,
  Pick<Poll, "roster" | "hosts">
>(
  (_, { roster, hosts }, { issuer }) => {
    require(roster.hasKey(issuer));
    hosts.putKey(issuer, {
      epoch: hosts.reduce((latest, claim) =>
        Math.max(latest, claim.epoch), hosts[0]?.epoch ?? 0) + 1,
    });
  },
);

const addOption = handler<{ title: string }, Pick<Poll, "options" | "hosts">>(
  (event, { options, hosts }, { issuer }) => {
    require(hosts.hasKey(issuer));
    require(
      hosts.field(issuer, "epoch") ===
        hosts.reduce(
          (latest, claim) => Math.max(latest, claim.epoch),
          hosts[0]?.epoch ?? 0,
        ),
    );
    const title = event.title.trim();
    require(title !== "");
    options.putKey(requestId(), {
      title: title,
      ordinal: options.reduce((latest, option) =>
        Math.max(latest, option.ordinal), options[0]?.ordinal ?? 0) + 1,
    });
  },
);

const editOption = handler<
  { optionId: string; title: string },
  Pick<Poll, "options" | "hosts">
>(
  (event, { options, hosts }, { issuer }) => {
    require(hosts.hasKey(issuer));
    require(
      hosts.field(issuer, "epoch") ===
        hosts.reduce(
          (latest, claim) => Math.max(latest, claim.epoch),
          hosts[0]?.epoch ?? 0,
        ),
    );
    require(options.hasKey(event.optionId));
    const title = event.title.trim();
    require(title !== "");
    options.putKey(event.optionId, {
      title: title,
      ordinal: options.field(event.optionId, "ordinal")!,
    });
  },
);

const removeOption = handler<
  Pick<Cast, "optionId">,
  Pick<Poll, "options" | "hosts">
>(
  (event, { options, hosts }, { issuer }) => {
    require(hosts.hasKey(issuer));
    require(
      hosts.field(issuer, "epoch") ===
        hosts.reduce(
          (latest, claim) => Math.max(latest, claim.epoch),
          hosts[0]?.epoch ?? 0,
        ),
    );
    require(options.hasKey(event.optionId));
    options.deleteKey(event.optionId);
  },
);

const logVisit = handler<
  { optionId: string },
  Pick<Poll, "hosts" | "options" | "periodRound" | "periodVotes" | "visits">
>((
  event,
  { hosts, options, periodRound, periodVotes, visits },
  { issuer, utcDay },
) => {
  require(hosts.hasKey(issuer));
  require(
    hosts.field(issuer, "epoch") === hosts.reduce(
      (latest, claim) => Math.max(latest, claim.epoch),
      hosts[0]?.epoch ?? 0,
    ),
  );
  require(utcDay !== 0);
  require(options.hasKey(event.optionId));
  require(visits.length !== 200);
  const round = periodRound.hasKey("active")
    ? periodRound.field("active", "round")!
    : 0;
  visits.putKey(requestId(), {
    title: options.field(event.optionId, "title")!,
    ordinal: visits.reduce((latest, visit) =>
      Math.max(latest, visit.ordinal), visits[0]?.ordinal ?? 0) + 1,
    day: utcDay,
    green: periodVotes.filter((vote) =>
      vote.optionId === event.optionId && vote.day === utcDay &&
      vote.round === round && vote.color === "green"
    ).length,
    yellow: periodVotes.filter((vote) =>
      vote.optionId === event.optionId && vote.day === utcDay &&
      vote.round === round && vote.color === "yellow"
    ).length,
    red: periodVotes.filter((vote) =>
      vote.optionId === event.optionId && vote.day === utcDay &&
      vote.round === round && vote.color === "red"
    ).length,
  });
});

const logVisitOn = handler<
  { optionId: string; day: Integer },
  Pick<Poll, "hosts" | "options" | "periodRound" | "periodVotes" | "visits">
>((
  event,
  { hosts, options, periodRound, periodVotes, visits },
  { issuer, utcDay },
) => {
  require(hosts.hasKey(issuer));
  require(
    hosts.field(issuer, "epoch") === hosts.reduce(
      (latest, claim) => Math.max(latest, claim.epoch),
      hosts[0]?.epoch ?? 0,
    ),
  );
  require(utcDay !== 0);
  require(event.day >= 1 && event.day <= utcDay);
  require(options.hasKey(event.optionId));
  require(visits.length !== 200);
  const round = periodRound.hasKey("active")
    ? periodRound.field("active", "round")!
    : 0;
  visits.putKey(requestId(), {
    title: options.field(event.optionId, "title")!,
    ordinal: visits.reduce((latest, visit) =>
      Math.max(latest, visit.ordinal), visits[0]?.ordinal ?? 0) + 1,
    day: event.day,
    green: periodVotes.filter((vote) =>
      vote.optionId === event.optionId && vote.day === utcDay &&
      vote.round === round && vote.color === "green"
    ).length,
    yellow: periodVotes.filter((vote) =>
      vote.optionId === event.optionId && vote.day === utcDay &&
      vote.round === round && vote.color === "yellow"
    ).length,
    red: periodVotes.filter((vote) =>
      vote.optionId === event.optionId && vote.day === utcDay &&
      vote.round === round && vote.color === "red"
    ).length,
  });
});

const removeVisit = handler<
  { visitId: string },
  Pick<Poll, "hosts" | "visits">
>(
  (event, { hosts, visits }, { issuer }) => {
    require(hosts.hasKey(issuer));
    require(
      hosts.field(issuer, "epoch") === hosts.reduce(
        (latest, claim) => Math.max(latest, claim.epoch),
        hosts[0]?.epoch ?? 0,
      ),
    );
    require(visits.hasKey(event.visitId));
    visits.deleteKey(event.visitId);
  },
);

export const ballotStorage = mixedIssuerStorage("periodVotes", {
  issuer: "issuer",
  optionId: "option_id",
  color: "color",
  day: "day",
  round: "round",
});

export default pattern<Poll, Output>((
  { options, roster, periodVotes, periodRound, hosts, visits },
  { viewer, utcDay },
) => {
  const round = periodRound.hasKey("active")
    ? periodRound.field("active", "round")!
    : 0;
  return {
    options: options.toSorted((a, b) =>
      (a.ordinal - b.ordinal) || compareRowKeys(a, b)
    )
      .map((row) => ({ $key: rowKey(row), title: row.title })),
    joined: roster.hasKey(viewer),
    canManage: hosts.field(viewer, "epoch") ===
      hosts.reduce(
        (latest, claim) => Math.max(latest, claim.epoch),
        hosts[0]?.epoch ?? 0,
      ),
    tallies: {
      red: countBy(
        periodVotes.filter((vote) =>
          vote.day === utcDay && vote.round === round && vote.color === "red" &&
          options.hasKey(vote.optionId)
        ),
        "optionId",
      ),
      green: countBy(
        periodVotes.filter((vote) =>
          vote.day === utcDay && vote.round === round &&
          vote.color === "green" && options.hasKey(vote.optionId)
        ),
        "optionId",
      ),
      yellow: countBy(
        periodVotes.filter((vote) =>
          vote.day === utcDay && vote.round === round &&
          vote.color === "yellow" && options.hasKey(vote.optionId)
        ),
        "optionId",
      ),
    },
    ownVotes: periodVotes.filter((vote) =>
      vote.issuer === viewer && vote.day === utcDay && vote.round === round &&
      options.hasKey(vote.optionId)
    )
      .toSorted((a, b) =>
        compareText(a.optionId, b.optionId) || compareRowKeys(a, b)
      )
      .map((vote) => ({ optionId: vote.optionId, color: vote.color })),
    participants: roster.toSorted(compareRowKeys).map((row) => ({
      name: row.name,
    })),
    ranking: options.map((row) => ({
      $key: rowKey(row),
      title: row.title,
      ordinal: row.ordinal,
      red: periodVotes.filter((vote) =>
        vote.optionId === rowKey(row) && vote.day === utcDay &&
        vote.round === round && vote.color === "red"
      ).length,
      green: periodVotes.filter((vote) =>
        vote.optionId === rowKey(row) && vote.day === utcDay &&
        vote.round === round && vote.color === "green"
      ).length,
      yellow: periodVotes.filter((vote) =>
        vote.optionId === rowKey(row) && vote.day === utcDay &&
        vote.round === round && vote.color === "yellow"
      ).length,
    })).toSorted((a, b) =>
      (a.red - b.red) || (b.green - a.green) || (a.ordinal - b.ordinal)
    ),
    placeStats: rollupBy(
      visits,
      "title",
      ["green", "yellow", "red"],
      ["count", "green"],
      "ordinal",
      200,
      5,
    ),
    visitCount: visits.length,
    recentVisits: visits.toSorted((a, b) =>
      (b.day - a.day) || (b.ordinal - a.ordinal) || compareRowKeys(a, b)
    ).slice(0, 8).map((visit) => ({
      $key: rowKey(visit),
      title: visit.title,
      day: visit.day,
      ordinal: visit.ordinal,
      green: visit.green,
      yellow: visit.yellow,
      red: visit.red,
    })),
    logVisit: logVisit({ hosts, options, periodRound, periodVotes, visits }),
    logVisitOn: logVisitOn({
      hosts,
      options,
      periodRound,
      periodVotes,
      visits,
    }),
    removeVisit: removeVisit({ hosts, visits }),
    join: join({ roster, hosts }),
    claimHost: claimHost({ roster, hosts }),
    addOption: addOption({ options, hosts }),
    editOption: editOption({ options, hosts }),
    removeOption: removeOption({ options, hosts }),
    resetVotes: resetVotes({ hosts, periodRound }),
    cast: cast({ options, roster, periodVotes, periodRound }),
    clearMyVote: clearMyVote({ periodVotes, periodRound }),
    [UI]: template((view: Visible, verbs: Verbs) => (
      <div className="stack poll-shell poll-compact">
        <section className="panel poll-intro" aria-label="Poll details">
          <div className="poll-header">
            <h2>Where should we eat?</h2>
            {view.canManage && <span className="poll-host-badge">Host</span>}
          </div>
          <p className="poll-meta">
            <span className="poll-period" data-poll-period="">
              {calendarField("date")
                ? civilDate(calendarField("date"), "full") + " · " +
                  calendarField("timezone")
                : ""}
            </span>
            <span>
              {view.participants.length}
              {" joined · "}
              {view.options.length}
              {" options"}
              <span>
                {" · "}
                {sumRows(view.ranking, ["green", "yellow", "red"])}
                {sumRows(view.ranking, ["green", "yellow", "red"]) === 1
                  ? " vote today"
                  : " votes today"}
              </span>
            </span>
          </p>
          <ol
            className="poll-participants"
            aria-label="Participants"
          >
            {textRows(view.participants, "name").map((row) => (
              <li key={row.$key}>{row.name}</li>
            ))}
          </ol>
        </section>
        {view.joined
          ? null
          : (
            <section className="panel join poll-join" data-writer-only="">
              <h2>Join the poll</h2>
              {view.participants.length === 0 && (
                <p className="meta">First to join becomes the host.</p>
              )}
              <form className="form" onSubmit={submit(verbs.join)}>
                <label className="field">
                  Your name<input name="name" maxLength={80} required />
                </label>
                <button type="submit" className="primary">Join</button>
              </form>
            </section>
          )}
        {view.ranking.some((tally) =>
            tally.red + tally.green + tally.yellow
          )
          ? (
            <section className="poll-leader" aria-label="Top choice">
              <p className="poll-label">
                <span aria-hidden="true">🏆</span> Top choice
              </p>
              <h3>{view.ranking[0]?.title ?? ""}</h3>
              <p className="meta">
                {view.ranking[0]?.green ?? 0}
                {" liked · "}
                {view.ranking[0]?.yellow ?? 0}
                {" neutral · "}
                {view.ranking[0]?.red ?? 0}
                {" ruled out"}
              </p>
            </section>
          )
          : (
            <section
              className="poll-leader poll-leader-empty"
              aria-label="Poll tally"
            >
              <p className="poll-label">Current tally</p>
              <h3>No votes yet</h3>
              <p className="meta">Vote to reveal the top choice.</p>
            </section>
          )}
        {view.options.length && (
          <details className="poll-standings">
            <summary>All options · ranked</summary>
            <ol>
              {view.ranking.map((item, index) => (
                <li key={item.$key}>
                  <span className="poll-standing-title">
                    {"#" + (index + 1) + " " + item.title}
                  </span>
                  <span
                    className="poll-tally green"
                    aria-label={item.green + " liked"}
                  >
                    {item.green}
                  </span>
                  <span
                    className="poll-tally yellow"
                    aria-label={item.yellow + " neutral"}
                  >
                    {item.yellow}
                  </span>
                  <span
                    className="poll-tally red"
                    aria-label={item.red + " ruled out"}
                  >
                    {item.red}
                  </span>
                </li>
              ))}
            </ol>
          </details>
        )}
        <section className="poll-ballot">
          <h2>Vote on lunch options</h2>
          {view.options.length === 0 && (
            <p className="poll-empty">
              {view.canManage
                ? "Add the first option in the host controls."
                : "No options yet."}
            </p>
          )}
          <ol className="ranking">
            {rankedRows(view.ranking, view.options).map((item, index) => (
              <PollOptionCard
                key={item.$key}
                item={item}
                model={view}
                index={index}
                verbs={{
                  cast: verbs.cast,
                  clearMyVote: verbs.clearMyVote,
                  removeOption: verbs.removeOption,
                  logVisit: verbs.logVisit,
                }}
              />
            ))}
          </ol>
        </section>
        {view.visitCount && (
          <section className="panel poll-visits" aria-label="Recent visits">
            <h2>Recently eaten</h2>
            {view.canManage && view.visitCount === 200 && (
              <p role="status">
                Visit history is full. Remove a visit to make room.
              </p>
            )}
            <ol className="visit-list">
              {view.recentVisits.map((visit) => (
                <li key={visit.$key}>
                  <div>
                    <h3>{visit.title}</h3>
                    <p className="meta" data-visit-day={visit.day}>
                      {civilDate(visit.day, "medium")}
                    </p>
                    <p className="meta">
                      {visit.green}
                      {" liked · "}
                      {visit.yellow}
                      {" neutral · "}
                      {visit.red}
                      {" ruled out"}
                    </p>
                    {view.canManage && (
                      <details data-writer-only="">
                        <summary>{"Remove visit to " + visit.title}</summary>
                        <button
                          type="button"
                          data-browser-activation=""
                          onClick={() =>
                            verbs.removeVisit({ visitId: visit.$key })}
                        >
                          Yes, remove visit
                        </button>
                      </details>
                    )}
                  </div>
                </li>
              ))}
            </ol>
          </section>
        )}
        {view.placeStats.length && (
          <section className="panel poll-stats" aria-label="Lunch stats">
            <h2>
              <span aria-hidden="true">📊</span> Lunch stats
            </h2>
            <ol>
              {view.placeStats.map((place) => (
                <li key={place.$key}>
                  <span className="poll-place-title">{place.$key}</span>
                  <span aria-label={place.count + " visits"}>
                    {place.count + "×"}
                  </span>
                  <span
                    className="poll-tally green"
                    aria-label={place.green + " liked"}
                  >
                    {place.green}
                  </span>
                  <span
                    className="poll-tally yellow"
                    aria-label={place.yellow + " neutral"}
                  >
                    {place.yellow}
                  </span>
                  <span
                    className="poll-tally red"
                    aria-label={place.red + " ruled out"}
                  >
                    {place.red}
                  </span>
                </li>
              ))}
            </ol>
          </section>
        )}
        {view.joined && (
          <section
            className="panel poll-host-controls"
            data-writer-only=""
            aria-label="Poll host"
          >
            <h2>Poll host</h2>
            {view.canManage
              ? (
                <div className="stack">
                  <form className="form" onSubmit={submit(verbs.addOption)}>
                    <label className="field">
                      New option<input name="title" maxLength={120} required />
                    </label>
                    <button type="submit" className="primary">
                      Add option
                    </button>
                  </form>
                  {view.visitCount === 200 ? null : (
                    <form
                      className="form poll-backdate"
                      onSubmit={submit(verbs.logVisitOn)}
                    >
                      <label className="field">
                        Restaurant<select name="optionId">
                          {view.options.map((option) => (
                            <option key={option.$key} value={option.$key}>
                              {option.title}
                            </option>
                          ))}
                        </select>
                      </label>
                      <label className="field">
                        Visit date<input
                          type="date"
                          name="day"
                          required
                          max={calendarField("date")}
                        />
                      </label>
                      <button type="submit" className="primary">
                        Record dated visit
                      </button>
                    </form>
                  )}
                  <details>
                    <summary>Reset votes</summary>
                    <p>Clear current votes for every participant?</p>
                    <button
                      type="button"
                      data-browser-activation=""
                      onClick={() =>
                        verbs.resetVotes({})}
                    >
                      Yes, reset
                    </button>
                  </details>
                  <form className="form" onSubmit={submit(verbs.editOption)}>
                    <label className="field">
                      Option to edit<select name="optionId">
                        {view.options.map((option) => (
                          <option key={option.$key} value={option.$key}>
                            {option.title}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="field">
                      Updated option title<input
                        name="title"
                        maxLength={120}
                        required
                      />
                    </label>
                    <button type="submit" className="primary">
                      Save option title
                    </button>
                  </form>
                </div>
              )
              : (
                <div>
                  <p className="meta">
                    Joined participants can take over as host.
                  </p>
                  <button
                    type="button"
                    data-browser-activation=""
                    onClick={() => verbs.claimHost({})}
                  >
                    Claim host
                  </button>
                </div>
              )}
          </section>
        )}
      </div>
    )),
  };
});
