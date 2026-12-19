// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Each ballot belongs to its issuer. Restricted tallies require strict reads. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  type Statement,
  UI,
} from "@commonfabric/pattern-language";

/** Audience named by this instance's reader roster. */
type Readers = readonly [
  {
    type: "https://commonfabric.org/cfc/atom/User";
    subject: { input: "readers" };
  },
];

/** Option whose identity is independent of its display name. */
interface Choice {
  /** Label shown in the original order. */
  name: string;
}

/** Current selection by one voter. */
interface Ballot extends Statement {
  /** Option in this instance. */
  choice: Choice;
}

/** Membership and state of one ballot box. */
interface Input {
  /** Audience for the view and tally fields. */
  readers: Principal[];

  /** Readers allowed to cast or change a ballot. */
  voters: Principal[];

  /** Stable order of the voting controls. */
  choices: Confidential<Choice[], Readers>;

  /** One current ballot per issuer. */
  ballots: Confidential<Default<Ballot[], []>, Readers>;

  /** Timestamp advanced on each changed ballot. */
  activity: Confidential<number, Readers>;
}

const vote = handler<{ choice: Choice }, Input>(
  ({ choice }, state, { issuer, time }) => {
    if (
      !state.readers.includes(issuer) || !state.voters.includes(issuer) ||
      !state.choices.includes(choice)
    ) throw new Error("Vote refused.");
    const ballot = state.ballots.find((row) => row.issuer === issuer);
    if (ballot === undefined) state.ballots.push({ choice });
    else if (ballot.choice === choice) return;
    else ballot.choice = choice;
    state.activity = Math.max(time, state.activity + 1);
  },
);

/** Strict poll with participant-visible existence and confidential results. */
export const RestrictedPoll = pattern(
  (state: PatternState<Input>, { viewer }) => {
    const tallies = state.choices.map((choice) => ({
      choice,
      count: state.ballots.filter((row) => row.choice === choice).length,
    }));
    const ranked = tallies.toSorted((a, b) => b.count - a.count);
    const first = ranked.at(0);
    const next = ranked.at(1)?.count ?? 0;
    const summary: Confidential<string, Readers> = first === undefined
      ? "No choices"
      : ranked.length === 1
      ? `${first.choice.name}: ${first.count}`
      : first.count === next
      ? `Tied at ${next}`
      : `${first.choice.name} leads, ${first.count} to ${next}`;
    const cast = vote(state);
    return {
      summary,
      activity: state.activity,
      vote: cast,
      [UI]: (
        <section>
          {state.readers.includes(viewer)
            ? (
              <div>
                {tallies.map(({ choice, count }) => (
                  <p>
                    {choice.name} {count}{" "}
                    {state.voters.includes(viewer) && (
                      <button
                        type="button"
                        onClick={() => cast({ choice })}
                      >
                        Vote for {choice.name}
                      </button>
                    )}
                  </p>
                ))}
              </div>
            )
            : <p>Unavailable</p>}
        </section>
      ),
    };
  },
);
