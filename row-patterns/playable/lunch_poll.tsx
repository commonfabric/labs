import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compareText,
  compositeKey,
  countBy,
  type Integer,
  type LocalRelation,
  requestId,
  require,
  rowKey,
  seedRows,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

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

interface HostClaim {
  epoch: Integer;
}

interface Poll {
  options: PerSpace<LocalRelation<Option, "writer">>;
  hosts: PerSpace<LocalRelation<HostClaim, "self">>;
  roster: PerSpace<LocalRelation<Participant, "self">>;
  votes: PerSpace<LocalRelation<Vote, "issuer">>;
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

interface Visible {
  options: OptionCard[];
  joined: boolean;
  canManage: boolean;
  tallies: { red: Tally[]; green: Tally[]; yellow: Tally[] };
  ownVotes: Cast[];
  participants: Participant[];
  ranking: RankedOption[];
}

interface Verbs {
  join: Verb<Participant>;
  cast: Verb<Cast>;
  clearMyVote: Verb<Pick<Cast, "optionId">>;
  claimHost: Verb<Record<string, never>>;
  addOption: Verb<{ title: string }>;
  editOption: Verb<{ optionId: string; title: string }>;
  removeOption: Verb<{ optionId: string }>;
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

const cast = handler<Cast, Pick<Poll, "roster" | "options" | "votes">>(
  (event, { roster, options, votes }, { issuer }) => {
    require(roster.hasKey(issuer));
    require(options.hasKey(event.optionId));
    require(
      event.color === "red"
        ? true
        : event.color === "green"
        ? true
        : event.color === "yellow",
    );
    const key = compositeKey(issuer, event.optionId);
    if (votes.field(key, "color") === event.color) {
      votes.deleteKey(key);
    } else {
      votes.putKey(key, { optionId: event.optionId, color: event.color });
    }
  },
);

const clearMyVote = handler<Pick<Cast, "optionId">, Pick<Poll, "votes">>(
  (event, { votes }, { issuer }) => {
    votes.deleteKey(compositeKey(issuer, event.optionId));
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

export default pattern<Poll, Output>((
  { options, roster, votes, hosts },
  { viewer },
) => ({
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
      votes.filter((vote) =>
        vote.color === "red" && options.hasKey(vote.optionId)
      ),
      "optionId",
    ),
    green: countBy(
      votes.filter((vote) =>
        vote.color === "green" && options.hasKey(vote.optionId)
      ),
      "optionId",
    ),
    yellow: countBy(
      votes.filter((vote) =>
        vote.color === "yellow" && options.hasKey(vote.optionId)
      ),
      "optionId",
    ),
  },
  ownVotes: votes.filter((vote) =>
    vote.issuer === viewer && options.hasKey(vote.optionId)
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
    red:
      votes.filter((vote) =>
        vote.optionId === rowKey(row) && vote.color === "red"
      ).length,
    green:
      votes.filter((vote) =>
        vote.optionId === rowKey(row) && vote.color === "green"
      ).length,
    yellow:
      votes.filter((vote) =>
        vote.optionId === rowKey(row) && vote.color === "yellow"
      ).length,
  })).toSorted((a, b) =>
    (a.red - b.red) || (b.green - a.green) || (a.ordinal - b.ordinal)
  ),
  join: join({ roster, hosts }),
  claimHost: claimHost({ roster, hosts }),
  addOption: addOption({ options, hosts }),
  editOption: editOption({ options, hosts }),
  removeOption: removeOption({ options, hosts }),
  cast: cast({ options, roster, votes }),
  clearMyVote: clearMyVote({ votes }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <div className="stack">
      <section className="panel poll-intro" aria-label="Poll details">
        <h2>Where should we eat?</h2>
        <p className="meta">
          {view.participants.length}
          {" joined · "}
          {view.options.length}
          {" options"}
        </p>
        {view.ranking.some((tally) => tally.red + tally.green + tally.yellow) &&
          (
            <section className="poll-leader" aria-label="Top choice">
              <p className="poll-label">Top choice</p>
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
          )}
      </section>
      {view.joined ? null : (
        <section className="panel join" data-writer-only="">
          <h2>Join the poll</h2>
          <form className="form" onSubmit={submit(verbs.join)}>
            <label className="field">
              Your name<input name="name" maxLength={80} required />
            </label>
            <button type="submit" className="primary">Join</button>
          </form>
        </section>
      )}
      <section className="panel">
        <h2>Ranked lunch options</h2>
        <p className="meta">Fewer rule-outs rank first. Likes break ties.</p>
        <ol className="ranking">
          {view.ranking.map((item, index) => (
            <li key={item.$key} className="option" data-option={item.$key}>
              <span className="rank" aria-label={"Rank " + (index + 1)}>
                {index + 1}
              </span>
              <div>
                <h3>{item.title}</h3>
                {view.canManage && (
                  <details data-writer-only="">
                    <summary>{"Remove " + item.title}</summary>
                    <p>Remove this option and hide its votes from the poll?</p>
                    <button
                      type="button"
                      onClick={() =>
                        verbs.removeOption({ optionId: item.$key })}
                    >
                      Yes, remove
                    </button>
                  </details>
                )}
                <p className="meta">
                  {item.green}
                  {" liked · "}
                  {item.yellow}
                  {" neutral · "}
                  {item.red}
                  {" ruled out"}
                </p>
              </div>
              <div className="votes">
                <button
                  type="button"
                  id={"vote-green-" + item.$key}
                  className="vote green"
                  data-readonly="disabled"
                  aria-label={"Like " + item.title}
                  aria-pressed={view.ownVotes.some((v) =>
                    v.optionId === item.$key && v.color === "green"
                  )}
                  disabled={!view.joined}
                  onClick={() =>
                    verbs.cast({ optionId: item.$key, color: "green" })}
                >
                  Like
                </button>
                <button
                  type="button"
                  id={"vote-yellow-" + item.$key}
                  className="vote yellow"
                  data-readonly="disabled"
                  aria-label={"Neutral " + item.title}
                  aria-pressed={view.ownVotes.some((v) =>
                    v.optionId === item.$key && v.color === "yellow"
                  )}
                  disabled={!view.joined}
                  onClick={() =>
                    verbs.cast({ optionId: item.$key, color: "yellow" })}
                >
                  Neutral
                </button>
                <button
                  type="button"
                  id={"vote-red-" + item.$key}
                  className="vote red"
                  data-readonly="disabled"
                  aria-label={"Rule out " + item.title}
                  aria-pressed={view.ownVotes.some((v) =>
                    v.optionId === item.$key && v.color === "red"
                  )}
                  disabled={!view.joined}
                  onClick={() =>
                    verbs.cast({ optionId: item.$key, color: "red" })}
                >
                  Rule out
                </button>
                {view.ownVotes.some((v) =>
                  v.optionId === item.$key
                ) && (
                  <button
                    type="button"
                    className="text-button"
                    data-readonly="disabled"
                    aria-label={view.ownVotes.some((v) =>
                        v.optionId === item.$key && v.color === "green"
                      )
                      ? "Clear my green vote"
                      : view.ownVotes.some((v) =>
                          v.optionId === item.$key && v.color === "yellow"
                        )
                      ? "Clear my yellow vote"
                      : "Clear my red vote"}
                    onClick={() => verbs.clearMyVote({ optionId: item.$key })}
                  >
                    Clear my vote
                  </button>
                )}
              </div>
            </li>
          ))}
        </ol>
      </section>
      {view.joined && (
        <section className="panel" data-writer-only="" aria-label="Poll host">
          <h2>Poll host</h2>
          {view.canManage
            ? (
              <div className="stack">
                <form className="form" onSubmit={submit(verbs.addOption)}>
                  <label className="field">
                    New option<input name="title" maxLength={120} required />
                  </label>
                  <button type="submit" className="primary">Add option</button>
                </form>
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
}));
